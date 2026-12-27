"""Unit tests for the Muse top-of-screen pill package.

Covers:
- JSON-lines protocol parsing, formatting, and config clamping
- Hands-free "Hey Nova" wake word & speech endpoint/unfinished handling
- Instant barge-in interruption (with and without echo cancellation)
- Strict voice approval matching ("yes"/"no" vs loose sentences that MUST NOT approve)
- Approval queueing, destructive flags, exact ID matching, and approval_cleared
- Local Nemotron/Kokoro model discovery & graceful degradation when binaries/models are missing
"""
import io
import json
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

PILL_DIR = Path(__file__).resolve().parent
if str(PILL_DIR) not in sys.path:
    sys.path.insert(0, str(PILL_DIR))

import dialog  # noqa: E402
import island  # noqa: E402
import pill  # noqa: E402
import protocol  # noqa: E402
import speech  # noqa: E402
import theme  # noqa: E402
import voice  # noqa: E402


class FakeLoop:
    """Synchronous GLib loop stand-in for testing Runtime without GTK."""

    def __init__(self):
        self.timeouts = []

    def idle_add(self, fn, *args):
        fn(*args)
        return 1

    def timeout_add(self, ms, fn, *args):
        self.timeouts.append((ms, fn, args))
        return len(self.timeouts)

    def run_timeouts(self):
        pending = list(self.timeouts)
        self.timeouts.clear()
        for _, fn, args in pending:
            fn(*args)


class ProtocolTests(unittest.TestCase):
    def test_parse_valid_and_invalid_lines(self):
        self.assertIsNone(protocol.parse_message(""))
        self.assertIsNone(protocol.parse_message("   \n"))
        self.assertIsNone(protocol.parse_message("not json"))
        self.assertIsNone(protocol.parse_message("[1, 2, 3]"))
        self.assertIsNone(protocol.parse_message('{"no_tag": true}'))
        msg = protocol.parse_message('{"t": "status", "state": "working", "label": "Screenshot"}\n')
        self.assertEqual(msg["t"], "status")
        self.assertEqual(msg["label"], "Screenshot")

    def test_format_and_builders(self):
        line = protocol.format_message(protocol.say_event("open spotify", account="alice@example.com", via="voice"))
        parsed = json.loads(line)
        self.assertEqual(parsed, {"t": "say", "text": "open spotify", "account": "alice@example.com", "via": "voice"})

        # Non-"voice" via coerces to "text"
        self.assertEqual(protocol.say_event("hi", via="other")["via"], "text")

        # Approval denies always=False even if always=True passed with allow=False
        self.assertEqual(
            protocol.approval_event(42, allow=False, always=True),
            {"t": "approval", "id": 42, "decision": "deny", "always": False},
        )
        self.assertEqual(
            protocol.approval_event(42, allow=True, always=True),
            {"t": "approval", "id": 42, "decision": "allow", "always": True},
        )

        # Ready event carries schema version and capability fields
        r = protocol.ready_event(ears=True, voice=False, voice_reason="missing", echo_cancel=True)
        self.assertEqual(r["t"], "ready")
        self.assertEqual(r["version"], protocol.PROTOCOL_VERSION)
        self.assertTrue(r["ears"])
        self.assertFalse(r["voice"])
        self.assertEqual(r["voice_reason"], "missing")
        self.assertTrue(r["echo_cancel"])

        with self.assertRaises(ValueError):
            protocol.format_message({"missing_t": 1})

    def test_config_normalization_and_clamping(self):
        cfg = protocol.normalize_config({"awake_secs": 9999, "pace": 99, "voice": "Unknown", "voice_enabled": False})
        self.assertFalse(cfg["voice_enabled"])
        self.assertEqual(cfg["awake_secs"], 600)
        self.assertEqual(cfg["pace"], 2)
        self.assertEqual(cfg["voice"], "Heart")

        merged = protocol.normalize_config({"voice": "Michael", "pace": 0, "reduced_motion": True}, base=cfg)
        self.assertEqual(merged["voice"], "Michael")
        self.assertEqual(merged["pace"], 0)
        self.assertTrue(merged["reduced_motion"])
        self.assertFalse(merged["voice_enabled"])

    def test_writer_emits_ndjson(self):
        buf = io.StringIO()
        w = protocol.Writer(buf)
        self.assertTrue(w.send(protocol.stop_event("alice")))
        self.assertTrue(w.send(protocol.open_app_event(None, "pill-9")))
        self.assertTrue(w.send(protocol.session_end_event("alice", "pill-9")))
        self.assertTrue(w.send(protocol.visibility_event(False)))
        lines = buf.getvalue().splitlines()
        self.assertEqual(len(lines), 4)
        self.assertEqual(json.loads(lines[0]), {"t": "stop", "account": "alice"})
        self.assertEqual(json.loads(lines[1]), {"t": "open_app", "account": None, "session": "pill-9"})
        self.assertEqual(json.loads(lines[2]), {"t": "session_end", "account": "alice", "session": "pill-9"})
        self.assertEqual(json.loads(lines[3]), {"t": "visibility", "visible": False})

    def test_token_summary_formatting_and_auto_hide_config(self):
        cfg = protocol.normalize_config({})
        self.assertTrue(cfg["auto_hide"])
        cfg2 = protocol.normalize_config({"auto_hide": False}, base=cfg)
        self.assertFalse(cfg2["auto_hide"])

        # Explicit label takes precedence
        self.assertEqual(
            protocol.format_token_summary({"total_tokens": 1840, "label": "~1,840 tokens (1.4k in · 420 out)"}),
            "~1,840 tokens (1.4k in · 420 out)",
        )
        # Fallback formatting from counts
        self.assertEqual(
            protocol.format_token_summary({
                "input_tokens": 1400,
                "output_tokens": 420,
                "total_tokens": 1820,
                "image_tokens": 0,
                "tool_calls": 3,
                "estimated": True,
            }),
            "~1.8k tokens · 1.4k in · 420 out · 3 tools",
        )
        # Exact counts omit tilde
        self.assertEqual(
            protocol.format_token_summary({
                "input_tokens": 500,
                "output_tokens": 120,
                "total_tokens": 620,
                "estimated": False,
            }),
            "620 tokens · 500 in · 120 out",
        )
        self.assertEqual(protocol.format_token_summary({"total_tokens": 0}), "")


