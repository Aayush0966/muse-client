"""Muse floating top-of-screen Wayland dynamic island pill + hands-free voice runtime.

Controlled by muse-client's Rust backend over newline-delimited JSON on stdin/stdout.
Zero local LLM/agent logic lives here: Muse is the sole brain.
Minimal text-only UI: replies stay hidden until clicked; Kokoro TTS + Nemotron ASR lazy-load
on wake and unload cleanly on sleep so idle RAM stays near ~65 MB.
"""
import ctypes
import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import echo as echo_mod  # noqa: E402
import speech as speech_mod  # noqa: E402
import theme  # noqa: E402
import voice as voice_mod  # noqa: E402
from dialog import Dialog  # noqa: E402
from protocol import (  # noqa: E402
    Writer,
    mute_event,
    normalize_config,
    open_app_event,
    parse_message,
    ready_event,
    select_account_event,
    visibility_event,
)

W, H = 560, 420
DEFAULT_SNOOZE_SECS = 900  # 15 minutes


def end_child(child, sync=False):
    """Terminate a child process cleanly. Runs synchronously when `sync=True` (e.g. shutdown/sleep)."""
    if child is None or child.poll() is not None:
        return

    def kill():
        try:
            child.terminate()
            child.wait(timeout=1.5)
            return
        except ProcessLookupError:
            return
        except subprocess.TimeoutExpired:
            pass
        try:
            child.kill()
            child.wait(timeout=1.0)
        except (ProcessLookupError, subprocess.TimeoutExpired, OSError):
            pass

    if sync:
        kill()
    else:
        threading.Thread(target=kill, daemon=True).start()


def load_layer_shell():
    """Load libgtk4-layer-shell globally before GTK initializes libwayland-client."""
    for name in (
        "libgtk4-layer-shell.so.0",
        "libgtk4-layer-shell.so",
        "/usr/lib/libgtk4-layer-shell.so.0",
        "/usr/lib64/libgtk4-layer-shell.so.0",
        "/usr/lib/x86_64-linux-gnu/libgtk4-layer-shell.so.0",
    ):
        try:
            ctypes.CDLL(name, mode=ctypes.RTLD_GLOBAL)
            return
        except OSError:
            continue
    raise RuntimeError("libgtk4-layer-shell.so not found")


def bindings():
    load_layer_shell()
    theme.fonts()
    import gi
    gi.require_version("Gtk", "4.0")
    gi.require_version("Gtk4LayerShell", "1.0")
    gi.require_version("Gdk", "4.0")
    gi.require_foreign("cairo")
    from gi.repository import Gdk, Gio, GLib, Gtk
    from gi.repository import Gtk4LayerShell as Layer
    if Gdk.Display.get_default() is None or not Layer.is_supported():
        raise RuntimeError("Wayland with layer-shell (e.g. Hyprland or Sway) is required")
    return Gdk, Gio, GLib, Gtk, Layer


