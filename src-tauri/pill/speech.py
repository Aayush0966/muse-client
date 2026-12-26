"""Local Kokoro TTS subprocess for the Muse top-of-screen pill.

Reuses already-installed Muse or Nova Kokoro voices without re-downloading.
Reads one JSON line per utterance: [text, voice_name, pace_index].
Replies on stdout: "ready", then "ok" | "cut" | "failed" per utterance.
SIGUSR1 interrupts playback immediately while keeping the model warm in memory.
"""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

MODEL, BANK = "kokoro-v1.0.onnx", "voices-v1.0.bin"
VOICES = {"Heart": "af_heart", "Michael": "am_michael"}
RATES = (0.88, 1.0, 1.14)


def _has_voices(root):
    return root.is_dir() and all((root / f).is_file() for f in (MODEL, BANK, "venv/bin/python"))


def discover(home=None, xdg_data=None, env=None):
    """Return the installed Kokoro voices directory, or None."""
    env = os.environ if env is None else env
    home = Path.home() if home is None else Path(home)
    data = Path(xdg_data) if xdg_data is not None else Path(env.get("XDG_DATA_HOME") or (home / ".local/share"))

    candidates = []
    if env.get("MUSE_PILL_VOICES_DIR"):
        candidates.append(Path(env["MUSE_PILL_VOICES_DIR"]))
    candidates.extend([
        data / "com.muse-client.app/voices",
        data / "nova/voices",
    ])
    for root in candidates:
        if _has_voices(root):
            return root
    return None


def player(rate):
    sink = os.getenv("MUSE_PILL_SINK") or os.getenv("NOVA_SINK", "")
    if shutil.which("pw-play"):
        return [
            "pw-play", "--raw", f"--rate={rate}", "--channels=1", "--format=s16", "--latency=40ms",
            *([f"--target={sink}"] if sink else []), "-",
        ]
    if shutil.which("paplay"):
        return [
            "paplay", "--raw", f"--rate={rate}", "--channels=1", "--format=s16le",
            *([f"--device={sink}"] if sink else []),
        ]
    if shutil.which("aplay"):
        return ["aplay", "-q", "-t", "raw", "-r", str(rate), "-c", "1", "-f", "S16_LE"]
    return []


def status(home=None, xdg_data=None, env=None):
    root = discover(home=home, xdg_data=xdg_data, env=env)
    if root is None:
        return "Kokoro voices not found"
    if not player(24000):
        return "Install pw-play, paplay, or aplay for audio"
    return ""


def voice_path(home=None, xdg_data=None, env=None):
    root = discover(home=home, xdg_data=xdg_data, env=env)
    return str(root) if root else ""


def command(home=None, xdg_data=None, env=None):
    root = discover(home=home, xdg_data=xdg_data, env=env)
    if root is None:
        raise RuntimeError("Kokoro voices not found")
    return [str(root / "venv/bin/python"), "-IBu", str(Path(__file__).resolve()), "--root", str(root)]


def engine(root):
    from kokoro_onnx import Kokoro
    return Kokoro(str(root / MODEL), str(root / BANK))


def synth(model, text, name, pace):
    import numpy as np
    voice_id = VOICES.get(name, VOICES["Heart"])
    rate_speed = RATES[max(0, min(len(RATES) - 1, int(pace)))]
    samples, rate = model.create(text, voice=voice_id, lang="en-us", speed=rate_speed)
    if len(samples) < rate // 12 or not np.isfinite(samples).all() or abs(samples).max() < 1e-5:
        raise ValueError("No usable audio")
    return (np.clip(samples, -1, 1) * 32767).astype("<i2").tobytes(), rate


def pieces(text):
    """Speak the first clause promptly while synthesizing the rest."""
    out = [p for p in re.split(r"(?<=[.!?])\s+", text.strip(), maxsplit=8) if p]
    if out and len(out[0]) > 90:
        head = re.match(r"(.{25,80}?[,;:])\s+(.+)", out[0], re.S)
        if head:
            out[:1] = [head[1], head[2]]
    return out


class Mouth:
    def __init__(self):
        self.sink = None
        self.cut = False

    def hush(self, *_):
        self.cut = True
        if self.sink and self.sink.poll() is None:
            self.sink.kill()

    def speak(self, model, text, name, pace):
        self.cut = False
        try:
            for i, piece in enumerate(pieces(text)):
                data, rate = synth(model, piece, name, pace)
                if self.cut:
                    return False
                if self.sink is None:
                    cmd = player(rate)
                    if not cmd:
                        return False
                    self.sink = subprocess.Popen(cmd, stdin=subprocess.PIPE, stderr=subprocess.DEVNULL)
                if i:
                    self.sink.stdin.write(bytes(2 * int(0.09 * rate)))
                self.sink.stdin.write(data)
                self.sink.stdin.flush()
            if self.sink is None:
                return True
            self.sink.stdin.close()
            return self.sink.wait(timeout=90) == 0 and not self.cut
        except BrokenPipeError:
            return False
        finally:
            if self.sink:
                if self.sink.poll() is None:
                    self.sink.kill()
                try:
                    self.sink.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    pass
                try:
                    self.sink.stdin.close()
                except OSError:
                    pass
                self.sink = None


def _arg_root():
    if "--root" in sys.argv:
        idx = sys.argv.index("--root")
        if idx + 1 < len(sys.argv):
            return Path(sys.argv[idx + 1])
    root = discover()
    if root is None:
        raise RuntimeError("Kokoro voices not found")
    return root


def run():
    reply = os.fdopen(os.dup(1), "w", encoding="utf-8", buffering=1)
    os.dup2(2, 1)
    mouth = Mouth()

    def stop(*_):
        mouth.hush()
        raise SystemExit(0)

    signal.signal(signal.SIGUSR1, mouth.hush)
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    model = engine(_arg_root())
    try:
        synth(model, "Hi.", "Heart", 1)
    except ValueError:
        pass
    print("ready", file=reply)
    try:
        for line in sys.stdin:
            try:
                done = mouth.speak(model, *json.loads(line))
            except Exception as error:
                print("Speech output failed:", type(error).__name__, file=sys.stderr)
                print("failed", file=reply)
            else:
                print("ok" if done else "cut" if mouth.cut else "failed", file=reply)
    except (KeyboardInterrupt, SystemExit):
        pass
    finally:
        mouth.hush()


if __name__ == "__main__":
    run()
