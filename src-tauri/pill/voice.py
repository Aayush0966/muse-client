"""Local voice ears for the Muse pill: tiny 3.3M KWS wake-word spotter + on-demand Nemotron ASR.

Two-stage RAM-saving architecture when the KWS model is installed:
- While asleep (idle): ONLY tiny sherpa-onnx KeywordSpotter (~84 MB RSS) runs on a single `parec` stream.
  Nemotron 0.6B (702 MB) is NOT running at all while idle.
- On "Hey Nova" (or `W` byte on stdin): emits `["wake", "hey nova", t]` immediately (<50 ms) and spawns
  on-demand `voice.py --mode asr --pcm` fed from the same `parec` stream (with buffered audio handoff so
  zero syllables are clipped during Nemotron warm-up).
- On sleep (`S` byte on stdin): synchronously terminates & reaps the on-demand Nemotron ASR child
  (freeing 702 MB RAM immediately) and resumes tiny KWS listening.
- Fallback: if no KWS model directory is installed, runs `--mode asr` directly on `parec`.

Stdin control bytes:
  b"0" = mute mic, b"1" = unmute mic, b"W" = wake / start on-demand ASR, b"S" = sleep / unload ASR.
Stdout JSON lines: [topic, value, monotonic_time] where topic is ready|wake|level|partial|final|error.
"""
import json
import os
import queue
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from collections import deque
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dialog import called, unfinished  # noqa: E402

FILES = ("tokens.txt", "encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx")
WAKE_PHRASES = ("HEY NOVA", "HI NOVA", "OKAY NOVA")
RATE, FRAME = 16000, 800  # 50 ms per frame (1600 bytes s16le)
PRE_ROLL_FRAMES = 3       # 150 ms pre-roll handed to ASR right after KWS hit
ASR_QUEUE_MAX = 140       # ~7 seconds max buffered PCM while ASR loads


def _has_model(directory):
    return directory.is_dir() and all((directory / f).is_file() for f in FILES)


def _find_model_in(root):
    if _has_model(root):
        return root
    if not root.is_dir():
        return None
    candidates = sorted(
        (p for p in root.iterdir() if p.is_dir() and "nemotron" in p.name.lower()),
        key=lambda p: (0 if "160ms" in p.name else 1, p.name),
    )
    for cand in candidates:
        if _has_model(cand):
            return cand
    return None


def _pick_onnx(directory, role):
    """Pick the matching ONNX file for `role` (encoder/decoder/joiner), preferring int8."""
    matches = sorted(
        (p for p in directory.iterdir() if p.is_file() and p.suffix == ".onnx" and role in p.name.lower()),
        key=lambda p: (0 if ".int8." in p.name.lower() else 1, p.name),
    )
    return matches[0] if matches else None


def kws_files(directory):
    """Return (tokens, encoder, decoder, joiner) Path tuple if `directory` is a valid KWS pack, else None."""
    d = Path(directory)
    if not d.is_dir():
        return None
    tokens = d / "tokens.txt"
    if not tokens.is_file():
        return None
    enc = _pick_onnx(d, "encoder")
    dec = _pick_onnx(d, "decoder")
    joi = _pick_onnx(d, "joiner")
    if enc and dec and joi:
        return tokens, enc, dec, joi
    return None


def _find_kws_in(root):
    if kws_files(root) is not None:
        return root
    if not root.is_dir():
        return None
    candidates = sorted(
        (p for p in root.iterdir() if p.is_dir() and "kws" in p.name.lower()),
        key=lambda p: (0 if "3.3m" in p.name.lower() else 1, p.name),
    )
    for cand in candidates:
        if kws_files(cand) is not None:
            return cand
    return None


def discover(home=None, xdg_data=None, env=None):
    """Return (python_path, model_dir) for the first installed Nemotron setup, or (None, None)."""
    env = os.environ if env is None else env
    home = Path.home() if home is None else Path(home)
    data = Path(xdg_data) if xdg_data is not None else Path(env.get("XDG_DATA_HOME") or (home / ".local/share"))

    for py_var, dir_var in (("MUSE_PILL_SPEECH_PYTHON", "MUSE_PILL_SPEECH_DIR"), ("NOVA_SPEECH_PYTHON", "NOVA_SPEECH_DIR")):
        py_val, dir_val = env.get(py_var), env.get(dir_var)
        if py_val and dir_val:
            py_p, dir_p = Path(py_val), Path(dir_val)
            if py_p.is_file() and _has_model(dir_p):
                return py_p, dir_p

    scribe = home / "work/tools/scribe"
    candidates = [
        (data / "com.muse-client.app/ears/venv/bin/python", data / "com.muse-client.app/ears"),
        (data / "nova/ears/venv/bin/python", data / "nova/ears"),
        (data / "nova/listening/venv/bin/python", data / "nova/listening"),
        (scribe / ".venv/bin/python", scribe / "models"),
    ]
    for py_p, search_root in candidates:
        if py_p.is_file():
            model_dir = _find_model_in(search_root)
            if model_dir is not None:
                return py_p, model_dir
    return None, None