class Runtime:
    """Bridges Dialog, stdin/stdout JSON protocol, KWS/Nemotron ASR, lazy Kokoro TTS, and PipeWire echo-cancel."""

    def __init__(
        self,
        loop,
        writer,
        quit_=lambda: None,
        clock=time.monotonic,
        voice_backend=voice_mod,
        speech_backend=speech_mod,
        echo_cls=echo_mod.Echo,
        stdin_stream=None,
    ):
        self.loop = loop
        self.writer = writer
        self.leave = quit_
        self.clock = clock
        self.voice_mod = voice_backend
        self.speech_mod = speech_backend
        self.echo = echo_cls()
        self.stdin_stream = sys.stdin if stdin_stream is None else stdin_stream

        self.cfg = normalize_config({})
        self.dialog = Dialog(self, clock=clock, awake=self.cfg["awake_secs"])
        self.mic = None
        self.tts = None
        self.level = 0.0
        self.closed = False
        self.user_muted = False
        self.snooze_until = 0.0
        self.auto_muted = False
        self.deaf = ""
        self.voice_reason = ""
        self.ears_active = False
        self.voice_active = False
        self.echo_active = False
        self.kws_active = False
        self.waiting = []
        self.playing = False
        self.turn = 0
        self.voice_gen = 0
        self._config_received = False
        self._voice_boot_pending = False
        self._voice_started = False
        self._echo_ready = False

        # Visibility state shared between Runtime (headless/testable) and GTK Surface.
        self.visible = None
        self.last_activity = clock()
        self.manual_show = False
        self.manual_hide = False
        self.panel_open = False

        self.on_show = lambda panel: None
        self.on_hide = lambda: None
        self.on_visibility = lambda visible: None

    # Protocol emission (Dialog `io` interface)

    def emit(self, event):
        if not self.closed:
            self.writer.send(event)

    def open_app(self, account=None, session=None):
        sess = session if session else (self.dialog.current_session or self.dialog.last_session)
        self.emit(open_app_event(account, sess))

    def select_account(self, account_id):
        self.dialog.select_account(account_id)
        self.emit(select_account_event(account_id))

    def on_wake(self):
        """Lazily wake on-demand ASR (if in KWS mode) and Kokoro TTS."""
        if self.closed or not self.cfg["voice_enabled"] or self.user_muted:
            return
        if self.kws_active:
            self._send_mic_ctrl("W")
        if not self.speech_mod.status() and (self._echo_ready or self.voice_mod.status()):
            self._start_tts()

    def on_sleep(self):
        """Unload BOTH on-demand Nemotron ASR (702 MB) and Kokoro TTS (259 MB) on sleep."""
        if self.kws_active:
            self._send_mic_ctrl("S")
        self._stop_tts(sync=True)

    def _touch_activity(self):
        self.last_activity = self.clock()

    def on_user_activity(self):
        """Pill click/keystroke resets idle hide; main-chat typing never reaches here."""
        self._touch_activity()
        if self.dialog.open or self.panel_open or self.dialog.card is not None:
            self.dialog.stay()

    def should_be_visible(self):
        """NEVER auto-hide while working, speaking, pending approval, panel/card open, or user speaking/typing."""
        if (
            self.panel_open
            or self.playing
            or bool(self.waiting)
            or self.dialog.is_engaged()
        ):
            return True
        if not self.cfg["auto_hide"]:
            return not self.manual_hide
        return bool(self.manual_show)

    def sync_visibility(self, force=False):
        """Reconcile actual window visibility with auto_hide + live session activity."""
        want = self.should_be_visible()
        if force or want != self.visible:
            self.visible = want
            self.on_visibility(want)
            self.emit(visibility_event(want))
        return want

    def tick(self):
        # Auto-unmute when a timed mic snooze expires.
        if self.user_muted and self.snooze_until and self.clock() >= self.snooze_until:
            self.set_mute(False, emit_event=True)
        active = bool(
            self.playing or self.waiting or self.dialog.busy or self.dialog.talking
            or self.dialog.approvals or self.dialog.partial or self.dialog.held
            or self.dialog.pending_text
        )
        if active:
            self._touch_activity()
            if self.dialog.open:
                self.dialog.stay()
        self.dialog.tick()
        # Idle auto-hide: panel/card/manual show do not keep it alive. Only
        # pill interaction (or live work/speech above) resets the clock, so
        # typing in the main chat lets it hide and unload voice models.
        if self.cfg["auto_hide"] and not active:
            idle_for = self.clock() - self.last_activity
            if idle_for >= (self.cfg["awake_secs"] or 30):
                self.panel_open = False
                self.dialog.card = None
                self.manual_show = False
                if self.dialog.open:
                    self.dialog.sleep()
                else:
                    self.on_sleep()
        self.sync_visibility()

    def on_click(self):
        """User clicked the pill: toggle minimal reply text (if any), else toggle minimal input."""
        if self.dialog.approvals:
            return
        self.on_user_activity()
        if self.dialog.card is not None:
            self.dialog.card = None
            if self.cfg["auto_hide"] and not self.dialog.busy and not self.dialog.talking:
                self.manual_show = False
        elif self.panel_open:
            self.panel_open = False
            if self.cfg["auto_hide"] and not self.dialog.busy and not self.dialog.talking:
                self.manual_show = False
        elif self.dialog.last_reply is not None:
            self.dialog.reveal_reply()
        else:
            self.panel_open = True
            self.dialog.stay()
        self.sync_visibility()

    def collapse_open_view(self):
        """Auto-close open panel/reply on click outside without killing active background work."""
        if self.dialog.approvals:
            return
        changed = False
        if self.panel_open:
            self.panel_open = False
            changed = True
        if self.dialog.card is not None:
            self.dialog.card = None
            changed = True
        if changed:
            if self.cfg["auto_hide"] and not self.dialog.busy and not self.dialog.talking:
                self.manual_show = False
            self.sync_visibility()

    def dismiss_idle(self):
        """Close expanded view and, when auto_hide is on and idle, hide without stopping Nemotron/KWS."""
        self.panel_open = False
        self.dialog.card = None
        if self.cfg["auto_hide"]:
            self.manual_show = False
            if not self.dialog.busy and not self.dialog.approvals:
                self.dialog.hush()
                self.dialog.sleep()
        self.sync_visibility()

    def close_pill(self):
        """Close (`×`) icon: immediately dismiss and hide the pill cleanly (keeps KWS listening if unmuted)."""
        self.panel_open = False
        self.dialog.card = None
        self.manual_show = False
        self.manual_hide = True
        if not self.dialog.busy and not self.dialog.approvals:
            self.dialog.hush()
            self.dialog.sleep()
        self.sync_visibility()

    def snooze_mic(self, secs=DEFAULT_SNOOZE_SECS):
        """Mic-Off / Snooze icon: stop KWS/ASR listening for `secs` (default 15m) and hide pill cleanly."""
        self.set_mute(True, snooze_secs=secs, emit_event=True)
        self.close_pill()

    def set_mute(self, muted, snooze_secs=None, emit_event=True):
        """Enable/disable mic mute or timed snooze (called locally or via inbound Rust `mute` command)."""
        muted = bool(muted)
        if muted:
            secs = int(snooze_secs) if (snooze_secs is not None and int(snooze_secs) > 0) else None
            self.user_muted = True
            self.snooze_until = (self.clock() + secs) if secs else 0.0
            self.level = 0.0
            if not self.dialog.busy and not self.dialog.approvals:
                self.dialog.hush()
                self.dialog.sleep()
            # Stop voice stack completely while muted/snoozed so mic indicator & KWS/ASR/TTS turn off.
            self._stop_voice_stack(sync=False)
            if emit_event:
                self.emit(mute_event(True, snooze_secs=secs))
            self.emit_ready()
        else:
            was_muted = self.user_muted
            self.user_muted = False
            self.snooze_until = 0.0
            if self.cfg["voice_enabled"] and not self._voice_started and not self.closed:
                self.deaf = ""
                self.voice_reason = ""
                self._start_voice_stack()
            else:
                self._apply_mic_mute()
            if emit_event and was_muted:
                self.emit(mute_event(False, snooze_secs=None))
            self.emit_ready()
        self.sync_visibility()

    def emit_ready(self):
        ears_status = self.voice_mod.status()
        speech_status = self.speech_mod.status()
        ears_ok = bool(self.cfg["voice_enabled"] and not self.user_muted and not ears_status and not self.deaf)
        ears_reason = "" if ears_ok else (
            "Microphone snoozed" if self.user_muted else (
                "Voice disabled in settings" if not self.cfg["voice_enabled"] else (self.deaf or ears_status)
            )
        )
        voice_ok = bool(self.cfg["voice_enabled"] and not speech_status and not self.voice_reason)
        voice_reason = "" if voice_ok else (
            "Voice disabled in settings" if not self.cfg["voice_enabled"] else (self.voice_reason or speech_status)
        )
        kws_dir = self.voice_mod.kws_path() if hasattr(self.voice_mod, "kws_path") else ""
        kws_ok = bool(ears_ok and kws_dir)
        self.ears_active = ears_ok
        self.voice_active = voice_ok
        self.kws_active = kws_ok
        self.emit(
            ready_event(
                ears=ears_ok,
                ears_reason=ears_reason,
                ears_path=self.voice_mod.model_path(),
                voice=voice_ok,
                voice_reason=voice_reason,
                voice_path=self.speech_mod.voice_path(),
                echo_cancel=self.echo_active,
                kws=kws_ok,
                kws_path=kws_dir,
            )
        )

    # Lifecycle

    def start(self, watch_stdin=True):
        if watch_stdin:
            self._start_stdin_reader()
            self.emit_ready()
            self.sync_visibility(force=True)
            if self.cfg["voice_enabled"] and not self.user_muted:
                self._voice_boot_pending = True
                self.loop.timeout_add(180, self._deferred_voice_boot)
        else:
            self.emit_ready()
            self.sync_visibility(force=True)
            if self.cfg["voice_enabled"] and not self.user_muted:
                self._start_voice_stack()
        return False

    def _deferred_voice_boot(self):
        if self._voice_boot_pending and not self.closed and not self._config_received:
            self._voice_boot_pending = False
            if self.cfg["voice_enabled"] and not self.user_muted and not self._voice_started:
                self._start_voice_stack()
        return False

    def close(self):
        if self.closed:
            return
        self.closed = True
        self._voice_boot_pending = False
        self._stop_voice_stack(sync=True)
        self.writer.close()

    def _start_stdin_reader(self):
        stream = self.stdin_stream

        def read():
            try:
                for line in stream:
                    msg = parse_message(line)
                    if msg is not None:
                        self.loop.idle_add(self.handle_stdin, msg)
            except (OSError, ValueError):
                pass
            self.loop.idle_add(self.handle_stdin, None)

        threading.Thread(target=read, daemon=True).start()

    def handle_stdin(self, msg):
        if self.closed:
            return False
        if msg is None or msg.get("t") == "quit":
            self.leave()
            return False
        kind = msg.get("t")
        if kind == "config":
            self.apply_config(msg)
        elif kind == "mute":
            muted = bool(msg.get("muted", False))
            self.set_mute(muted, snooze_secs=msg.get("snooze_secs"), emit_event=False)
            if muted:
                self.close_pill()
        elif kind == "show":
            open_panel = bool(msg.get("panel", False))
            self._touch_activity()
            self.manual_show = True
            self.manual_hide = False
            if open_panel:
                self.dialog.card = None
                self.panel_open = True
            self.dialog.stay()
            self.on_show(open_panel)
            self.sync_visibility()
        elif kind == "hide":
            self.manual_show = False
            self.manual_hide = True
            self.panel_open = False
            self.dialog.card = None
            if not self.dialog.busy and not self.dialog.approvals:
                self.dialog.hush()
                self.dialog.sleep()
            self.on_hide()
            self.sync_visibility()
        else:
            self._touch_activity()
            self.dialog.handle_backend(msg)
            if self.dialog.is_engaged():
                self.manual_hide = False
            self.sync_visibility()
        return False

    def apply_config(self, raw):
        first_config = not self._config_received
        self._config_received = True
        self._voice_boot_pending = False
        prev_voice = self.cfg["voice_enabled"]
        prev_auto_hide = self.cfg["auto_hide"]
        self.cfg = normalize_config(raw, base=self.cfg)
        self.dialog.awake = self.cfg["awake_secs"]
        if self.cfg["auto_hide"] != prev_auto_hide:
            if not self.cfg["auto_hide"]:
                self.manual_hide = False
            else:
                self.manual_show = False
        if first_config and not self._voice_started:
            if self.cfg["voice_enabled"] and not self.user_muted:
                self.deaf = ""
                self.voice_reason = ""
                self._start_voice_stack()
            else:
                self.dialog.sleep()
                self.emit_ready()
        elif self.cfg["voice_enabled"] != prev_voice:
            if self.cfg["voice_enabled"] and not self.user_muted:
                self.deaf = ""
                self.voice_reason = ""
                self._start_voice_stack()
            else:
                self._stop_voice_stack()
                self.dialog.sleep()
                self.emit_ready()
        self.sync_visibility()

    # Voice stack: tiny KWS + echo-cancel at startup; Nemotron ASR & Kokoro TTS lazy-loaded on wake only!

    def _start_voice_stack(self):
        self._voice_started = True
        self._echo_ready = False
        self.voice_gen += 1
        gen = self.voice_gen

        if not self.speech_mod.status():
            self.voice_reason = ""
        else:
            self.voice_reason = self.speech_mod.status()

        if not self.voice_mod.status():
            def boot_ears():
                clean_mic = self.echo.start()
                self.loop.idle_add(self._listen, gen, clean_mic)

            threading.Thread(target=boot_ears, daemon=True).start()
        else:
            self.deaf = self.voice_mod.status()
            self._echo_ready = True
            self.emit_ready()

    def _stop_tts(self, sync=True):
        """Unload Kokoro TTS cleanly (frees ~259 MB RSS while idle)."""
        self.hush()
        tts = self.tts
        self.tts = None
        self.playing = False
        self.waiting.clear()
        if tts is not None and tts.poll() is None:
            if sync:
                try:
                    tts.terminate()
                except OSError:
                    pass
                try:
                    tts.wait(timeout=1.5)
                except subprocess.TimeoutExpired:
                    try:
                        tts.kill()
                        tts.wait(timeout=1.0)
                    except (ProcessLookupError, subprocess.TimeoutExpired, OSError):
                        pass
                except (ProcessLookupError, OSError):
                    pass
            else:
                end_child(tts, sync=False)

    def _stop_voice_stack(self, sync=False):
        self.voice_gen += 1
        self._voice_started = False
        self._echo_ready = False
        self.hush()
        mic, tts = self.mic, self.tts
        self.mic = None
        self.tts = None
        if sync:
            live = [c for c in (mic, tts) if c is not None and c.poll() is None]
            for child in live:
                try:
                    child.terminate()
                except OSError:
                    pass
            for child in live:
                try:
                    child.wait(timeout=1.5)
                except subprocess.TimeoutExpired:
                    try:
                        child.kill()
                        child.wait(timeout=1.0)
                    except (ProcessLookupError, subprocess.TimeoutExpired, OSError):
                        pass
                except (ProcessLookupError, OSError):
                    pass
        else:
            end_child(mic, sync=False)
            end_child(tts, sync=False)
        self.playing = False
        self.waiting.clear()
        self.echo.stop()
        self.echo_active = False
        self.dialog.clean_mic = False
        self.level = 0.0

    def _listen(self, gen, clean_mic):
        if self.closed or gen != self.voice_gen or not self.cfg["voice_enabled"] or self.user_muted:
            self.echo.stop()
            return False
        self._echo_ready = True
        self.echo_active = bool(clean_mic)
        self.dialog.clean_mic = bool(clean_mic)
        try:
            cmd = self.voice_mod.command()
            self.mic = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
            )
        except (RuntimeError, OSError) as error:
            self.deaf = str(error)
            self.emit_ready()
            return False
        self._apply_mic_mute()
        self._read_mic(self.mic)
        self.emit_ready()
        return False

    def _read_mic(self, child):
        def read():
            try:
                for line in child.stdout:
                    try:
                        item = json.loads(line)
                    except ValueError:
                        continue
                    self.loop.idle_add(self._from_mic, child, item)
            except (OSError, ValueError):
                pass
            try:
                child.stdout.close()
            except OSError:
                pass
            self.loop.idle_add(self._from_mic, child, None)

        threading.Thread(target=read, daemon=True).start()

    def _from_mic(self, child, item):
        if child is not self.mic or self.closed:
            return False
        if item is None or (isinstance(item, list) and item and item[0] == "error"):
            self.mic = None
            self.level = 0.0
            self.deaf = item[1] if (isinstance(item, list) and len(item) > 1) else "Microphone stopped"
            self.emit_ready()
            return False
        if not isinstance(item, list) or len(item) < 2:
            return False
        topic, value = item[0], item[1]
        if topic == "level":
            self.level = float(value)
        elif topic == "ready":
            self.deaf = ""
            self.kws_active = value == "kws"
            self.dialog.awake = self.cfg["awake_secs"]
            if self.kws_active and (self.dialog.attentive() or self.dialog.approvals):
                self._send_mic_ctrl("W")
            self.emit_ready()
        elif topic == "wake":
            self._touch_activity()
            self.dialog.wake()
            self.manual_hide = False
            self.sync_visibility()
        elif topic in ("partial", "final"):
            self._touch_activity()
            was_engaged = self.dialog.is_engaged()
            self.dialog.heard(str(value), partial=(topic == "partial"))
            if self.dialog.is_engaged():
                self.manual_hide = False
            elif was_engaged and self.cfg["auto_hide"] and not self.panel_open:
                self.manual_show = False
            self.sync_visibility()
        return False

    def _start_tts(self):
        if self.tts is not None and self.tts.poll() is None:
            return True
        try:
            cmd = self.speech_mod.command()
            self.tts = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
            )
        except (RuntimeError, OSError) as error:
            self.voice_reason = str(error)
            self.tts = None
            self.emit_ready()
            return False
        child = self.tts

        def read():
            try:
                for line in child.stdout:
                    self.loop.idle_add(self._from_tts, child, line.strip())
            except (OSError, ValueError):
                pass
            try:
                child.stdout.close()
            except OSError:
                pass
            self.loop.idle_add(self._from_tts, child, None)

        threading.Thread(target=read, daemon=True).start()
        return True

    def _voice_failed(self, reason):
        reason = str(reason or "voice engine unavailable").strip()
        self.voice_reason = reason
        self.emit_ready()
        self.dialog.voice_failed(f"Voice reply failed: {reason}")
        self._touch_activity()
        self.sync_visibility()

    def speak(self, text):
        self.turn += 1
        if not self.cfg["voice_enabled"] or self.speech_mod.status():
            reason = "Voice disabled in settings" if not self.cfg["voice_enabled"] else self.speech_mod.status()
            self._voice_failed(reason)
            self._finished(self.turn)
            return
        if self.dialog.approvals and not self.dialog.clean_mic:
            self._set_auto_mute(True)
        self.waiting.append(text)
        self._next_tts()

    def _next_tts(self):
        if self.playing or not self.waiting:
            return
        if not self._start_tts():
            self.waiting.clear()
            self._voice_failed(self.voice_reason or "voice engine could not start")
            self._finished(self.turn)
            return
        text = self.waiting.pop(0)
        try:
            self.tts.stdin.write(json.dumps([text, self.cfg["voice"], self.cfg["pace"]], ensure_ascii=False) + "\n")
            self.tts.stdin.flush()
            self.playing = True
        except (OSError, ValueError) as error:
            self.playing = False
            self.waiting.clear()
            self._voice_failed(str(error) or "could not send text to the voice engine")
            self._finished(self.turn)

    def _from_tts(self, child, line):
        if child is not self.tts or self.closed or line == "ready":
            return False
        self.playing = False
        if line is None:
            self.tts = None
            was_talking = self.dialog.talking or bool(self.waiting)
            self.waiting.clear()
            if was_talking:
                self._voice_failed("voice engine stopped")
        elif line == "failed":
            self.waiting.clear()
            self._voice_failed("speech synthesis or playback failed")
        if self.waiting:
            self._next_tts()
        elif self.dialog.talking:
            self._finished(self.turn)
        return False

    def _finished(self, turn):
        if turn == self.turn and not self.closed:
            self._touch_activity()
            self._set_auto_mute(False)
            self.dialog.said()
            self.sync_visibility()
        return False

    def hush(self):
        self.turn += 1
        self.waiting.clear()
        if self.playing and self.tts and self.tts.poll() is None:
            try:
                self.tts.send_signal(signal.SIGUSR1)
            except OSError:
                pass
        self._set_auto_mute(False)

    def toggle_mute(self):
        if self.user_muted:
            self.set_mute(False, emit_event=True)
        else:
            self.snooze_mic(DEFAULT_SNOOZE_SECS)

    def _set_auto_mute(self, on):
        self.auto_muted = bool(on)
        self._apply_mic_mute()

    def _send_mic_ctrl(self, byte_str):
        if self.mic and self.mic.poll() is None:
            try:
                self.mic.stdin.write(byte_str)
                self.mic.stdin.flush()
            except (OSError, ValueError):
                pass

    def _apply_mic_mute(self):
        muted = self.user_muted or self.auto_muted
        self._send_mic_ctrl("0" if muted else "1")


