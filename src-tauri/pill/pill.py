"""Muse floating top-of-screen Wayland dynamic island pill + hands-free voice runtime.

Controlled by muse-client's Rust backend over newline-delimited JSON on stdin/stdout.
Zero local LLM/agent logic lives here: Muse is the sole brain.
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

W, H = 680, 560


def end_child(child, sync=False):
    """Terminate a child process cleanly. Runs synchronously when `sync=True` (e.g. shutdown)."""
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
    """Bridges Dialog, stdin/stdout JSON protocol, Nemotron ASR, Kokoro TTS, and PipeWire echo-cancel."""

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
        self.auto_muted = False
        self.deaf = ""
        self.voice_reason = ""
        self.ears_active = False
        self.voice_active = False
        self.echo_active = False
        self.waiting = []
        self.playing = False
        self.turn = 0
        self.voice_gen = 0
        self._config_received = False
        self._voice_boot_pending = False
        self._voice_started = False

        # Visibility state shared between Runtime (headless/testable) and GTK Surface.
        self.visible = None
        self.manual_show = False
        self.manual_hide = False
        self.panel_open = False

        self.on_show = lambda panel: None
        self.on_hide = lambda: None
        self.on_visibility = lambda visible: None
        self.on_accounts = lambda: None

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

    def should_be_visible(self):
        if self.panel_open or self.dialog.is_engaged():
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
        was_open = bool(self.dialog.open)
        self.dialog.tick()
        # Once a wake session finishes and goes to sleep, clear any earlier manual_show pin.
        if was_open and not self.dialog.open and not self.panel_open and self.cfg["auto_hide"]:
            self.manual_show = False
        self.sync_visibility()

    def dismiss_idle(self):
        """Close panel/card and, when auto_hide is on and idle, hide without stopping Nemotron."""
        self.panel_open = False
        self.dialog.card = None
        if self.cfg["auto_hide"]:
            self.manual_show = False
            if not self.dialog.busy and not self.dialog.approvals:
                self.dialog.hush()
                self.dialog.sleep()
        self.sync_visibility()

    def emit_ready(self):
        ears_status = self.voice_mod.status()
        speech_status = self.speech_mod.status()
        ears_ok = bool(self.cfg["voice_enabled"] and not ears_status and not self.deaf)
        ears_reason = "" if ears_ok else (
            "Voice disabled in settings" if not self.cfg["voice_enabled"] else (self.deaf or ears_status)
        )
        voice_ok = bool(self.cfg["voice_enabled"] and not speech_status and not self.voice_reason)
        voice_reason = "" if voice_ok else (
            "Voice disabled in settings" if not self.cfg["voice_enabled"] else (self.voice_reason or speech_status)
        )
        self.ears_active = ears_ok
        self.voice_active = voice_ok
        self.emit(
            ready_event(
                ears=ears_ok,
                ears_reason=ears_reason,
                ears_path=self.voice_mod.model_path(),
                voice=voice_ok,
                voice_reason=voice_reason,
                voice_path=self.speech_mod.voice_path(),
                echo_cancel=self.echo_active,
            )
        )

    # Lifecycle

    def start(self, watch_stdin=True):
        if watch_stdin:
            self._start_stdin_reader()
            self.emit_ready()
            self.sync_visibility(force=True)
            if self.cfg["voice_enabled"]:
                self._voice_boot_pending = True
                self.loop.timeout_add(180, self._deferred_voice_boot)
        else:
            self.emit_ready()
            self.sync_visibility(force=True)
            if self.cfg["voice_enabled"]:
                self._start_voice_stack()
        return False

    def _deferred_voice_boot(self):
        if self._voice_boot_pending and not self.closed and not self._config_received:
            self._voice_boot_pending = False
            if self.cfg["voice_enabled"] and not self._voice_started:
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
        elif kind == "show":
            open_panel = bool(msg.get("panel", False))
            self.manual_show = True
            self.manual_hide = False
            if open_panel:
                self.dialog.card = None
                self.panel_open = True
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
            self.dialog.handle_backend(msg)
            if kind == "accounts":
                self.on_accounts()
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
        self.dialog.awake = 0 if (not self.cfg["voice_enabled"] or self.deaf) else self.cfg["awake_secs"]
        if self.cfg["auto_hide"] != prev_auto_hide:
            if not self.cfg["auto_hide"]:
                self.manual_hide = False
            else:
                self.manual_show = False
        if first_config and not self._voice_started:
            if self.cfg["voice_enabled"]:
                self.deaf = ""
                self.voice_reason = ""
                self._start_voice_stack()
            else:
                self.dialog.sleep()
                self.emit_ready()
        elif self.cfg["voice_enabled"] != prev_voice:
            if self.cfg["voice_enabled"]:
                self.deaf = ""
                self.voice_reason = ""
                self._start_voice_stack()
            else:
                self._stop_voice_stack()
                self.dialog.sleep()
                self.emit_ready()
        self.sync_visibility()

    # Voice stack (echo-cancel + Nemotron ASR + Kokoro TTS)

    def _start_voice_stack(self):
        self._voice_started = True
        self.voice_gen += 1
        gen = self.voice_gen

        if not self.voice_mod.status():
            # Start echo-cancel first so both voice.py (MUSE_PILL_SOURCE) and speech.py (MUSE_PILL_SINK)
            # inherit the virtual PipeWire echo-cancel devices.
            def boot_ears():
                clean_mic = self.echo.start()
                self.loop.idle_add(self._listen, gen, clean_mic)

            threading.Thread(target=boot_ears, daemon=True).start()
        else:
            self.deaf = self.voice_mod.status()
            self.dialog.awake = 0
            if not self.speech_mod.status():
                self.voice_reason = ""
                self._start_tts()
            else:
                self.voice_reason = self.speech_mod.status()
            self.emit_ready()

    def _stop_voice_stack(self, sync=False):
        self.voice_gen += 1
        self._voice_started = False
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
        if self.closed or gen != self.voice_gen or not self.cfg["voice_enabled"]:
            self.echo.stop()
            return False
        self.echo_active = bool(clean_mic)
        self.dialog.clean_mic = bool(clean_mic)
        if not self.speech_mod.status():
            self.voice_reason = ""
            self._start_tts()
        else:
            self.voice_reason = self.speech_mod.status()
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
            self.dialog.awake = 0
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
            self.dialog.awake = 0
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
            self.dialog.awake = self.cfg["awake_secs"]
            self.emit_ready()
        elif topic in ("partial", "final"):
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

    def speak(self, text):
        self.turn += 1
        if not self.cfg["voice_enabled"] or self.speech_mod.status():
            turn = self.turn
            self.loop.timeout_add(250, lambda: self._finished(turn))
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
            self._finished(self.turn)
            return
        text = self.waiting.pop(0)
        try:
            self.tts.stdin.write(json.dumps([text, self.cfg["voice"], self.cfg["pace"]], ensure_ascii=False) + "\n")
            self.tts.stdin.flush()
            self.playing = True
        except (OSError, ValueError):
            self.playing = False
            self._finished(self.turn)

    def _from_tts(self, child, line):
        if child is not self.tts or self.closed or line == "ready":
            return False
        self.playing = False
        if line is None:
            self.tts = None
            self.waiting.clear()
        if self.waiting:
            self._next_tts()
        elif self.dialog.talking:
            self._finished(self.turn)
        return False

    def _finished(self, turn):
        if turn == self.turn and not self.closed:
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
        self.user_muted = not self.user_muted
        self._apply_mic_mute()
        if self.user_muted:
            self.level = 0.0
            self.dialog.sleep()
        self.emit(mute_event(self.user_muted))
        self.sync_visibility()

    def _set_auto_mute(self, on):
        self.auto_muted = bool(on)
        self._apply_mic_mute()

    def _apply_mic_mute(self):
        if self.mic and self.mic.poll() is None:
            muted = self.user_muted or self.auto_muted
            try:
                self.mic.stdin.write("0" if muted else "1")
                self.mic.stdin.flush()
            except (OSError, ValueError):
                pass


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
    from kit import Glyph, Island, Rows, Scroll, box, button, label, tool

    class Surface(Gtk.ApplicationWindow):
        def __init__(self, app, runtime):
            screen = app.screen()
            self.wide = min(W, screen[0])
            self.tall = max(400, min(H, screen[1] - 30))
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
            self.told = ()
            self.accounts_sig = None
            self.region = None
            self.last = time.monotonic()

            self.island = Island(self.face, self.wide, self.tall)
            for name, view, width in (
                ("ask", self.build_ask(), 450),
                ("card", self.build_card(), 420),
                ("panel", self.build_panel(), 460),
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
            self.add_tick_callback(self.frame)

            runtime.on_show = self.handle_show
            runtime.on_hide = self.handle_hide
            runtime.on_visibility = self.apply_visibility
            runtime.on_accounts = self.rebuild_accounts
            # Background timer keeps auto-hide sleep/card timers running even while hidden/unmapped.
            GLib.timeout_add(250, self._bg_tick)

        @staticmethod
        def view(*children, gap=0, tools=()):
            head = box(False, 4, *tools, css=["head"], height_request=HEAD, halign=Gtk.Align.END)
            return box(True, 0, head, box(True, gap, *children), css=["sheet"])

        def build_ask(self):
            self.ask_badge = label("", "badge", wrap=False)
            self.ask_badge.set_visible(False)
            self.danger_banner = label("Destructive action — verify carefully before allowing", "danger-banner", width=44)
            self.danger_banner.set_visible(False)
            self.ask_title = label("", "serif", "question", width=34)
            self.ask_meta = label("", "hint", wrap=False, lines=1)
            self.ask_detail = label("", "mono", width=48, select=True)
            self.ask_detail_wrap = box(True, 0, self.ask_detail, css=["detail-box"])
            self.ask_detail_scroll = Scroll(self.ask_detail_wrap, 130)
            self.btn_allow = button("Allow", lambda: self.d.verdict(True, always=False), "primary")
            self.btn_deny = button("Deny", lambda: self.d.verdict(False, always=False), "quiet")
            self.btn_always = button("Always", lambda: self.d.verdict(True, always=True), "quiet")
            self.btn_always.set_visible(False)
            self.ask_buttons = box(False, 10, self.btn_allow, self.btn_deny, self.btn_always)
            self.ask_hint = label("", "hint", width=48)
            return self.view(
                self.danger_banner,
                self.ask_title,
                self.ask_meta,
                self.ask_detail_scroll,
                self.ask_buttons,
                self.ask_hint,
                gap=10,
                tools=(self.ask_badge,),
            )

        def build_card(self):
            self.card_text = label("", "words", width=44, lines=3, select=True)
            self.card_tokens = label("", "token-pill", wrap=False, lines=1)
            self.card_tokens.set_halign(Gtk.Align.START)
            self.card_tokens.set_visible(False)
            self.card_open = button("Open in Muse", self.open_card_in_muse, "open-muse")
            self.card_reply = button("Reply", self.open_panel_from_card, "quiet")
            footer = box(False, 8, self.card_open, self.card_reply)
            return self.view(
                self.card_text,
                self.card_tokens,
                footer,
                gap=10,
                tools=(tool("close", self.dismiss_card, "Dismiss"),),
            )

        def build_panel(self):
            self.chips = box(False, 6, css=["chips"])
            self.chips_scroll = Gtk.ScrolledWindow(
                hscrollbar_policy=Gtk.PolicyType.AUTOMATIC,
                vscrollbar_policy=Gtk.PolicyType.NEVER,
                propagate_natural_height=True,
                child=self.chips,
            )
            self.chips_scroll.set_visible(False)
            self.talk = Rows(10)
            self.talk.set_valign(Gtk.Align.END)
            self.scroll = Scroll(self.talk, 210, 48)
            self.scroll.get_vadjustment().connect("changed", self.newest)

            self.entry = Gtk.Entry(placeholder_text="Ask Muse…", hexpand=True)
            self.entry.connect("activate", lambda *_: self.submit())
            self.go = tool("up", self.submit, "Send", "primary", "icon")
            self.halt = button("Stop", self.d.stop, "quiet")
            self.halt.set_visible(False)
            self.where = label("", "hint", wrap=False, lines=1)

            self.mute_glyph = Glyph("mic")
            self.mute_btn = button("", self.r.toggle_mute, "icon", tip="Mute microphone", child=self.mute_glyph)
            self.open_btn = tool("external", lambda: self.r.open_app(self.d.active_account), "Open in Muse")
            return self.view(
                self.chips_scroll,
                self.scroll,
                box(False, 8, self.entry, self.halt, self.go),
                self.where,
                gap=10,
                tools=(self.mute_btn, self.open_btn, tool("close", self.close_panel, "Close")),
            )

        def open_card_in_muse(self):
            if self.d.card:
                _, _, _, acc, sess, _ = self.d.card
                self.r.open_app(acc or self.d.active_account, sess)
            else:
                self.r.open_app(self.d.active_account)

        def line_widget(self, who, text):
            if who == "you":
                w = label(text, "you-say", width=36, lines=3, select=True)
                w.set_halign(Gtk.Align.END)
            else:
                cls = ("serif", "muse-says") if who == "muse" else ("went-wrong",)
                w = label(text, *cls, width=44, lines=3, select=True)
                w.set_halign(Gtk.Align.START)
            return w

        def rebuild_accounts(self):
            sig = (
                self.d.active_account,
                tuple((a["id"], a["label"], a.get("busy", False)) for a in self.d.accounts),
            )
            if sig == self.accounts_sig:
                return
            self.accounts_sig = sig
            while (child := self.chips.get_first_child()) is not None:
                self.chips.remove(child)
            if not self.d.accounts:
                self.chips_scroll.set_visible(False)
                return
            for acc in self.d.accounts:
                acc_id = acc["id"]
                text = acc["label"] + (" ·" if acc.get("busy") else "")
                cls = ["chip", "active"] if acc_id == self.d.active_account else ["chip"]
                self.chips.append(button(text, lambda aid=acc_id: self.r.select_account(aid), *cls))
            self.chips_scroll.set_visible(True)

        def still(self):
            return self.r.cfg["reduced_motion"] or not self.gtk.get_property("gtk-enable-animations")

        def want(self):
            if self.d.approvals:
                return "ask"
            if self.r.panel_open:
                return "panel"
            return "card" if self.d.card else None

        def head(self, view, mode):
            if view == "ask":
                item = self.d.current_approval
                return ("Destructive action" if (item and item.destructive) else "May I?"), True
            if view == "card" and self.d.card:
                return self.d.card[0] or "Muse", True
            if mode == "working":
                return self.d.step or "Thinking", False
            if view == "panel":
                if mode == "listening":
                    return "Listening", False
                if mode == "speaking":
                    return "Talking", False
                return self.d._account_label(self.d.active_account), True
            return "", False

        def refresh(self):
            d, view = self.d, self.want()
            item = d.current_approval
            self.island.danger = bool(item and item.destructive)
            if view == "ask" and item:
                self.danger_banner.set_visible(item.destructive)
                self.ask_title.set_label(item.title)
                meta_parts = []
                if item.account:
                    meta_parts.append(d._account_label(item.account))
                if item.tool:
                    meta_parts.append(item.tool)
                self.ask_meta.set_label(" · ".join(meta_parts))
                self.ask_meta.set_visible(bool(meta_parts))
                self.ask_detail.set_label(item.detail)
                self.ask_detail_scroll.set_visible(bool(item.detail))
                if item.destructive:
                    self.btn_allow.remove_css_class("primary")
                    self.btn_allow.add_css_class("danger")
                else:
                    self.btn_allow.remove_css_class("danger")
                    self.btn_allow.add_css_class("primary")
                show_always = (item.session or item.always) and not item.destructive
                self.btn_always.set_visible(show_always)
                if show_always:
                    self.btn_always.set_child(Gtk.Label(label="This session" if item.session else "Always"))
                if len(d.approvals) > 1:
                    self.ask_badge.set_label(f"1 of {len(d.approvals)}")
                    self.ask_badge.set_visible(True)
                else:
                    self.ask_badge.set_visible(False)
                if self.r.ears_active and not self.r.user_muted:
                    self.ask_hint.set_label("Say “yes” or “no”, or click Allow / Deny.")
                else:
                    self.ask_hint.set_label("Click Allow or Deny.")
            elif view == "card" and d.card:
                _, text, is_err, _, _, tok_label = d.card
                self.card_text.set_label(text)
                if is_err:
                    self.card_text.add_css_class("went-wrong")
                else:
                    self.card_text.remove_css_class("went-wrong")
                if tok_label:
                    self.card_tokens.set_label(tok_label)
                    self.card_tokens.set_visible(True)
                else:
                    self.card_tokens.set_visible(False)
            elif view == "panel":
                self.rebuild_accounts()
                self.halt.set_visible(d.busy)
                self.go.set_visible(not d.busy)
                self.mute_btn.set_visible(self.r.ears_active)
                self.mute_glyph.set_kind("mic-off" if self.r.user_muted else "mic")
                if self.r.user_muted:
                    self.mute_btn.add_css_class("muted-on")
                    self.mute_btn.set_tooltip_text("Unmute microphone")
                else:
                    self.mute_btn.remove_css_class("muted-on")
                    self.mute_btn.set_tooltip_text("Mute microphone")
                if d.busy and d.step:
                    status_line = d.step
                elif d.token_label:
                    status_line = d.token_label
                elif not self.r.cfg["voice_enabled"]:
                    status_line = "Voice off · Typing only"
                elif not self.r.ears_active:
                    status_line = f"{self.r.deaf or 'Voice unavailable'} · Typing only"
                elif self.r.user_muted:
                    status_line = "Microphone muted · Typing only"
                else:
                    status_line = "Hands-free ready · Say “Hey Nova” or type"
                self.where.set_label(status_line)
                self.draw_lines()

            if self.island.show(view) and view == "panel":
                self.talk.arrive(wait=0.05)

            # Release keyboard while Muse is working so desktop automation never types into the pill.
            keyboard = (view == "ask") or (view == "panel" and not d.busy)
            if keyboard != self.keyboard:
                self.keyboard = keyboard
                if keyboard and self.grab:
                    Layer.set_keyboard_mode(self, Layer.KeyboardMode.EXCLUSIVE)
                    if os.getenv("HYPRLAND_INSTANCE_SIGNATURE"):
                        GLib.timeout_add(350, self.loosen)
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
            default_line = (
                ("muse", "Say “Hey Nova”, or type to Muse.")
                if (self.r.ears_active and not self.r.user_muted)
                else ("muse", "Type to Muse, or click Open in Muse.")
            )
            now = tuple(self.d.lines)[-14:] or (default_line,)
            if now != self.told:
                same = next((k for k in range(min(len(now), len(self.told)), 0, -1) if self.told[-k:] == now[:k]), 0)
                for _ in range(len(self.told) - same):
                    first = self.talk.get_first_child()
                    if first is not None:
                        self.talk.remove(first)
                fresh = [self.line_widget(who, text) for who, text in now[same:]]
                for w in fresh:
                    self.talk.append(w)
                if self.told:
                    self.talk.arrive(*fresh)
                self.told = now

        def submit(self):
            text = self.entry.get_text().strip()
            if text:
                self.entry.set_text("")
                self.d.typed(text)
                self.r.sync_visibility()

        def on_head(self, x, y):
            left, top, w, h = self.island.bounds()
            return left <= x <= left + w and top <= y <= top + min(h, HEAD) and self.want() != "ask"

        def point(self, on):
            self.island.hover = on
            self.island.set_cursor_from_name("pointer" if on else None)

        def toggle(self):
            self.d.card = None
            self.r.panel_open = self.grab = not self.r.panel_open
            if not self.r.panel_open and self.r.cfg["auto_hide"]:
                self.r.dismiss_idle()
            else:
                self.r.sync_visibility()

        def close_panel(self):
            self.r.dismiss_idle()

        def open_panel_from_card(self):
            self.d.card = None
            self.r.panel_open = self.grab = True
            self.r.sync_visibility()

        def dismiss_card(self):
            self.r.dismiss_idle()

        def handle_show(self, open_panel):
            if open_panel:
                self.grab = True

        def handle_hide(self):
            self.grab = False

        def apply_visibility(self, visible):
            if visible:
                if not self.get_visible():
                    self.last = time.monotonic()
                    self.refresh()
                    self.set_visible(True)
                    self.update_region(True)
            else:
                if self.keyboard:
                    self.keyboard = False
                    Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)
                if self.get_visible():
                    self.set_visible(False)

        def key(self, controller, value, code, state):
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
            calm = mode in ("idle", "offline") and not self.face.moving and not self.island.moving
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
            self.face.advance(min(dt, 0.1), mode, words, self.r.level, still, title)
            self.island.mode = mode
            self.island.advance(min(dt, 0.034))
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
        # Keep the GTK main loop alive even when the pill window is hidden under auto_hide.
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
        # Do NOT unconditionally show the window here: runtime.start() applies auto_hide visibility.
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