class DialogBase(unittest.TestCase):
    def setUp(self):
        self.t = 100.0
        self.io = Mock()
        self.d = dialog.Dialog(self.io, clock=lambda: self.t, awake=30, commit_delay=0.0)

    def emitted(self):
        return [c.args[0] for c in self.io.emit.call_args_list]

    def says(self):
        return [m for m in self.emitted() if m["t"] == "say"]


class WakeWordAndBargeInTests(DialogBase):
    def test_wake_word_gates_listening(self):
        for ignored in ("open chrome", "I read about nova yesterday", "okay computer open chrome", "yes", "stop"):
            self.d.heard(ignored)
        self.io.emit.assert_not_called()

        self.d.heard("Hey Nova, open Chrome.")
        self.assertEqual(self.says(), [{"t": "say", "text": "open Chrome", "account": None, "via": "voice"}])

    def test_wake_word_variants(self):
        for line in (
            "Hay Nova, what time is it",
            "Hanova, what time is it",
            "He Nova what time is it",
            "OK Nova what time is it",
            "Nova what time is it",
            "um hey Nova what time is it",
        ):
            with self.subTest(line):
                self.d.busy = False
                self.d.heard(line)
                self.assertEqual(self.says()[-1]["text"], "what time is it")
                self.assertEqual(self.says()[-1]["via"], "voice")

    def test_wake_word_alone_keeps_listening_until_timeout(self):
        self.d.heard("Hey Nova")
        self.assertEqual(self.d.mode(), "listening")
        self.t += 31
        self.d.tick()
        self.assertEqual(self.d.mode(), "idle")
        self.d.heard("open terminal")
        self.assertEqual(self.says(), [])

    def test_go_to_sleep_stops_and_sleeps_without_resetting_session(self):
        self.d.heard("Hey Nova, check my calendar")
        self.assertTrue(self.d.busy)
        self.d.heard("go to sleep")
        self.assertFalse(self.d.attentive())
        # Must emit stop, and MUST NOT emit session_end on short sleep (session reused across turns)
        self.assertEqual([m["t"] for m in self.emitted()], ["say", "stop"])

    def test_typed_input_uses_text_via_and_selected_account(self):
        self.d.handle_backend({
            "t": "accounts",
            "active": "work@example.com",
            "items": [
                {"id": "personal@example.com", "label": "Personal", "busy": False},
                {"id": "work@example.com", "label": "Work", "busy": False},
            ],
        })
        self.d.typed("summarize today's notes")
        self.assertEqual(
            self.says(),
            [{"t": "say", "text": "summarize today's notes", "account": "work@example.com", "via": "text"}],
        )

    def test_barge_in_while_speaking_with_clean_mic(self):
        self.d.clean_mic = True
        self.d.heard("Hey Nova tell me the weather")
        self.d.handle_backend({
            "t": "reply",
            "text": "It will be sunny in Kathmandu all day with a light breeze.",
            "speak": "It will be sunny in Kathmandu all day with a light breeze.",
        })
        self.assertTrue(self.d.talking)

        # Own echo must be ignored
        self.d.heard("sunny in Kathmandu", partial=True)
        self.d.heard("it will be sunny all day")
        self.io.hush.assert_not_called()

        # Real barge-in immediately hushes TTS and listens
        self.d.heard("actually what about tomorrow", partial=True)
        self.io.hush.assert_called_once()
        self.assertFalse(self.d.talking)
        self.d.heard("actually what about tomorrow")
        self.assertEqual(self.says()[-1]["text"], "actually what about tomorrow")
        self.assertEqual(self.says()[-1]["via"], "voice")

    def test_barge_in_without_echo_cancel_only_orders_or_wake_interrupt(self):
        self.d.clean_mic = False
        self.d.heard("Hey Nova tell me the weather")
        self.d.handle_backend({"t": "reply", "text": "Rain all afternoon."})
        self.assertTrue(self.d.talking)

        self.d.heard("what about tomorrow then")
        self.io.hush.assert_not_called()

        self.d.heard("stop", partial=True)
        self.io.hush.assert_called_once()
        self.assertFalse(self.d.talking)

    def test_barge_in_while_working_forwards_command_without_stopping(self):
        self.d.clean_mic = True
        self.d.heard("Hey Nova clean up downloads")
        self.assertTrue(self.d.busy)
        self.d.heard("only the zip files please")
        self.assertTrue(self.d.busy)
        self.assertNotIn("stop", [m["t"] for m in self.emitted()])
        self.assertEqual(self.says()[-1]["text"], "only the zip files please")

    def test_stop_command_sends_stop(self):
        self.d.heard("Hey Nova run the build")
        self.d.heard("stop")
        self.assertEqual(self.emitted()[-1], {"t": "stop", "account": None})

    def test_be_quiet_hushes_without_stopping_work(self):
        self.d.heard("Hey Nova organize files")
        self.d.say("Working on your files now.")
        self.d.heard("stop talking")
        self.assertFalse(self.d.talking)
        self.assertTrue(self.d.busy)
        self.assertEqual([m["t"] for m in self.emitted()], ["say"])

    def test_spoken_strips_markdown_code_and_urls(self):
        raw = "Check **status** at https://www.github.com/org/repo and run ```rm -rf /tmp/x``` `ls` — 7.40 GiB (50%)."
        out = dialog.spoken(raw)
        self.assertNotIn("```", out)
        self.assertNotIn("https://", out)
        self.assertIn("Github", out)
        self.assertIn("7.4 gigs", out)
        self.assertIn("50 percent", out)


