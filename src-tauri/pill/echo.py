"""PipeWire echo cancelling so the pill can listen while Muse speaks.

Creates a transient pair of virtual devices (`muse_pill_ears` / `muse_pill_voice`)
via `pactl load-module module-echo-cancel` without modifying PipeWire config files.
"""
import os
import shutil
import subprocess

SOURCE = "muse_pill_ears"
SINK = "muse_pill_voice"


def pactl(*args):
    done = subprocess.run(["pactl", *args], capture_output=True, text=True, timeout=5)
    if done.returncode:
        raise RuntimeError(done.stderr.strip() or "pactl failed")
    return done.stdout.strip()


def clear():
    """Remove any stale echo-cancel module left behind by a previous crash."""
    for line in pactl("list", "short", "modules").splitlines():
        parts = line.split("\t")
        if len(parts) > 2 and "echo-cancel" in parts[1] and SOURCE in parts[2]:
            pactl("unload-module", parts[0])


class Echo:
    def __init__(self):
        self.module = ""

    def start(self):
        """Returns True if echo cancelling is active."""
        if os.getenv("MUSE_PILL_ECHO", os.getenv("NOVA_ECHO", "1")) == "0" or not shutil.which("pactl"):
            return False
        try:
            if pactl("get-default-source").endswith(".monitor"):
                return False
            clear()
            usual = pactl("get-default-source"), pactl("get-default-sink")
            self.module = pactl(
                "load-module", "module-echo-cancel", "aec_method=webrtc",
                f"source_name={SOURCE}", f"sink_name={SINK}",
                "source_properties=device.description=Muse-pill-ears",
                "sink_properties=device.description=Muse-pill-voice",
            )
            names = pactl("list", "short", "sources") + pactl("list", "short", "sinks")
            if SOURCE not in names or SINK not in names:
                raise RuntimeError("echo-cancel devices missing")
            if pactl("get-default-source") != usual[0]:
                pactl("set-default-source", usual[0])
            if pactl("get-default-sink") != usual[1]:
                pactl("set-default-sink", usual[1])
        except (RuntimeError, OSError, subprocess.TimeoutExpired):
            self.stop()
            return False
        os.environ["MUSE_PILL_SOURCE"] = SOURCE
        os.environ["MUSE_PILL_SINK"] = SINK
        return True

    def stop(self):
        if self.module:
            try:
                pactl("unload-module", self.module)
            except (RuntimeError, OSError, subprocess.TimeoutExpired):
                pass
            self.module = ""
        os.environ.pop("MUSE_PILL_SOURCE", None)
        os.environ.pop("MUSE_PILL_SINK", None)