def discover_kws(home=None, xdg_data=None, env=None):
    """Return Path to the first installed sherpa-onnx KWS model directory, or None."""
    env = os.environ if env is None else env
    home = Path.home() if home is None else Path(home)
    data = Path(xdg_data) if xdg_data is not None else Path(env.get("XDG_DATA_HOME") or (home / ".local/share"))

    roots = []
    if env.get("MUSE_PILL_KWS_DIR"):
        roots.append(Path(env["MUSE_PILL_KWS_DIR"]))
    roots.extend([
        data / "com.muse-client.app/kws",
        data / "nova/kws",
        home / "work/tools/scribe/models",
    ])
    for root in roots:
        found = _find_kws_in(root)
        if found is not None:
            return found
    return None


def status(home=None, xdg_data=None, env=None):
    """Empty string if Nemotron ears and audio capture are ready; otherwise a short reason."""
    py_p, model_dir = discover(home=home, xdg_data=xdg_data, env=env)
    if not py_p or not model_dir:
        return "Nemotron ASR model not found"
    if not (shutil.which("parec") or shutil.which("arecord")):
        return "Install parec or arecord for microphone capture"
    return ""


def model_path(home=None, xdg_data=None, env=None):
    _, model_dir = discover(home=home, xdg_data=xdg_data, env=env)
    return str(model_dir) if model_dir else ""


def kws_path(home=None, xdg_data=None, env=None):
    found = discover_kws(home=home, xdg_data=xdg_data, env=env)
    return str(found) if found else ""


def command(home=None, xdg_data=None, env=None):
    py_p, model_dir = discover(home=home, xdg_data=xdg_data, env=env)
    if not py_p or not model_dir:
        raise RuntimeError("Nemotron ASR model not found")
    kws_dir = discover_kws(home=home, xdg_data=xdg_data, env=env)
    if kws_dir is not None:
        return [
            str(py_p), "-IBu", str(Path(__file__).resolve()),
            "--mode", "kws",
            "--kws-dir", str(kws_dir),
            "--model-dir", str(model_dir),
        ]
    return [
        str(py_p), "-IBu", str(Path(__file__).resolve()),
        "--mode", "asr",
        "--model-dir", str(model_dir),
    ]


# Zero-dependency greedy longest-match BPE tokenizer against sherpa-onnx `tokens.txt`

def load_vocab(tokens_path):
    """Load token strings from a sherpa-onnx `tokens.txt` file."""
    vocab = set()
    for line in Path(tokens_path).read_text(encoding="utf-8").splitlines():
        parts = line.strip().split()
        if parts:
            vocab.add(parts[0])
    return vocab


def encode_keyword_phrase(phrase, vocab):
    """Encode an English phrase (e.g. 'HEY NOVA') into valid BPE pieces present in `vocab`."""
    pieces = []
    for word in phrase.upper().split():
        # SentencePiece word-boundary marker U+2581
        s = "\u2581" + word
        i = 0
        while i < len(s):
            matched = None
            for end in range(len(s), i, -1):
                cand = s[i:end]
                if cand in vocab:
                    matched = cand
                    break
            if matched is None:
                # Fallback if leading U+2581 isn't attached to this character
                if i == 0 and s[0] == "\u2581" and "\u2581" in vocab:
                    matched = "\u2581"
                else:
                    raise ValueError(f"Cannot encode {s[i:]!r} from phrase {phrase!r} using tokens.txt")
            pieces.append(matched)
            i += len(matched)
    return pieces


def build_keywords_text(phrases, tokens_path):
    """Build valid sherpa-onnx `keywords.txt` content with single-token `@LABEL` tags."""
    vocab = load_vocab(tokens_path)
    lines = []
    for phrase in phrases:
        clean_phrase = " ".join(str(phrase).strip().split())
        if not clean_phrase:
            continue
        toks = encode_keyword_phrase(clean_phrase, vocab)
        tag = clean_phrase.upper().replace(" ", "_")
        lines.append(" ".join(toks) + f" @{tag}")
    if not lines:
        raise ValueError("No wake phrases encoded")
    return "\n".join(lines) + "\n"