class StrictApprovalTests(DialogBase):
    def _queue(self, approval_id=7, title="Run shell command", detail="rm -rf /tmp/old", destructive=True, always=True):
        self.d.handle_backend({
            "t": "approval",
            "id": approval_id,
            "account": "work@example.com",
            "title": title,
            "detail": detail,
            "tool": "shell",
            "destructive": destructive,
            "always": always,
            "session": False,
        })
        self.d.said()
        self.io.emit.reset_mock()

    def test_strict_yes_approves_with_exact_id_and_never_always(self):
        for phrase in ("yes", "yeah go ahead", "sure", "do it", "yes please", "allow it", "confirm action", "okay, go ahead"):
            with self.subTest(phrase):
                self._queue(approval_id=19)
                self.d.heard(phrase)
                self.assertEqual(
                    self.emitted(),
                    [{"t": "approval", "id": 19, "decision": "allow", "always": False}],
                )
                self.assertIsNone(self.d.current_approval)

    def test_strict_no_denies_with_exact_id(self):
        for phrase in ("no", "nope", "don't", "don't run it", "not now", "do not confirm", "deny", "reject"):
            with self.subTest(phrase):
                self._queue(approval_id=23)
                self.d.heard(phrase)
                self.assertEqual(
                    self.emitted(),
                    [{"t": "approval", "id": 23, "decision": "deny", "always": False}],
                )

    def test_loose_sentences_must_never_approve(self):
        loose_phrases = (
            "okay",
            "hmm",
            "right",
            "yes but later",
            "go ahead and delete everything",
            "I said yes to him yesterday",
            "confirm the other thing",
            "sure thing maybe tomorrow",
            "no, wait, actually let me check",
        )
        for phrase in loose_phrases:
            with self.subTest(phrase):
                self._queue(approval_id=31)
                self.d.heard(phrase)
                approvals_sent = [m for m in self.emitted() if m["t"] == "approval" and m["decision"] == "allow"]
                self.assertEqual(approvals_sent, [], f"Loose phrase unexpectedly approved: {phrase!r}")

    def test_partial_yes_never_approves(self):
        self._queue(approval_id=41)
        self.d.heard("yes", partial=True)
        self.io.emit.assert_not_called()
        self.assertIsNotNone(self.d.current_approval)

    def test_explicit_correction_denies_and_forwards_instruction(self):
        self._queue(approval_id=45)
        self.d.heard("no, send it to Sam instead")
        self.assertEqual(
            self.emitted(),
            [
                {"t": "approval", "id": 45, "decision": "deny", "always": False},
                {"t": "say", "text": "no, send it to Sam instead", "account": None, "via": "voice"},
            ],
        )

    def test_destructive_action_blocks_always_even_on_button_click(self):
        self._queue(approval_id=50, destructive=True, always=True)
        self.d.verdict(True, always=True)
        self.assertEqual(
            self.emitted(),
            [{"t": "approval", "id": 50, "decision": "allow", "always": False}],
        )

    def test_approval_cleared_dismisses_matching_id_and_advances_queue(self):
        self._queue(approval_id=10, title="First action", destructive=False)
        self.d.handle_backend({
            "t": "approval",
            "id": 11,
            "title": "Second action",
            "detail": "ls -la",
            "destructive": False,
        })
        self.assertEqual(len(self.d.approvals), 2)
        self.d.handle_backend({"t": "approval_cleared", "id": 10})
        self.assertEqual(len(self.d.approvals), 1)
        self.assertEqual(self.d.current_approval.id, 11)
        self.d.handle_backend({"t": "approval_cleared", "id": None})
        self.assertEqual(len(self.d.approvals), 0)

    def test_stop_denies_pending_approval_and_stops_turn(self):
        self.d.busy = True
        self._queue(approval_id=77)
        self.d.heard("stop")
        self.assertEqual(
            self.emitted(),
            [
                {"t": "approval", "id": 77, "decision": "deny", "always": False},
                {"t": "stop", "account": None},
            ],
        )