def run():
    # Reserve real fd 1 for JSON-lines protocol output; send any C/GTK stdout noise to stderr.
    proto_stream = os.fdopen(os.dup(1), "w", encoding="utf-8", buffering=1)
    os.dup2(2, 1)
    writer = Writer(proto_stream)

    Gdk, Gio, GLib, Gtk, Layer = bindings()
    import cairo
    import gi

    import kit
    from island import HEAD, Face
    from kit import Island, Rows, Scroll, box, button, label, tool

    class Surface(Gtk.ApplicationWindow):
        def __init__(self, app, runtime):
            screen = app.screen()
            self.wide = min(W, screen[0])
            self.tall = max(320, min(H, screen[1] - 30))
            super().__init__(
                application=app,
                title="Muse",
                css_classes=["nova"],
                decorated=False,
                resizable=False,
                default_width=self.wide,
                default_height=self.tall,
            )
            self.r = runtime
            self.d = runtime.dialog
            Layer.init_for_window(self)
            Layer.set_layer(self, Layer.Layer.OVERLAY)
            Layer.set_namespace(self, "muse-pill")
            Layer.set_anchor(self, Layer.Edge.TOP, True)
            Layer.set_exclusive_zone(self, -1)
            Layer.set_margin(self, Layer.Edge.TOP, int(os.getenv("MUSE_PILL_TOP_GAP", "0")))
            Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)

            self.face = Face()
            self.gtk = Gtk.Settings.get_default()
            self.keyboard = False
            self.grab = False
            self.hiding = False
            self.opened_at = 0.0
            self.told = ()
            self.region = None
            self.last = time.monotonic()

            self.island = Island(self.face, self.wide, self.tall)
            for name, view, width in (
                ("ask", self.build_ask(), 390),
                ("card", self.build_card(), 340),
                ("panel", self.build_panel(), 340),
            ):
                self.island.add(name, view, width)

            click = Gtk.GestureClick()
            click.connect("released", lambda g, n, x, y: self.on_head(x, y) and self.toggle())
            move = Gtk.EventControllerMotion()
            move.connect("motion", lambda g, x, y: self.point(self.on_head(x, y)))
            move.connect("leave", lambda g: (self.point(False), self.loosen()))
            keys = Gtk.EventControllerKey()
            keys.connect("key-pressed", self.key)
            self.island.add_controller(click)
            self.island.add_controller(move)
            self.add_controller(keys)
            self.set_child(self.island)
            self.connect("map", lambda *_: self.update_region(True))
            # Auto-close open panel/reply when the user clicks any other window or desktop outside the pill.
            self.connect("notify::is-active", self._on_active_changed)
            self.add_tick_callback(self.frame)

            runtime.on_show = self.handle_show
            runtime.on_hide = self.handle_hide
            runtime.on_visibility = self.apply_visibility
            # Background timer keeps debounce, snooze, and auto-hide timers running while unmapped.
            GLib.timeout_add(120, self._bg_tick)

        @staticmethod
        def view(*children, gap=0, tools=()):
            head = box(False, 2, *tools, css=["head"], height_request=HEAD, halign=Gtk.Align.END)
            return box(True, 0, head, box(True, gap, *children), css=["sheet"])

        def _subtle_controls(self):
            """Two ultra-subtle icon-only controls: Mic-Off (15m snooze) and Close (×)."""
            return (
                tool("mic-off", self.r.snooze_mic, "Snooze microphone (15 min)", "subtle", size=14),
                tool("close", self.r.close_pill, "Close", "subtle", size=14),
            )

        def build_ask(self):
            """Destructive approval card: exact command text + minimal Allow / Deny only."""
            self.ask_badge = label("", "badge", wrap=False)
            self.ask_badge.set_visible(False)
            self.ask_title = label("", "serif", "question", width=32)
            self.ask_detail = label("", "mono", width=42, select=True)
            self.ask_detail_wrap = box(True, 0, self.ask_detail, css=["detail-box"])
            self.ask_detail_scroll = Scroll(self.ask_detail_wrap, 120)
            self.btn_allow = button("Allow", lambda: self.d.verdict(True, always=False), "primary")
            self.btn_deny = button("Deny", lambda: self.d.verdict(False, always=False), "quiet")
            self.ask_buttons = box(False, 10, self.btn_allow, self.btn_deny)
            return self.view(
                self.ask_title,
                self.ask_detail_scroll,
                self.ask_buttons,
                gap=10,
                tools=(self.ask_badge,),
            )

        def build_card(self):
            """Click-revealed reply view: clean clamped text + two subtle top-right icons only."""
            self.card_text = label("", "words", width=36, lines=3, select=True)
            return self.view(self.card_text, gap=0, tools=self._subtle_controls())

        def build_panel(self):
            """Compact sleek input view: short history + bare entry + two subtle top-right icons only."""
            self.talk = Rows(6)
            self.talk.set_valign(Gtk.Align.END)
            self.scroll = Scroll(self.talk, 110, 28)
            self.scroll.get_vadjustment().connect("changed", self.newest)
            self.entry = Gtk.Entry(placeholder_text="Ask Muse…", hexpand=True)
            self.entry.connect("activate", lambda *_: self.submit())
            self.entry.connect("changed", lambda *_: self.r.on_user_activity())
            return self.view(self.scroll, self.entry, gap=8, tools=self._subtle_controls())

        def line_widget(self, who, text):
            if who == "you":
                w = label(text, "you-say", width=28, lines=2, select=True)
                w.set_halign(Gtk.Align.END)
            else:
                cls = ("serif", "muse-says") if who == "muse" else ("went-wrong",)
                w = label(text, *cls, width=34, lines=3, select=True)
                w.set_halign(Gtk.Align.START)
            return w

        def still(self):
            return self.r.cfg["reduced_motion"] or not self.gtk.get_property("gtk-enable-animations")

        def want(self):
            if self.d.approvals:
                return "ask"
            if self.d.card is not None:
                return "card"
            if self.r.panel_open:
                return "panel"
            return None

        def head(self, view, mode):
            if view == "ask":
                item = self.d.current_approval
                return ("Destructive action" if (item and item.destructive) else "May I?"), True
            if mode == "working":
                return self.d.step or "Working…", False
            if view == "card":
                return "", False
            if mode == "listening" and self.d.partial:
                return self.d.partial, False
            return "", False

        def _on_active_changed(self, *_):
            if self.get_property("is-active"):
                return
            if time.monotonic() - self.opened_at < 0.25:
                return
            self.r.collapse_open_view()

        def refresh(self):
            d, view = self.d, self.want()
            item = d.current_approval
            self.island.danger = bool(item and item.destructive)
            if view == "ask" and item:
                self.ask_title.set_label(item.title)
                self.ask_detail.set_label(item.detail)
                self.ask_detail_scroll.set_visible(bool(item.detail))
                if item.destructive:
                    self.btn_allow.remove_css_class("primary")
                    self.btn_allow.add_css_class("danger")
                else:
                    self.btn_allow.remove_css_class("danger")
                    self.btn_allow.add_css_class("primary")
                if len(d.approvals) > 1:
                    self.ask_badge.set_label(f"1 of {len(d.approvals)}")
                    self.ask_badge.set_visible(True)
                else:
                    self.ask_badge.set_visible(False)
            elif view == "card" and d.card is not None:
                text, is_err = d.card
                self.card_text.set_label(text)
                if is_err:
                    self.card_text.add_css_class("went-wrong")
                else:
                    self.card_text.remove_css_class("went-wrong")
            elif view == "panel":
                self.draw_lines()

            if self.island.show(view):
                if view in ("panel", "card"):
                    self.opened_at = time.monotonic()
                if view == "panel":
                    self.talk.arrive(wait=0.04)

            # Release keyboard while Muse is working so desktop automation never types into the pill.
            # Take ON_DEMAND/EXCLUSIVE for open panel/card so clicking outside triggers notify::is-active.
            keyboard = (view == "ask") or (view in ("panel", "card") and not d.busy)
            if keyboard != self.keyboard:
                self.keyboard = keyboard
                if keyboard and self.grab:
                    Layer.set_keyboard_mode(self, Layer.KeyboardMode.EXCLUSIVE)
                    if os.getenv("HYPRLAND_INSTANCE_SIGNATURE"):
                        GLib.timeout_add(300, self.loosen)
                else:
                    self.loosen()
                self.grab = False
                if keyboard and view == "panel":
                    self.entry.grab_focus()

        def newest(self, adjustment):
            GLib.idle_add(lambda: adjustment.set_value(adjustment.get_upper() - adjustment.get_page_size()) and False)

        def loosen(self):
            Layer.set_keyboard_mode(self, Layer.KeyboardMode.ON_DEMAND if self.keyboard else Layer.KeyboardMode.NONE)
            return False

        def draw_lines(self):
            now = tuple(self.d.lines)[-6:]
            if now != self.told:
                same = next((k for k in range(min(len(now), len(self.told)), 0, -1) if self.told[-k:] == now[:k]), 0)
                for _ in range(len(self.told) - same):
                    first = self.talk.get_first_child()
                    if first is not None:
                        self.talk.remove(first)
                fresh = [self.line_widget(who, text) for who, text in now[same:]]
                for w in fresh:
                    self.talk.append(w)
                if self.told and fresh:
                    self.talk.arrive(*fresh)
                self.told = now
            self.scroll.set_visible(bool(now))

        def submit(self):
            text = self.entry.get_text().strip()
            if text:
                self.entry.set_text("")
                self.r.panel_open = False
                self.d.typed(text)
                self.r.sync_visibility()

        def on_head(self, x, y):
            left, top, w, h = self.island.bounds()
            # Exclude the subtle top-right icon buttons when expanded so clicking them doesn't double-toggle.
            right_margin = 62 if self.want() in ("panel", "card") else 0
            return left <= x <= left + w - right_margin and top <= y <= top + min(h, HEAD) and self.want() != "ask"

        def point(self, on):
            self.island.hover = on
            self.island.set_cursor_from_name("pointer" if on else None)

        def toggle(self):
            self.r.on_click()
            if self.r.panel_open or self.d.card is not None:
                self.grab = True
                self.opened_at = time.monotonic()

        def handle_show(self, open_panel):
            if open_panel:
                self.grab = True
                self.opened_at = time.monotonic()

        def handle_hide(self):
            self.grab = False

        def apply_visibility(self, visible):
            if visible:
                self.hiding = False
                self.island.alpha_target = 1.0
                if not self.get_visible():
                    self.last = time.monotonic()
                    if not self.still():
                        self.island.alpha.x, self.island.alpha.v = 0.0, 0.0
                        self.island.w.x = max(56.0, self.island.w.x - 14.0)
                    else:
                        self.island.alpha.x, self.island.alpha.v = 1.0, 0.0
                    self.refresh()
                    self.set_visible(True)
                    self.update_region(True)
            else:
                if self.keyboard:
                    self.keyboard = False
                    Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)
                if not self.get_visible():
                    return
                if self.still():
                    self.hiding = False
                    self.island.alpha.x, self.island.alpha.v = 0.0, 0.0
                    self.set_visible(False)
                else:
                    self.hiding = True
                    self.island.alpha_target = 0.0

        def key(self, controller, value, code, state):
            self.r.on_user_activity()
            if value != Gdk.KEY_Escape:
                return False
            if self.d.busy or self.d.talking:
                self.d.stop()
                self.r.sync_visibility()
            elif not self.d.approvals:
                self.r.dismiss_idle()
            return True

        def update_region(self, force=False):
            surface = self.get_surface()
            shape = tuple(round(v) for v in self.island.bounds())
            if surface and (force or shape != self.region):
                self.region = shape
                surface.set_input_region(cairo.Region(cairo.RectangleInt(*shape)))

        def _bg_tick(self):
            if self.r.closed:
                return False
            self.r.tick()
            return True

        def frame(self, *_):
            now = time.monotonic()
            dt = now - self.last
            mode = self.d.mode()
            calm = (
                mode in ("idle", "offline")
                and not self.hiding
                and not self.face.moving
                and not self.island.moving
            )
            if calm and dt < (0.03 if self.face.blinks else 0.1) and self.want() == self.island.at and not self.island.hover:
                return True
            self.last = now
            self.r.tick()
            if not self.get_visible():
                return True
            kit.FAST[0] = still = self.still()
            self.refresh()
            view = self.island.at
            words, title = self.head(view, mode)
            step_dt = min(dt, 0.034)
            self.face.advance(step_dt, mode, words, self.r.level, still, title)
            self.island.mode = mode
            self.island.advance(step_dt)
            if self.hiding and self.island.alpha.x < 0.02:
                self.hiding = False
                self.set_visible(False)
                return True
            self.update_region()
            self.island.queue_draw()
            return True

    app = Gtk.Application(application_id="app.museclient.Pill", flags=Gio.ApplicationFlags.NON_UNIQUE)

    def screen():
        found = Gdk.Display.get_default().get_monitors()
        sizes = [found.get_item(i).get_geometry() for i in range(found.get_n_items())]
        return min((g.width for g in sizes), default=W), min((g.height for g in sizes), default=H)

    app.screen = screen

    def activate(app):
        if app.get_windows():
            return
        app.hold()
        runtime = Runtime(GLib, writer, quit_=app.quit)
        theme.apply(Gtk, Gdk.Display.get_default(), theme.OVERLAY)
        window = Surface(app, runtime)
        app.surface, app.runtime = window, runtime
        app.connect("shutdown", lambda *_: (runtime.close(), window.island.clear()))
        try:
            gi.require_version("GLibUnix", "2.0")
            from gi.repository import GLibUnix
            add_signal = GLibUnix.signal_add
        except (ImportError, ValueError, AttributeError):
            add_signal = GLib.unix_signal_add
        for sig in (signal.SIGINT, signal.SIGTERM):
            add_signal(GLib.PRIORITY_HIGH, sig, app.quit)
        GLib.idle_add(runtime.start)

    app.connect("activate", activate)
    return app.run([])


if __name__ == "__main__":
    try:
        sys.exit(run())
    except (KeyboardInterrupt, BrokenPipeError):
        sys.exit(0)
    except Exception as exc:
        print(f"muse-pill: {exc}", file=sys.stderr, flush=True)
        sys.exit(1)