def capture():
    source = os.getenv("MUSE_PILL_SOURCE") or os.getenv("NOVA_SOURCE", "")
    if shutil.which("parec"):
        if not source and shutil.which("pactl"):
            default = subprocess.run(["pactl", "get-default-source"], capture_output=True, text=True, timeout=3).stdout
            if default.strip().endswith(".monitor"):
                raise RuntimeError("Default input is a speaker monitor. Select a microphone.")
        return [
            "parec", "--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=40",
            *([f"--device={source}"] if source else []),
        ]
    if shutil.which("arecord"):
        return ["arecord", "-q", "-r", "16000", "-c", "1", "-f", "S16_LE", "-t", "raw"]
    raise RuntimeError("Install parec or arecord")


def endpoint():
    value = float(os.getenv("MUSE_PILL_ENDPOINT_MS", os.getenv("NOVA_ENDPOINT_MS", "1500")))
    if not 300 <= value <= 4000:
        raise ValueError("Endpoint must be 300 to 4000 ms")
    return value / 1000


class KeywordWake:
    """Tiny 3.3M streaming wake-word spotter (~84 MB RSS, 1 thread)."""

    def __init__(self, kws_dir, phrases=WAKE_PHRASES):
        import sherpa_onnx
        found = kws_files(kws_dir)
        if found is None:
            raise RuntimeError(f"Invalid KWS model directory: {kws_dir}")
        tokens, encoder, decoder, joiner = found
        kw_text = build_keywords_text(phrases, tokens)
        with tempfile.NamedTemporaryFile("w", suffix=".txt", encoding="utf-8", delete=False) as f:
            f.write(kw_text)
            self._kw_file = f.name
        try:
            self.kws = sherpa_onnx.KeywordSpotter(
                tokens=str(tokens),
                encoder=str(encoder),
                decoder=str(decoder),
                joiner=str(joiner),
                keywords_file=self._kw_file,
                num_threads=1,
                sample_rate=RATE,
                feature_dim=80,
                keywords_score=1.5,
                keywords_threshold=0.25,
                provider="cpu",
            )
        finally:
            try:
                os.unlink(self._kw_file)
            except OSError:
                pass
        self.stream = self.kws.create_stream()

    def reset(self):
        self.kws.reset_stream(self.stream)

    def feed(self, samples):
        self.stream.accept_waveform(RATE, samples)
        while self.kws.is_ready(self.stream):
            self.kws.decode_stream(self.stream)
            result = self.kws.get_result(self.stream).strip()
            if result:
                self.kws.reset_stream(self.stream)
                return result.replace("_", " ").lower()
        return ""


class Nemotron:
    QUIET, OLD, LONG = 10, 160, 500
    MORE, THINKING = 20, 24     # extra 50ms frames: +1.0s after wake word alone, +1.2s (~2.7s total) after unfinished phrase

    def __init__(self, models_dir):
        import sherpa_onnx
        models = Path(models_dir)
        self.rec = sherpa_onnx.OnlineRecognizer.from_transducer(
            **{k: str(models / f) for k, f in zip(("tokens", "encoder", "decoder", "joiner"), FILES)},
            num_threads=1, sample_rate=RATE, feature_dim=80, provider="cpu", model_type="nemo",
            decoding_method="greedy_search", enable_endpoint_detection=True,
            rule1_min_trailing_silence=1e6, rule2_min_trailing_silence=endpoint(), rule3_min_utterance_length=1e6,
        )
        self.recent = deque(maxlen=12)
        self.floor = 0.002
        self.reset()

    def reset(self, carry=False):
        import numpy as np
        self.stream = self.rec.create_stream()
        self.last, self.age, self.still, self.words, self.hold = "", 0, 0, 0, 0
        self.stream.accept_waveform(RATE, np.zeros(6400, dtype=np.float32))
        if carry:
            for samples in self.recent:
                self.stream.accept_waveform(RATE, samples)
        else:
            self.recent.clear()

    def feed(self, samples):
        import numpy as np
        power = float(np.sqrt(np.mean(samples ** 2)))
        self.floor = min(power, self.floor * 1.01 + 1e-6)
        self.still = self.still + 1 if power < max(0.0015, self.floor * 2.5) else 0
        self.recent.append(samples)
        self.age += 1
        self.stream.accept_waveform(RATE, samples)
        while self.rec.is_ready(self.stream):
            self.rec.decode_stream(self.stream)
        text = self.rec.get_result(self.stream).strip()
        if text:
            self.words += 1
            over = self.rec.is_endpoint(self.stream)
            self.hold = self.hold + 1 if over else 0
            if over:
                rest = called(text)
                over = self.hold >= (
                    self.MORE if rest == "" else self.THINKING if unfinished(text if rest is None else rest) else 0
                )
            if over or self.words > self.LONG:
                self.reset(carry=True)
                return "final", text
            if text != self.last:
                self.last = text
                return "partial", text
        elif self.age > self.OLD and (self.still >= self.QUIET or self.age > 4 * self.OLD):
            self.reset(carry=True)
        return "", ""


