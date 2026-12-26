"""Local Nemotron streaming ASR subprocess for the Muse top-of-screen pill.

Reuses already-installed Muse, Nova, or Scribe Nemotron models without re-downloading.
Emits JSON lines: [topic, value, monotonic_time] where topic is ready|level|partial|final|error.
A single byte on stdin mutes/unmutes: b"0" mutes, b"1" listens.
"""
import json
import os
import select
import shutil
import signal
import subprocess
import sys
import time
from collections import deque
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dialog import called, unfinished  # noqa: E402

FILES = ("tokens.txt", "encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx")
RATE, FRAME = 16000, 800


def _has_model(directory):
    return directory.is_dir() and all((directory / f).is_file() for f in FILES)


def _find_model_in(root):
    if _has_model(root):
        return root
    if not root.is_dir():
        return None
    # Prefer 160ms streaming model if present, then any nemotron streaming directory.
    candidates = sorted(
        (p for p in root.iterdir() if p.is_dir() and "nemotron" in p.name.lower()),
        key=lambda p: (0 if "160ms" in p.name else 1, p.name),
    )
    for cand in candidates:
        if _has_model(cand):
            return cand
    return None


def discover(home=None, xdg_data=None, env=None):
    """Return (python_path, model_dir) for the first installed Nemotron setup, or (None, None)."""
    env = os.environ if env is None else env
    home = Path.home() if home is None else Path(home)
    data = Path(xdg_data) if xdg_data is not None else Path(env.get("XDG_DATA_HOME") or (home / ".local/share"))

    # 1. Explicit environment overrides (Muse pill or Nova env vars).
    for py_var, dir_var in (("MUSE_PILL_SPEECH_PYTHON", "MUSE_PILL_SPEECH_DIR"), ("NOVA_SPEECH_PYTHON", "NOVA_SPEECH_DIR")):
        py_val, dir_val = env.get(py_var), env.get(dir_var)
        if py_val and dir_val:
            py_p, dir_p = Path(py_val), Path(dir_val)
            if py_p.is_file() and _has_model(dir_p):
                return py_p, dir_p

    # 2. Installed local packs: muse-client ears -> nova ears -> nova listening -> scribe.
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


def command(home=None, xdg_data=None, env=None):
    py_p, model_dir = discover(home=home, xdg_data=xdg_data, env=env)
    if not py_p or not model_dir:
        raise RuntimeError("Nemotron ASR model not found")
    return [str(py_p), "-IBu", str(Path(__file__).resolve()), "--model-dir", str(model_dir)]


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
    value = float(os.getenv("MUSE_PILL_ENDPOINT_MS", os.getenv("NOVA_ENDPOINT_MS", "800")))
    if not 300 <= value <= 2000:
        raise ValueError("Endpoint must be 300 to 2000 ms")
    return value / 1000


class Nemotron:
    QUIET, OLD, LONG = 10, 160, 500
    MORE, THINKING = 12, 26

    def __init__(self, models_dir):
        import sherpa_onnx
        models = Path(models_dir)
        self.rec = sherpa_onnx.OnlineRecognizer.from_transducer(
            **{k: str(models / f) for k, f in zip(("tokens", "encoder", "decoder", "joiner"), FILES)},
            num_threads=3, sample_rate=RATE, feature_dim=80, provider="cpu", model_type="nemo",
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


def send(topic, value):
    print(json.dumps([topic, value, time.monotonic()], ensure_ascii=False), flush=True)


def decode(source, engine, emit=send, live=False):
    import numpy as np
    muted = loud = False
    while True:
        buf = source.read(FRAME * 2)
        if len(buf) != FRAME * 2:
            return
        if live:
            while select.select([sys.stdin], [], [], 0)[0]:
                mode = os.read(0, 64)
                if not mode:
                    return
                if (mode[-1:] == b"0") != muted:
                    muted = not muted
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


def _arg_model_dir():
    if "--model-dir" in sys.argv:
        idx = sys.argv.index("--model-dir")
        if idx + 1 < len(sys.argv):
            return Path(sys.argv[idx + 1])
    _, model_dir = discover()
    if model_dir is None:
        raise RuntimeError("Nemotron ASR model not found")
    return model_dir


def stream():
    engine = Nemotron(_arg_model_dir())
    if "--pcm" in sys.argv:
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