class GracefulDegradationAndDiscoveryTests(unittest.TestCase):
    def test_missing_voice_and_ears_degrades_gracefully(self):
        class MissingVoice:
            @staticmethod
            def status():
                return "Nemotron ASR model not found"

            @staticmethod
            def model_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class MissingSpeech:
            @staticmethod
            def status():
                return "Kokoro voices not found"

            @staticmethod
            def voice_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class MissingEcho:
            def start(self):
                return False

            def stop(self):
                pass

        buf = io.StringIO()
        loop = FakeLoop()
        rt = pill.Runtime(
            loop=loop,
            writer=protocol.Writer(buf),
            voice_backend=MissingVoice,
            speech_backend=MissingSpeech,
            echo_cls=MissingEcho,
        )
        rt.start(watch_stdin=False)

        events = [json.loads(line) for line in buf.getvalue().splitlines()]
        ready_events = [e for e in events if e["t"] == "ready"]
        self.assertTrue(ready_events)
        last_ready = ready_events[-1]
        self.assertFalse(last_ready["ears"])
        self.assertIn("Nemotron", last_ready["ears_reason"])
        self.assertFalse(last_ready["voice"])
        self.assertIn("Kokoro", last_ready["voice_reason"])
        self.assertFalse(last_ready["echo_cancel"])

        # Typing, approvals, replies, and Open in Muse all still work cleanly!
        rt.dialog.typed("check server status")
        rt.handle_stdin({"t": "reply", "text": "All systems green.", "error": False})
        loop.run_timeouts()
        self.assertFalse(rt.dialog.talking)
        rt.handle_stdin({"t": "approval", "id": 9, "title": "Click OK", "detail": "button", "destructive": False})
        rt.dialog.verdict(True)
        rt.open_app("alice@example.com")

        all_events = [json.loads(line) for line in buf.getvalue().splitlines()]
        types = [e["t"] for e in all_events]
        self.assertIn("say", types)
        self.assertIn("approval", types)
        self.assertIn("open_app", types)
        rt.close()

    def test_model_discovery_reuses_nova_and_scribe_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Fake Scribe layout
            scribe_py = root / "work/tools/scribe/.venv/bin/python"
            scribe_py.parent.mkdir(parents=True)
            scribe_py.write_text("#!/bin/sh\n")
            scribe_model = root / "work/tools/scribe/models/sherpa-onnx-nemotron-speech-streaming-en-0.6b-560ms-int8"
            scribe_model.mkdir(parents=True)
            for f in voice.FILES:
                (scribe_model / f).write_bytes(b"x")

            py_found, model_found = voice.discover(home=root, xdg_data=root / ".local/share", env={})
            self.assertEqual(py_found, scribe_py)
            self.assertEqual(model_found, scribe_model)

            # Fake Nova Kokoro layout
            nova_voices = root / ".local/share/nova/voices"
            (nova_voices / "venv/bin").mkdir(parents=True)
            (nova_voices / "venv/bin/python").write_text("#!/bin/sh\n")
            (nova_voices / speech.MODEL).write_bytes(b"x")
            (nova_voices / speech.BANK).write_bytes(b"x")

            voices_found = speech.discover(home=root, xdg_data=root / ".local/share", env={})
            self.assertEqual(voices_found, nova_voices)

            # Missing paths return None cleanly
            empty = root / "empty"
            empty.mkdir()
            self.assertEqual(voice.discover(home=empty, xdg_data=empty, env={}), (None, None))
            self.assertIsNone(speech.discover(home=empty, xdg_data=empty, env={}))

    def test_theme_fonts_and_spring_do_not_crash_without_bundled_fonts(self):
        # Must return bool and never raise when Instrument fonts are absent
        result = theme.fonts()
        self.assertIsInstance(result, bool)

        # Spring converges cleanly
        s = island.Spring(0.0)
        for _ in range(80):
            s.step(100.0, 0.016, frequency=19, damping=0.8)
        self.assertAlmostEqual(s.x, 100.0, delta=0.5)

    def test_echo_starts_before_speech_and_kokoro_is_lazy_loaded_and_unloaded_on_sleep(self):
        events = []
        mic_ready = threading.Event()
        seen_sink = []
        popen_kwargs = []
        spawned = {}

        class BlockingStdout:
            def __init__(self, stop_evt):
                self._stop = stop_evt

            def __iter__(self):
                self._stop.wait(timeout=5.0)
                return iter(())

            def close(self):
                self._stop.set()

        class FakeProc:
            def __init__(self, name):
                self.name = name
                self._stop = threading.Event()
                self.stdin = io.StringIO()
                self.stdout = BlockingStdout(self._stop)
                self.terminated = False
                self.waited = False

            def poll(self):
                return 0 if self.waited else None

            def terminate(self):
                self.terminated = True
                self._stop.set()

            def wait(self, timeout=None):
                self.waited = True
                self._stop.set()
                return 0

            def kill(self):
                self.terminated = True
                self._stop.set()

            def send_signal(self, sig):
                pass

        class ReadyVoice:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def model_path():
                return "/tmp/ears"

            @staticmethod
            def command():
                return ["fake-voice"]

        class ReadySpeech:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def voice_path():
                return "/tmp/voices"

            @staticmethod
            def command():
                return ["fake-speech"]

        class TrackingEcho:
            def __init__(self):
                self.stopped = False

            def start(self):
                events.append("echo.start")
                os.environ["MUSE_PILL_SINK"] = "muse_pill_voice"
                return True

            def stop(self):
                self.stopped = True
                os.environ.pop("MUSE_PILL_SINK", None)

        def fake_popen(cmd, **kwargs):
            popen_kwargs.append((cmd[0], kwargs))
            proc = FakeProc(cmd[0])
            spawned[cmd[0]] = proc
            if cmd[0] == "fake-speech":
                events.append("speech.spawn")
                seen_sink.append(os.environ.get("MUSE_PILL_SINK"))
            elif cmd[0] == "fake-voice":
                events.append("voice.spawn")
                mic_ready.set()
            return proc

        now = [100.0]
        buf = io.StringIO()
        loop = FakeLoop()
        try:
            with patch.object(pill.subprocess, "Popen", side_effect=fake_popen):
                rt = pill.Runtime(
                    loop=loop,
                    writer=protocol.Writer(buf),
                    clock=lambda: now[0],
                    voice_backend=ReadyVoice,
                    speech_backend=ReadySpeech,
                    echo_cls=TrackingEcho,
                )
                rt.start(watch_stdin=False)
                self.assertTrue(mic_ready.wait(timeout=2.0), "mic did not start")

                # Idle startup: echo + voice started, Kokoro speech.py is NOT spawned (0 MB idle RAM)!
                self.assertEqual(events, ["echo.start", "voice.spawn"])
                self.assertIsNone(rt.tts)

                # Wake word lazily spawns Kokoro with MUSE_PILL_SINK inherited & same process group!
                rt._from_mic(rt.mic, ["final", "Hey Nova check status"])
                now[0] += 0.5
                rt.tick()
                self.assertEqual(events, ["echo.start", "voice.spawn", "speech.spawn"])
                self.assertEqual(seen_sink, ["muse_pill_voice"])
                self.assertIsNotNone(rt.tts)
                for name, kw in popen_kwargs:
                    self.assertFalse(kw.get("start_new_session", False), f"{name} must stay in pill process group")

                tts_proc = rt.tts
                # Going to sleep synchronously terminates and reaps Kokoro TTS while keeping mic alive!
                rt.handle_stdin({"t": "reply", "text": "All good.", "speak": ""})
                now[0] += 35.0
                rt.tick()
                self.assertIsNone(rt.tts)
                self.assertTrue(tts_proc.terminated and tts_proc.waited)
                self.assertIsNotNone(rt.mic)

                mic_proc = rt.mic
                rt.close()
                self.assertTrue(mic_proc.terminated and mic_proc.waited)
                self.assertTrue(rt.echo.stopped)
        finally:
            os.environ.pop("MUSE_PILL_SINK", None)

    def test_initial_config_voice_disabled_avoids_spurious_voice_boot(self):
        echo_started = []
        voice_cmds = []
        speech_cmds = []

        class ReadyVoice:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def model_path():
                return "/tmp/ears"

            @staticmethod
            def command():
                voice_cmds.append(True)
                return ["fake-voice"]

        class ReadySpeech:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def voice_path():
                return "/tmp/voices"

            @staticmethod
            def command():
                speech_cmds.append(True)
                return ["fake-speech"]

        class TrackingEcho:
            def start(self):
                echo_started.append(True)
                return True

            def stop(self):
                pass

        buf = io.StringIO()
        loop = FakeLoop()
        # Keep stdin open via a pipe so reader thread does not immediately hit EOF
        r_fd, w_fd = os.pipe()
        try:
            with os.fdopen(r_fd, "r", encoding="utf-8") as r_stream, os.fdopen(w_fd, "w", encoding="utf-8") as w_stream:
                rt = pill.Runtime(
                    loop=loop,
                    writer=protocol.Writer(buf),
                    voice_backend=ReadyVoice,
                    speech_backend=ReadySpeech,
                    echo_cls=TrackingEcho,
                    stdin_stream=r_stream,
                )
                rt.start(watch_stdin=True)
                # Rust sends initial config with voice_enabled: false before deferred timer fires
                rt.handle_stdin({"t": "config", "voice_enabled": False, "awake_secs": 30, "voice": "Heart", "pace": 1})
                loop.run_timeouts()

                self.assertEqual(echo_started, [])
                self.assertEqual(voice_cmds, [])
                self.assertEqual(speech_cmds, [])

                ready_events = [json.loads(line) for line in buf.getvalue().splitlines() if '"ready"' in line]
                self.assertTrue(ready_events)
                self.assertFalse(ready_events[-1]["ears"])
                self.assertFalse(ready_events[-1]["voice"])
                rt.close()
                w_stream.close()
        except OSError:
            pass


