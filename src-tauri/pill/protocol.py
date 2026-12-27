"""JSON-lines protocol between muse-client's Rust backend and the top-of-screen pill.

Pure standard library so both the GTK4 UI process and unit tests can import it directly.
"""
import json
import sys
import time

PROTOCOL_VERSION = 1

INBOUND_TYPES = frozenset({
    "config",
    "accounts",
    "status",
    "reply",
    "approval",
    "approval_cleared",
    "session_summary",
    "mute",
    "show",
    "hide",
    "quit",
})

OUTBOUND_TYPES = frozenset({
    "ready",
    "say",
    "stop",
    "approval",
    "open_app",
    "select_account",
    "session_end",
    "visibility",
    "mute",
    "ping",
})

DEFAULT_CONFIG = {
    "voice_enabled": True,
    "auto_hide": True,
    "awake_secs": 30,
    "voice": "Heart",
    "pace": 1,
    "reduced_motion": False,
}

VALID_VOICES = ("Heart", "Michael")


def normalize_config(raw, base=None):
    """Merge a partial config dict onto `base` (or DEFAULT_CONFIG) with safe clamping."""
    cfg = dict(DEFAULT_CONFIG if base is None else base)
    if not isinstance(raw, dict):
        return cfg
    if "voice_enabled" in raw:
        cfg["voice_enabled"] = bool(raw["voice_enabled"])
    if "auto_hide" in raw:
        cfg["auto_hide"] = bool(raw["auto_hide"])
    if "awake_secs" in raw and raw["awake_secs"] is not None:
        try:
            cfg["awake_secs"] = max(0, min(600, int(raw["awake_secs"])))
        except (TypeError, ValueError):
            pass
    if "voice" in raw and raw["voice"] in VALID_VOICES:
        cfg["voice"] = raw["voice"]
    if "pace" in raw and raw["pace"] is not None:
        try:
            cfg["pace"] = max(0, min(2, int(raw["pace"])))
        except (TypeError, ValueError):
            pass
    if "reduced_motion" in raw:
        cfg["reduced_motion"] = bool(raw["reduced_motion"])
    return cfg


def _short_count(n):
    n = max(0, int(n))
    if n >= 1_000_000:
        return f"{n / 1_000_000:.1f}".removesuffix(".0") + "M"
    if n >= 1_000:
        return f"{n / 1_000:.1f}".removesuffix(".0") + "k"
    return str(n)


def format_token_summary(tokens):
    """Format a `tokens` / `session_summary` dict into a crisp 1-line display string."""
    if not isinstance(tokens, dict):
        return ""
    raw_label = tokens.get("label")
    if isinstance(raw_label, str) and raw_label.strip():
        text = " ".join(raw_label.split())
        return text if len(text) <= 84 else text[:83].rstrip() + "…"
    try:
        inp = max(0, int(tokens.get("input_tokens") or 0))
        out = max(0, int(tokens.get("output_tokens") or 0))
        total = max(0, int(tokens.get("total_tokens") or (inp + out)))
        img = max(0, int(tokens.get("image_tokens") or 0))
        tools = max(0, int(tokens.get("tool_calls") or 0))
    except (TypeError, ValueError):
        return ""
    if total <= 0:
        return ""
    prefix = "~" if tokens.get("estimated", True) else ""
    parts = [f"{_short_count(inp)} in", f"{_short_count(out)} out"]
    if img > 0:
        parts.append(f"{_short_count(img)} img")
    if tools > 0:
        parts.append(f"{tools} tool" + ("" if tools == 1 else "s"))
    return f"{prefix}{_short_count(total)} tokens · " + " · ".join(parts)


def parse_message(line):
    """Parse one JSON line from Rust stdin. Returns dict or None on blank/invalid input."""
    if not line:
        return None
    text = line.strip()
    if not text:
        return None
    try:
        obj = json.loads(text)
    except ValueError:
        return None
    if not isinstance(obj, dict):
        return None
    kind = obj.get("t")
    if not isinstance(kind, str) or not kind:
        return None
    return obj


def format_message(event):
    """Serialize one outbound event dict as a single JSON line (without trailing newline)."""
    if not isinstance(event, dict) or not isinstance(event.get("t"), str):
        raise ValueError("Protocol message must be a dict with string key 't'")
    return json.dumps(event, ensure_ascii=False, separators=(",", ":"))


def ready_event(
    ears=False,
    ears_reason="",
    ears_path="",
    voice=False,
    voice_reason="",
    voice_path="",
    echo_cancel=False,
    kws=False,
    kws_path="",
):
    return {
        "t": "ready",
        "version": PROTOCOL_VERSION,
        "ears": bool(ears),
        "ears_reason": str(ears_reason or ""),
        "ears_path": str(ears_path or ""),
        "voice": bool(voice),
        "voice_reason": str(voice_reason or ""),
        "voice_path": str(voice_path or ""),
        "echo_cancel": bool(echo_cancel),
        "kws": bool(kws),
        "kws_path": str(kws_path or ""),
    }


def say_event(text, account=None, via="text"):
    return {
        "t": "say",
        "text": str(text),
        "account": account if account else None,
        "via": "voice" if via == "voice" else "text",
    }


def stop_event(account=None):
    return {"t": "stop", "account": account if account else None}


def approval_event(approval_id, allow, always=False):
    return {
        "t": "approval",
        "id": int(approval_id),
        "decision": "allow" if allow else "deny",
        "always": bool(always) if allow else False,
    }


def open_app_event(account=None, session=None):
    return {
        "t": "open_app",
        "account": account if account else None,
        "session": session if session else None,
    }


def select_account_event(account):
    return {"t": "select_account", "account": str(account)}


def session_end_event(account=None, session=None):
    return {
        "t": "session_end",
        "account": account if account else None,
        "session": session if session else None,
    }


def visibility_event(visible):
    return {"t": "visibility", "visible": bool(visible)}


def mute_event(muted, snooze_secs=None):
    return {
        "t": "mute",
        "muted": bool(muted),
        "snooze_secs": int(snooze_secs) if (muted and snooze_secs) else None,
    }


def ping_event(ts=None):
    return {"t": "ping", "ts": int(time.time() if ts is None else ts)}


class Writer:
    """Thread-safe newline-delimited JSON writer to a dedicated protocol stdout stream."""

    def __init__(self, stream=None):
        self._stream = stream or sys.stdout
        self._closed = False

    def send(self, event):
        if self._closed:
            return False
        line = format_message(event)
        try:
            self._stream.write(line + "\n")
            self._stream.flush()
            return True
        except (OSError, ValueError):
            self._closed = True
            return False

    def close(self):
        self._closed = True