_SEND_LOCK = threading.Lock()


def send(topic, value):
    with _SEND_LOCK:
        print(json.dumps([topic, value, time.monotonic()], ensure_ascii=False), flush=True)


def _forward_raw(line):
    with _SEND_LOCK:
        sys.stdout.write(line)
        sys.stdout.flush()


def decode(source, engine, emit=send, live=False):
    import numpy as np
    muted = loud = False
    while True:
        buf = source.read(FRAME * 2)
        if len(buf) != FRAME * 2:
            return
        if live:
            while select.select([sys.stdin], [], [], 0)[0]:
                data = os.read(0, 64)
                if not data:
                    return
                for b in data:
                    if b == ord("0") and not muted:
                        muted = True
                        engine.reset()
                    elif b == ord("1") and muted:
                        muted = False
                        engine.reset()
        if muted:
            continue
        samples = np.frombuffer(buf, dtype="<i2").astype("float32") / 32768
        power = float(np.sqrt(np.mean(samples ** 2)))
        level = min(1.0, max(0.0, power - 0.002) ** 0.65 * 6)
        if level > 0.025 or loud:
            emit("level", round(level, 3))
        loud = level > 0.025
        topic, value = engine.feed(samples)
        if topic:
            emit(topic, value)


class OnDemandAsr:
    """Manages an on-demand `voice.py --mode asr --pcm` child fed via a non-blocking PCM queue."""

    def __init__(self, asr_model_dir):
        self.asr_model_dir = Path(asr_model_dir)
        self.proc = None
        self._pcm_q = None
        self._lock = threading.Lock()

    @property
    def active(self):
        return self.proc is not None and self.proc.poll() is None

    def start(self, pre_roll=()):
        with self._lock:
            if self.active:
                return
            pcm_q = queue.Queue(maxsize=ASR_QUEUE_MAX)
            for chunk in pre_roll:
                try:
                    pcm_q.put_nowait(chunk)
                except queue.Full:
                    break
            proc = subprocess.Popen(
                [sys.executable, "-IBu", str(Path(__file__).resolve()), "--mode", "asr", "--pcm", "--model-dir", str(self.asr_model_dir)],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
            self.proc = proc
            self._pcm_q = pcm_q

            def writer():
                try:
                    while True:
                        chunk = pcm_q.get()
                        if chunk is None:
                            break
                        proc.stdin.write(chunk)
                        proc.stdin.flush()
                except (OSError, ValueError):
                    pass
                try:
                    proc.stdin.close()
                except OSError:
                    pass

            def reader():
                try:
                    for raw_line in proc.stdout:
                        line = raw_line.decode("utf-8", errors="replace")
                        try:
                            parsed = json.loads(line)
                            if isinstance(parsed, list) and parsed and parsed[0] in ("ready", "level"):
                                continue
                        except ValueError:
                            continue
                        _forward_raw(line)
                except (OSError, ValueError):
                    pass
                try:
                    proc.stdout.close()
                except OSError:
                    pass

            threading.Thread(target=writer, daemon=True).start()
            threading.Thread(target=reader, daemon=True).start()

    def push(self, buf):
        pcm_q = self._pcm_q
        if pcm_q is None:
            return
        try:
            pcm_q.put_nowait(buf)
        except queue.Full:
            try:
                pcm_q.get_nowait()
                pcm_q.put_nowait(buf)
            except (queue.Empty, queue.Full):
                pass

    def stop(self):
        with self._lock:
            proc, pcm_q = self.proc, self._pcm_q
            self.proc = None
            self._pcm_q = None
        if pcm_q is not None:
            try:
                pcm_q.put_nowait(None)
            except queue.Full:
                pass
        if proc is not None and proc.poll() is None:
            try:
                proc.terminate()
                proc.wait(timeout=1.5)
            except subprocess.TimeoutExpired:
                try:
                    proc.kill()
                    proc.wait(timeout=1.0)
                except (ProcessLookupError, subprocess.TimeoutExpired, OSError):
                    pass
            except (ProcessLookupError, OSError):
                pass


def stream_kws(kws_dir, asr_dir):
    import numpy as np
    wake_engine = KeywordWake(kws_dir)
    asr = OnDemandAsr(asr_dir)
    mic = subprocess.Popen(capture(), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)

    def stop(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    muted = False
    loud = False
    pre_roll = deque(maxlen=PRE_ROLL_FRAMES)
    try:
        send("ready", "kws")
        while True:
            buf = mic.stdout.read(FRAME * 2)
            if len(buf) != FRAME * 2:
                raise RuntimeError("The microphone stopped. Check the audio input.")
            while select.select([sys.stdin], [], [], 0)[0]:
                data = os.read(0, 64)
                if not data:
                    return
                for b in data:
                    if b == ord("0") and not muted:
                        muted = True
                        wake_engine.reset()
                        pre_roll.clear()
                    elif b == ord("1") and muted:
                        muted = False
                        wake_engine.reset()
                    elif b == ord("W"):
                        if not asr.active:
                            asr.start(pre_roll=())
                    elif b == ord("S"):
                        if asr.active:
                            asr.stop()
                            wake_engine.reset()
                            pre_roll.clear()
            if muted:
                continue
            if asr.active:
                asr.push(buf)
                # Emit level immediately even while Nemotron is still warming up on the first ~0.8s.
                samples = np.frombuffer(buf, dtype="<i2").astype("float32") / 32768
                power = float(np.sqrt(np.mean(samples ** 2)))
                level = min(1.0, max(0.0, power - 0.002) ** 0.65 * 6)
                if level > 0.025 or loud:
                    send("level", round(level, 3))
                loud = level > 0.025
                continue
            pre_roll.append(buf)
            samples = np.frombuffer(buf, dtype="<i2").astype("float32") / 32768
            hit = wake_engine.feed(samples)
            if hit:
                send("wake", hit)
                asr.start(pre_roll=tuple(pre_roll))
                pre_roll.clear()
    finally:
        asr.stop()
        if mic.poll() is None:
            mic.terminate()
        try:
            mic.wait(timeout=2)
        except subprocess.TimeoutExpired:
            mic.kill()


def _arg_value(flag):
    if flag in sys.argv:
        idx = sys.argv.index(flag)
        if idx + 1 < len(sys.argv):
            return Path(sys.argv[idx + 1])
    return None


def _arg_model_dir():
    found = _arg_value("--model-dir")
    if found is not None:
        return found
    _, model_dir = discover()
    if model_dir is None:
        raise RuntimeError("Nemotron ASR model not found")
    return model_dir


def _arg_kws_dir():
    found = _arg_value("--kws-dir")
    if found is not None:
        return found
    return discover_kws()


def stream():
    mode_arg = _arg_value("--mode")
    mode = str(mode_arg) if mode_arg is not None else ("asr" if "--pcm" in sys.argv else "auto")
    if mode == "kws":
        kws_dir = _arg_kws_dir()
        if kws_dir is None:
            raise RuntimeError("KWS model directory not found")
        stream_kws(kws_dir, _arg_model_dir())
        return
    if mode == "auto" and "--pcm" not in sys.argv:
        kws_dir = _arg_kws_dir()
        if kws_dir is not None:
            stream_kws(kws_dir, _arg_model_dir())
            return

    engine = Nemotron(_arg_model_dir())
    if "--pcm" in sys.argv:
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
        send("ready", "nemotron")
        decode(sys.stdin.buffer, engine)
        return
    mic = subprocess.Popen(capture(), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)

    def stop(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    try:
        send("ready", "nemotron")
        decode(mic.stdout, engine, live=True)
        raise RuntimeError("The microphone stopped. Check the audio input.")
    finally:
        if mic.poll() is None:
            mic.terminate()
        try:
            mic.wait(timeout=2)
        except subprocess.TimeoutExpired:
            mic.kill()


if __name__ == "__main__":
    try:
        stream()
    except (KeyboardInterrupt, BrokenPipeError):
        pass
    except Exception as error:
        send("error", str(error)[:200])
        sys.exit(1)