class AutoHideCompactAndTokensTests(unittest.TestCase):
    def _make_runtime(self):
        class MissingVoice:
            @staticmethod
            def status():
                return "missing"

            @staticmethod
            def model_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class MissingSpeech:
            @staticmethod
            def status():
                return "missing"

            @staticmethod
            def voice_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class NoEcho:
            def start(self):
                return False

            def stop(self):
                pass

        self.t = 100.0
        self.buf = io.StringIO()
        self.loop = FakeLoop()
        self.vis_log = []
        rt = pill.Runtime(
            loop=self.loop,
            writer=protocol.Writer(self.buf),
            clock=lambda: self.t,
            voice_backend=MissingVoice,
            speech_backend=MissingSpeech,
            echo_cls=NoEcho,
        )
        rt.on_visibility = lambda v: self.vis_log.append(v)
        return rt

    def _events(self):
        return [json.loads(line) for line in self.buf.getvalue().splitlines()]

    def test_auto_hide_idle_wake_sleep_session_end_and_rehide(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        # Starts hidden when auto_hide=True (default)
        self.assertEqual(self.vis_log, [False])
        self.assertFalse(rt.visible)

        # Simulate wake word arriving from mic while hidden
        rt.dialog.awake = 30
        fake_mic = Mock()
        fake_mic.poll.return_value = None
        fake_mic.stdin = io.StringIO()
        rt.mic = fake_mic
        rt._from_mic(rt.mic, ["partial", "Hey Nova"])
        self.assertEqual(self.vis_log[-1], True)
        self.assertTrue(rt.visible)

        rt._from_mic(rt.mic, ["final", "Hey Nova check git status"])
        self.t += 0.5
        rt.tick()
        self.assertTrue(rt.dialog.busy)

        # Rust reports working status with exact command & dedicated pill session id
        rt.handle_stdin({
            "t": "status",
            "state": "working",
            "label": "Running: git status -sb",
            "account": "work@example.com",
            "session": "pill-42",
        })
        self.assertEqual(rt.dialog.step, "Running: git status -sb")
        self.assertEqual(rt.dialog.current_session, "pill-42")

        # Rust sends concise reply with tokens -> reply MUST NOT auto-show card, tokens ignored!
        rt.handle_stdin({
            "t": "reply",
            "text": "Clean working tree on fix/pill-ux.",
            "speak": "",
            "account": "work@example.com",
            "session": "pill-42",
            "tokens": {
                "input_tokens": 1200,
                "output_tokens": 240,
                "total_tokens": 1440,
                "tool_calls": 1,
                "estimated": True,
                "label": "~1,440 tokens (1.2k in · 240 out · 1 tool)",
            },
        })
        self.loop.run_timeouts()
        self.assertIsNone(rt.dialog.card)
        self.assertEqual(rt.dialog.last_reply, ("Clean working tree on fix/pill-ux.", False))

        # Clicking the pill reveals ONLY the clean reply text; clicking again hides it
        rt.on_click()
        self.assertEqual(rt.dialog.card, ("Clean working tree on fix/pill-ux.", False))
        rt.on_click()
        self.assertIsNone(rt.dialog.card)

        # Open in Muse still passes exact pill session id (e.g. via voice "open muse")
        rt.open_app("work@example.com")
        open_events = [e for e in self._events() if e["t"] == "open_app"]
        self.assertEqual(open_events[-1], {"t": "open_app", "account": "work@example.com", "session": "pill-42"})

        # Advance past awake_secs quiet timeout -> auto-hides WITHOUT emitting session_end (reuses session!)
        self.t += 35.0
        rt.tick()
        self.assertFalse(rt.visible)
        self.assertEqual(self.vis_log[-1], False)
        session_ends = [e for e in self._events() if e["t"] == "session_end"]
        self.assertEqual(session_ends, [])
        self.assertEqual(rt.dialog.current_session, "pill-42")
        rt.close()

    def test_dismiss_idle_hides_immediately_and_preserves_session(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        self.assertFalse(rt.visible)

        rt.handle_stdin({"t": "show", "panel": True})
        self.assertTrue(rt.visible)
        rt.handle_stdin({"t": "status", "state": "working", "label": "Running: ls", "session": "pill-7"})
        rt.handle_stdin({"t": "reply", "text": "Done.", "session": "pill-7"})
        self.loop.run_timeouts()

        rt.dismiss_idle()
        self.assertFalse(rt.visible)
        session_ends = [e for e in self._events() if e["t"] == "session_end"]
        self.assertEqual(session_ends, [])
        self.assertEqual(rt.dialog.current_session, "pill-7")
        rt.close()

    def test_idle_hides_panel_card_and_manual_show_and_unloads(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        slept = []
        rt.on_sleep = lambda: slept.append(True)
        # Shown with panel, then no pill interaction at all
        rt.handle_stdin({"t": "show", "panel": True})
        self.assertTrue(rt.visible)
        self.assertTrue(rt.panel_open)
        self.t += 31.0
        rt.tick()
        self.assertFalse(rt.visible)
        self.assertFalse(rt.panel_open)
        self.assertFalse(rt.manual_show)
        self.assertTrue(slept)  # voice models unload on sleep
        # Reopening works and resets the idle clock
        rt.handle_stdin({"t": "show", "panel": False})
        self.assertTrue(rt.visible)
        self.t += 20.0
        rt.tick()
        self.assertTrue(rt.visible)
        self.t += 20.0
        rt.tick()
        self.assertFalse(rt.visible)
        self.assertFalse(rt.manual_show)
        # Reply card alone also idle-hides
        rt.handle_stdin({"t": "show", "panel": False})
        rt.dialog.card = ("Done.", False)
        rt.dialog.stay()
        rt.on_user_activity()
        self.t += 31.0
        rt.tick()
        self.assertFalse(rt.visible)
        self.assertIsNone(rt.dialog.card)
        rt.close()

    def test_typed_reply_never_speaks_and_voice_failure_is_visible(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        rt.handle_stdin({"t": "show", "panel": True})
        # Typed turn: Rust sends speak="" -> no TTS attempt, no error card
        rt.handle_stdin({"t": "reply", "text": "Typed answer.", "speak": "", "session": "pill-9"})
        self.assertFalse(rt.dialog.talking)
        self.assertIsNone(rt.dialog.card)
        self.assertEqual(rt.dialog.last_reply, ("Typed answer.", False))
        # Voice turn: speak text -> TTS attempted; missing engine shows error
        rt.handle_stdin({"t": "reply", "text": "Spoken answer.", "speak": "Spoken answer.", "session": "pill-9"})
        self.assertFalse(rt.dialog.talking)
        self.assertIn("Voice reply failed", rt.dialog.card[0])
        ready = [e for e in self._events() if e["t"] == "ready"]
        self.assertFalse(ready[-1]["voice"])
        self.assertIn("missing", ready[-1]["voice_reason"])
        rt.close()

    def test_auto_hide_false_stays_visible_when_idle(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        self.assertFalse(rt.visible)
        rt.handle_stdin({"t": "config", "auto_hide": False, "voice_enabled": False})
        self.assertTrue(rt.visible)
        self.t += 60.0
        rt.tick()
        self.assertTrue(rt.visible)
        rt.close()

    def test_reply_text_clamped_to_compact_pill_size(self):
        huge = "\n".join([
            "# Heading with details",
            "- First very long bullet point explaining many unnecessary details about what happened across the entire codebase",
            "- Second very long bullet point with more paragraphs and markdown **bold** and [links](https://example.com/a/b)",
            "```python\nprint('huge code block')\n```",
            "Fourth line that should never appear in the pill",
        ])
        clamped = dialog.clamp_pill_text(huge)
        self.assertLessEqual(len(clamped), dialog.PILL_TEXT_MAX_CHARS)
        self.assertLessEqual(len(clamped.splitlines()), dialog.PILL_TEXT_MAX_LINES)
        self.assertTrue(clamped.endswith("…"))
        self.assertNotIn("```", clamped)
        self.assertNotIn("https://", clamped)

    def test_exact_command_preserved_on_approval_and_session_summary_ignored(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        self.assertFalse(rt.visible)

        # Approval arriving while hidden auto-shows and preserves exact command in detail
        rt.handle_stdin({
            "t": "approval",
            "id": 99,
            "account": "work@example.com",
            "chat_session": "pill-88",
            "title": "Run shell command",
            "detail": "rm -rf ./dist && git clean -fdx",
            "tool": "shell",
            "destructive": True,
            "always": False,
            "session": False,
        })
        self.assertTrue(rt.visible)
        self.assertIsNotNone(rt.dialog.current_approval)
        self.assertEqual(rt.dialog.current_approval.detail, "rm -rf ./dist && git clean -fdx")
        self.assertTrue(rt.dialog.current_approval.destructive)
        rt.dialog.verdict(False)
        self.loop.run_timeouts()
        rt.dismiss_idle()
        self.assertFalse(rt.visible)

        # session_summary MUST NEVER pop the pill or set a card!
        rt.handle_stdin({
            "t": "session_summary",
            "account": "work@example.com",
            "session": "pill-88",
            "input_tokens": 900,
            "output_tokens": 300,
            "total_tokens": 1200,
            "image_tokens": 0,
            "turns": 1,
            "tool_calls": 2,
            "estimated": True,
            "label": "~1.2k tokens · 900 in · 300 out · 2 tools",
        })
        self.assertFalse(rt.visible)
        self.assertIsNone(rt.dialog.card)
        rt.close()


class KwsTwoStageTests(unittest.TestCase):
    def test_tokens_encoding_for_hey_nova_phrases(self):
        with tempfile.TemporaryDirectory() as tmp:
            tokens_file = Path(tmp) / "tokens.txt"
            tokens_file.write_text(
                "<blk> 0\n▁HE 1\nY 2\n▁NO 3\nV 4\nA 5\n▁HI 6\n▁OKAY 7\n",
                encoding="utf-8",
            )
            vocab = voice.load_vocab(tokens_file)
            self.assertEqual(voice.encode_keyword_phrase("HEY NOVA", vocab), ["▁HE", "Y", "▁NO", "V", "A"])
            self.assertEqual(voice.encode_keyword_phrase("HI NOVA", vocab), ["▁HI", "▁NO", "V", "A"])
            self.assertEqual(voice.encode_keyword_phrase("OKAY NOVA", vocab), ["▁OKAY", "▁NO", "V", "A"])

            kw_text = voice.build_keywords_text(voice.WAKE_PHRASES, tokens_file)
            lines = kw_text.strip().splitlines()
            self.assertEqual(lines[0], "▁HE Y ▁NO V A @HEY_NOVA")
            self.assertEqual(lines[1], "▁HI ▁NO V A @HI_NOVA")
            self.assertEqual(lines[2], "▁OKAY ▁NO V A @OKAY_NOVA")
            # Ensure every non-@ token exists in vocab and @ tag has no whitespace
            for line in lines:
                parts = line.split()
                self.assertTrue(parts[-1].startswith("@"))
                for tok in parts[:-1]:
                    self.assertIn(tok, vocab)

    def test_kws_discovery_prefers_int8_and_selects_kws_mode(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Fake ASR setup
            py = root / "work/tools/scribe/.venv/bin/python"
            py.parent.mkdir(parents=True)
            py.write_text("#!/bin/sh\n")
            asr = root / "work/tools/scribe/models/sherpa-onnx-nemotron-speech-streaming-en-0.6b-560ms-int8"
            asr.mkdir(parents=True)
            for f in voice.FILES:
                (asr / f).write_bytes(b"x")

            # Without KWS: falls back cleanly to --mode asr
            cmd_fallback = voice.command(home=root, xdg_data=root / ".local/share", env={})
            self.assertIn("--mode", cmd_fallback)
            self.assertEqual(cmd_fallback[cmd_fallback.index("--mode") + 1], "asr")
            self.assertEqual(voice.kws_path(home=root, xdg_data=root / ".local/share", env={}), "")

            # Install KWS model with both fp32 and int8 -> prefers int8 and selects --mode kws
            kws = root / ".local/share/com.muse-client.app/kws/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"
            kws.mkdir(parents=True)
            (kws / "tokens.txt").write_text("<blk> 0\n")
            for role in ("encoder", "decoder", "joiner"):
                (kws / f"{role}-epoch-12.onnx").write_bytes(b"fp32")
                (kws / f"{role}-epoch-12.int8.onnx").write_bytes(b"int8")

            picked = voice.kws_files(kws)
            self.assertIsNotNone(picked)
            _, enc, dec, joi = picked
            self.assertIn(".int8.", enc.name)
            self.assertIn(".int8.", dec.name)
            self.assertIn(".int8.", joi.name)

            cmd_kws = voice.command(home=root, xdg_data=root / ".local/share", env={})
            self.assertEqual(cmd_kws[cmd_kws.index("--mode") + 1], "kws")
            self.assertEqual(cmd_kws[cmd_kws.index("--kws-dir") + 1], str(kws))

    def test_on_demand_asr_lifecycle_and_synchronous_unload(self):
        written = bytearray()
        done_write = threading.Event()

        class FakeStdin:
            def write(self, b):
                written.extend(b)
                if len(written) >= 8:
                    done_write.set()

            def flush(self):
                pass

            def close(self):
                pass

        class FakeProc:
            def __init__(self):
                self.stdin = FakeStdin()
                self.stdout = io.BytesIO(b"")
                self.terminated = False
                self.waited = False

            def poll(self):
                return 0 if self.waited else None

            def terminate(self):
                self.terminated = True

            def wait(self, timeout=None):
                self.waited = True
                return 0

            def kill(self):
                self.terminated = True

        fake_proc = FakeProc()
        with patch.object(voice.subprocess, "Popen", return_value=fake_proc) as popen_mock:
            asr = voice.OnDemandAsr("/tmp/nemotron")
            self.assertFalse(asr.active)
            asr.start(pre_roll=(b"1234",))
            self.assertTrue(asr.active)
            asr.push(b"5678")
            self.assertTrue(done_write.wait(timeout=2.0))
            self.assertEqual(bytes(written), b"12345678")
            # Ensure no start_new_session so pill process-group kill reaches ASR child too
            self.assertFalse(popen_mock.call_args.kwargs.get("start_new_session", False))
            asr.stop()
            self.assertFalse(asr.active)
            self.assertTrue(fake_proc.terminated and fake_proc.waited)

    def test_runtime_kws_wake_spawns_tts_and_sleep_sends_S_and_kills_tts(self):
        mic_ready = threading.Event()
        mic_ctrl = []
        tts_procs = []

        class TrackingStdin:
            def write(self, s):
                mic_ctrl.append(s)

            def flush(self):
                pass

        class BlockingStdout:
            def __init__(self, stop_evt):
                self._stop = stop_evt

            def __iter__(self):
                self._stop.wait(timeout=5.0)
                return iter(())

            def close(self):
                self._stop.set()

        class FakeProc:
            def __init__(self, is_mic=False):
                self._stop = threading.Event()
                self.stdin = TrackingStdin() if is_mic else io.StringIO()
                self.stdout = BlockingStdout(self._stop)
                self.terminated = False
                self.waited = False

            def poll(self):
                return 0 if self.waited else None

            def terminate(self):
                self.terminated = True
                self._stop.set()

            def wait(self, timeout=None):
                self.waited = True
                self._stop.set()
                return 0

            def kill(self):
                self.terminated = True
                self._stop.set()

            def send_signal(self, sig):
                pass

        class KwsVoice:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def model_path():
                return "/tmp/nemotron"

            @staticmethod
            def kws_path():
                return "/tmp/kws"

            @staticmethod
            def command():
                return ["fake-kws"]

        class ReadySpeech:
            @staticmethod
            def status():
                return ""

            @staticmethod
            def voice_path():
                return "/tmp/kokoro"

            @staticmethod
            def command():
                return ["fake-kokoro"]

        class FakeEcho:
            def start(self):
                return True

            def stop(self):
                pass

        def fake_popen(cmd, **kwargs):
            if cmd[0] == "fake-kws":
                p = FakeProc(is_mic=True)
                mic_ready.set()
                return p
            p = FakeProc(is_mic=False)
            tts_procs.append(p)
            return p

        now = [100.0]
        buf = io.StringIO()
        loop = FakeLoop()
        with patch.object(pill.subprocess, "Popen", side_effect=fake_popen):
            rt = pill.Runtime(
                loop=loop,
                writer=protocol.Writer(buf),
                clock=lambda: now[0],
                voice_backend=KwsVoice,
                speech_backend=ReadySpeech,
                echo_cls=FakeEcho,
            )
            rt.start(watch_stdin=False)
            self.assertTrue(mic_ready.wait(timeout=2.0))
            rt._from_mic(rt.mic, ["ready", "kws"])

            # Idle: KWS active, pill hidden, Kokoro NOT running!
            self.assertTrue(rt.kws_active)
            self.assertFalse(rt.visible)
            self.assertIsNone(rt.tts)
            ready_events = [json.loads(line) for line in buf.getvalue().splitlines() if '"ready"' in line]
            self.assertTrue(ready_events[-1]["kws"])
            self.assertEqual(ready_events[-1]["kws_path"], "/tmp/kws")

            # KWS spots "Hey Nova" -> pill shows immediately, sends "W" to wake ASR, spawns Kokoro!
            rt._from_mic(rt.mic, ["wake", "hey nova"])
            self.assertTrue(rt.visible)
            self.assertTrue(rt.dialog.attentive())
            self.assertIn("W", mic_ctrl)
            self.assertIsNotNone(rt.tts)
            self.assertEqual(len(tts_procs), 1)

            # Quiet timeout -> sleep sends "S" (unloads ASR) AND synchronously kills Kokoro TTS AND hides pill!
            now[0] += 35.0
            rt.tick()
            self.assertFalse(rt.visible)
            self.assertIn("S", mic_ctrl)
            self.assertIsNone(rt.tts)
            self.assertTrue(tts_procs[0].terminated and tts_procs[0].waited)
            rt.close()


class PillUxBugfixTests(unittest.TestCase):
    def _make_runtime(self):
        class MissingVoice:
            @staticmethod
            def status():
                return "missing"

            @staticmethod
            def model_path():
                return ""

            @staticmethod
            def kws_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class MissingSpeech:
            @staticmethod
            def status():
                return "missing"

            @staticmethod
            def voice_path():
                return ""

            @staticmethod
            def command():
                raise RuntimeError("missing")

        class NoEcho:
            def start(self):
                return False

            def stop(self):
                pass

        self.t = 100.0
        self.buf = io.StringIO()
        self.loop = FakeLoop()
        rt = pill.Runtime(
            loop=self.loop,
            writer=protocol.Writer(self.buf),
            clock=lambda: self.t,
            voice_backend=MissingVoice,
            speech_backend=MissingSpeech,
            echo_cls=NoEcho,
        )
        return rt

    def _events(self):
        return [json.loads(line) for line in self.buf.getvalue().splitlines()]

    def test_voice_endpoint_defaults_to_1500ms_and_never_jumps_into_working_mid_sentence(self):
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("MUSE_PILL_ENDPOINT_MS", None)
            os.environ.pop("NOVA_ENDPOINT_MS", None)
            self.assertGreaterEqual(voice.endpoint(), 1.5)

        t = [100.0]
        io_mock = Mock()
        d = dialog.Dialog(io_mock, clock=lambda: t[0], awake=30)

        # Incomplete phrase ("and", "but", "so", "uh", "um", "to", "for", "that", "if", "with")
        for word in ("and", "but", "so", "uh", "um", "to", "for", "that", "if", "with"):
            self.assertGreater(dialog.unfinished(f"open the file {word}"), 0, word)

        # User speaks with a mid-sentence pause -> MUST stay listening, NOT working!
        d.heard("Hey Nova check the logs and")
        self.assertFalse(d.busy)
        self.assertEqual(d.mode(), "listening")
        t[0] += 1.5
        d.tick()
        self.assertFalse(d.busy)  # Still waiting (~2.6s incomplete delay)
        # User continues speaking with a partial -> resets timer, never jumps into working!
        d.heard("show me errors", partial=True)
        self.assertEqual(d.mode(), "listening")
        d.heard("show me the last five errors")
        # Even after final, brief 0.35s commit_delay holds in case user adds more
        self.assertFalse(d.busy)
        self.assertEqual(d.mode(), "listening")
        # If another partial arrives during debounce window, commit is cancelled & merged
        t[0] += 0.2
        d.heard("from today", partial=True)
        d.tick()
        self.assertFalse(d.busy)
        d.heard("from today")
        # After quiet debounce passes, commits ONE combined turn
        t[0] += 0.4
        d.tick()
        self.assertTrue(d.busy)
        self.assertEqual(d.mode(), "working")
        says = [c.args[0] for c in io_mock.emit.call_args_list if c.args[0]["t"] == "say"]
        self.assertEqual(len(says), 1)
        self.assertEqual(says[0]["text"], "check the logs and show me the last five errors from today")

    def test_pill_never_disappears_while_working_speaking_approval_panel_or_typing(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)
        self.assertFalse(rt.visible)

        # Working keeps pill visible indefinitely even past awake_secs
        rt.handle_stdin({"t": "status", "state": "working", "label": "Running: cargo test", "session": "pill-1"})
        self.assertTrue(rt.visible)
        self.assertEqual(rt.dialog.mode(), "working")
        self.t += 90.0
        rt.tick()
        self.assertTrue(rt.visible)
        self.assertEqual(rt.dialog.mode(), "working")

        # Ambient mic partial while working MUST NOT hide working mode
        rt.dialog.partial = "hmm"
        self.assertEqual(rt.dialog.mode(), "working")
        rt.dialog.partial = ""

        # Voice reply with missing TTS fails visibly, never silently
        rt.handle_stdin({"t": "reply", "text": "Tests passed.", "speak": "Tests passed.", "session": "pill-1"})
        self.assertTrue(rt.visible)
        self.assertFalse(rt.dialog.talking)
        self.assertIn("Voice reply failed", rt.dialog.card[0])
        self.assertTrue(rt.dialog.card[1])

        # While TTS is actually playing, pill stays visible past awake_secs
        rt.dialog.card = None
        rt.dialog.talking = True
        rt.playing = True
        self.t += 50.0
        rt.tick()
        self.assertTrue(rt.visible)
        rt.playing = False
        rt._finished(rt.turn)  # speech ends -> idle clock restarts here
        self.assertTrue(rt.visible)

        # Pill activity (click/keystroke) refreshes the idle timer
        self.t += 20.0
        rt.on_user_activity()
        self.t += 20.0
        rt.tick()
        self.assertTrue(rt.visible)

        # Open panel with no pill interaction idle-hides (main-chat typing
        # sends no pill activity, so it cannot keep the pill alive)
        rt.panel_open = True
        rt.on_user_activity()
        self.t += 20.0
        rt.tick()
        self.assertTrue(rt.visible)
        self.t += 20.0
        rt.tick()
        self.assertFalse(rt.visible)
        self.assertFalse(rt.panel_open)
        rt.close()

    def test_mic_snooze_and_close_pill_icons_and_inbound_unmute(self):
        rt = self._make_runtime()
        rt.start(watch_stdin=False)

        # Snooze mic for 15 min -> emits mute with snooze_secs=900 and hides pill
        rt.handle_stdin({"t": "show", "panel": True})
        self.assertTrue(rt.visible)
        rt.snooze_mic(900)
        self.assertTrue(rt.user_muted)
        self.assertFalse(rt.visible)
        mute_events = [e for e in self._events() if e["t"] == "mute"]
        self.assertEqual(mute_events[-1], {"t": "mute", "muted": True, "snooze_secs": 900})

        # Snooze auto-unmutes after 900s
        self.t += 901.0
        rt.tick()
        self.assertFalse(rt.user_muted)
        mute_events = [e for e in self._events() if e["t"] == "mute"]
        self.assertEqual(mute_events[-1], {"t": "mute", "muted": False, "snooze_secs": None})

        # Inbound mute/unmute from Rust Settings/Tray works symmetrically
        rt.handle_stdin({"t": "mute", "muted": True, "snooze_secs": 600})
        self.assertTrue(rt.user_muted)
        self.assertFalse(rt.visible)
        rt.handle_stdin({"t": "mute", "muted": False, "snooze_secs": None})
        self.assertFalse(rt.user_muted)

        # Close (`×`) icon hides pill cleanly without muting mic or emitting session_end
        rt.handle_stdin({"t": "show", "panel": True})
        self.assertTrue(rt.visible)
        rt.close_pill()
        self.assertFalse(rt.visible)
        self.assertFalse(rt.user_muted)
        self.assertEqual([e for e in self._events() if e["t"] == "session_end"], [])
        rt.close()


if __name__ == "__main__":
    unittest.main()
