"""The conversation state machine: wake word, barge-in interruption, strict voice approvals.

Pure standard library (no audio, no GTK, no desktop calls) so all of it is unit-testable.
`io` provides:
  emit(event_dict)            — send a JSON-protocol event to muse-client's Rust backend
  speak(text)                 — speak a reply via Kokoro TTS (or no-op if unavailable)
  hush()                      — immediately cut active TTS playback
  open_app(account, session)  — bring muse-client main window to the front on that session
Optional lifecycle hooks on `io`:
  on_wake()                   — called when a voice session wakes / sends a request (e.g. lazy TTS)
  on_sleep()                  — called when the session sleeps (e.g. unload Kokoro TTS to free RAM)
"""
import re
import time
from collections import deque

from protocol import approval_event, say_event, session_end_event, stop_event

NAME = r"(?:nova|novah|nover|nova's|no va|ha?nova)"
CALL = r"(?:hey|hay|he|hi|hello|okay|ok)[,!. ]+"
WAKE = re.compile(rf"^(?:{CALL})?{NAME}\b[,!.?: \-]*", re.I)
# Mid-sentence requires the full call so casually mentioning Nova does not wake it.
LATER = re.compile(rf"\b{CALL}{NAME}\b[,!.?: \-]*", re.I)

# Trailing fragments that mean the speaker is mid-thought.
HANGING = re.compile(
    r"(?:^|\b)(?:a|an|the|my|your|some|and|or|but|because|if|when|while|just|uh|um|uhm|er|can|could|would|will|"
    r"should|can you|could you|would you|will you|i want|i need|i would like|i'd like|you to|me to|want to|need to|going to|let's|let me|"
    r"open|launch|start|close|play|search|find|look for|show|show me|tell|tell me|give me|make|create|write|send|move|put|set|called|named|"
    r"for the|(?:can|could|should|if|and|when|that) (?:i|we))$",
    re.I,
)
LOOSE = re.compile(
    r"\b(?!(?:it|that|this|them|turn|switch|log|sign|going|come|go|plug|carry|hold|is|what)\b)\w+ "
    r"(?:to|from|with|of|for|in|on|at|into|about)$",
    re.I,
)
ASKING = re.compile(r"^(?:what|who|where|which|how|is|are)\b", re.I)

STOP = {
    "stop", "cancel", "never mind", "nevermind", "stop it", "stop that",
    "cancel that", "stop working", "abort", "stop everything", "forget it",
}
QUIET = {
    "stop talking", "be quiet", "quiet", "shush", "shut up",
    "hush", "enough", "okay enough", "okay stop talking",
}
SLEEP = {
    "go to sleep", "stop listening", "sleep", "close now", "you can close",
    "you can close now", "close nova", "bye", "goodbye", "bye nova",
    "bye bye", "goodbye nova", "go away", "that will be all", "that's all for now",
}
HIDE = {
    "hide", "hide that", "hide it", "hide the panel", "close the panel",
    "close panel", "dismiss", "dismiss that",
}
AGAIN = {"repeat that", "repeat", "say that again", "what did you say", "pardon"}
OPEN_APP = {"open muse", "show muse", "open in muse", "open the app", "show the app"}
THANKS = {
    "thanks", "thank you", "thanks nova", "thank you nova", "great thanks",
    "perfect thank you", "that's all", "that's it", "that is all",
    "nothing", "no thanks", "nothing else",
}
FILLER = {
    "ok", "okay", "yeah", "yes", "yep", "mm", "mhm", "mm-hmm", "uh", "um",
    "hmm", "right", "cool", "nice", "alright", "i see", "got it", "no", "oh", "ah", "so", "well",
}

# Strict approval patterns from Nova: loose sentences like "okay", "right", "yes but later",
# or "I said yes to him yesterday" MUST NOT match YES.
YES = re.compile(
    r"(?:yes|yeah|yep|yup|sure|okay|ok)?[, ]*(?:please )?(?:go ahead|do it|do that|run it|confirm(?: action)?|"
    r"approve(?: it)?|allow(?: it| that)?|send it|go for it|please do)(?: please)?|"
    r"(?:(?:yes|yeah|yep|yup|sure)[, ]*)+(?: please| sure| okay| nova)?",
    re.I,
)
NO = re.compile(
    r"(?:no|nope|nah)(?:[, ]+no)*(?: thanks| thank you| please)?|(?:no[, ]+)?(?:please )?(?:don't|do not)(?: \w+){0,3}|"
    r"not (?:now|yet|okay)|i'm not sure|deny|reject|wait no",
    re.I,
)
CORRECTION = re.compile(r"^(?:no|nope|nah|wait|actually|instead|don't|do not)\b", re.I)
DESTRUCTIVE_HINT = re.compile(
    r"\b(?:rm\s+-|rmdir|unlink|shred|mkfs|dd\s+if=|sudo|kill\s+-9|pkill|drop\s+table|truncate|delete|destroy|format|reboot|shutdown|poweroff)\b",
    re.I,
)

PILL_TEXT_MAX_CHARS = 165
PILL_TEXT_MAX_LINES = 3


def clean(s):
    return " ".join((s or "").split()).strip(' .!?,:;“”"')


def called(line):
    """What was said after the wake word, or None if not called."""
    m = WAKE.match(line)
    if not m:
        m = next(iter(LATER.finditer(line)), None)
    return clean(line[m.end():]) if m else None


def unfinished(text):
    """2: clearly mid-sentence. 1: probably unfinished. 0: complete utterance."""
    text = clean(text).replace("’", "'")
    if not text:
        return 0
    if HANGING.search(text) and text.lower() not in ("play", "start", "close"):
        return 2
    return int(bool(LOOSE.search(text)) and not ASKING.match(text))


def site(url):
    host = re.sub(r"^https?://(?:www\.)?", "", url, flags=re.I).split("/")[0]
    parts = [p for p in host.split(".") if p]
    while len(parts) > 1 and len(parts[-1]) < 5:
        parts.pop()
    return parts[-1].capitalize() if parts else "the page"


def spoken(s):
    """Text as a voice should speak it: no code blocks, URLs, or Markdown symbols."""
    if not s:
        return ""
    s = re.sub(r"```[\s\S]*?```", " ", s)
    s = re.sub(r"`([^`]+)`", r"\1", s)
    s = re.sub(r"\[([^\]]+)\]\(https?://[^)]+\)", r"\1", s)
    s = re.sub(r"https?://[^\s\"'<>]+", lambda m: site(m[0]), s, flags=re.I)
    s = s.replace("·", ",").replace("→", "to").replace("&", "and")
    s = re.sub(r"(\d+(?:\.\d+)?) ?GiB", lambda m: f"{float(m[1]):.1f}".removesuffix(".0") + " gigs", s)
    s = re.sub(r"(\d+)%", r"\1 percent", s)
    return re.sub(r"\s+,", ",", " ".join(re.sub(r"[*_`#|<>~]", " ", s).split()))


def clamp_pill_text(text, max_chars=PILL_TEXT_MAX_CHARS, max_lines=PILL_TEXT_MAX_LINES):
    """Clamp pill display text to at most 2-3 compact lines so the pill never becomes a text wall."""
    if not text:
        return ""
    s = str(text).strip()
    s = re.sub(r"```[\s\S]*?```", " [code] ", s)
    s = re.sub(r"`([^`]+)`", r"\1", s)
    s = re.sub(r"\[([^\]]+)\]\(https?://[^)]+\)", r"\1", s)
    raw_lines = []
    for raw_line in s.splitlines():
        line = re.sub(r"^\s*(?:[#>*+-]|\d+\.)\s+", "", raw_line)
        line = re.sub(r"[*_~]", "", line)
        line = " ".join(line.split())
        if line:
            raw_lines.append(line)
    if not raw_lines:
        return ""
    truncated = len(raw_lines) > max_lines
    joined = "\n".join(raw_lines[:max_lines])
    if len(joined) > max_chars:
        cut = joined[: max(1, max_chars - 1)]
        if " " in cut and len(cut) > 24:
            space_cut = cut.rsplit(" ", 1)[0]
            if len(space_cut) >= max_chars // 2:
                cut = space_cut
        joined = cut.rstrip(" ,;:-") + "…"
    elif truncated:
        joined = joined.rstrip(" ,;:-") + "…"
    return joined


def echo(heard, said):
    """True if `heard` is likely our own TTS voice coming back through speakers."""
    h, s = clean(heard).casefold(), clean(said).casefold()
    if not h or not s:
        return False
    if h.replace(" ", "") in s.replace(" ", ""):
        return True
    words = h.split()
    return len(words) > 1 and sum(w in s.split() for w in words) / len(words) >= 0.75


def looks_destructive(title, detail, tool=None):
    """Conservative fallback when the backend omits an explicit `destructive` flag."""
    blob = f"{title or ''} {detail or ''}"
    return bool(DESTRUCTIVE_HINT.search(blob))


class Approval:
    """One pending approval request queued from muse-client."""

    def __init__(self, data):
        self.id = int(data["id"])
        self.account = data.get("account") or None
        self.chat_session = data.get("chat_session") or None
        self.title = str(data.get("title") or "Approve action")
        self.detail = str(data.get("detail") or "")
        self.tool = data.get("tool") or None
        if "destructive" in data and data["destructive"] is not None:
            self.destructive = bool(data["destructive"])
        else:
            self.destructive = looks_destructive(self.title, self.detail, self.tool)
        self.always = bool(data.get("always", False))
        self.session = bool(data.get("session", False))
        self.expires_at = data.get("expires_at")


class Dialog:
    """State machine for the Muse top-of-screen pill."""

    def __init__(self, io, clock=time.monotonic, awake=30):
        self.io = io
        self.now = clock
        self.awake = awake
        self.state = "idle"
        self.clean_mic = False
        self.busy = False
        self.talking = False
        self.speaking = ""
        self.partial = ""
        self.step = ""
        self.open = 0.0
        self.glow = 0.0
        self.held = ""
        self.held_at = 0.0
        self.nudged = False
        self.quiet_from = 0.0
        # Reply text is NEVER auto-shown; stored in `last_reply` and shown in `card` ONLY on user click.
        self.last_reply = None  # (text, error_bool)
        self.card = None        # (text, error_bool) — set ONLY when user explicitly clicks pill
        self.lines = deque(maxlen=40)   # (who, text): "you", "muse", "error"
        self.reply = ""
        self.problem = False
        self.approvals = []     # list[Approval], FIFO
        self.accounts = []      # list[dict]: {id, label, busy}
        self.active_account = None
        self.current_session = None
        self.last_session = None
        self.session_active = False

    @property
    def current_approval(self):
        return self.approvals[0] if self.approvals else None

    def mode(self):
        if self.state != "idle":
            return self.state
        if self.approvals:
            return "review"
        if self.talking:
            return "speaking"
        if self.partial or self.held:
            return "listening"
        if self.busy:
            return "working"
        if self.attentive():
            return "listening"
        if self.now() < self.glow:
            return "error" if self.problem else "success"
        return "idle"

    def attentive(self):
        return self.now() < self.open

    def stay(self):
        was_awake = self.attentive()
        self.open = self.now() + (self.awake or 9)
        if not was_awake:
            hook = getattr(self.io, "on_wake", None)
            if callable(hook):
                hook()

    def wake(self):
        """Instant wake triggered by tiny KWS spotter ('Hey Nova')."""
        if self.state != "idle":
            return
        self.hush()
        self.stay()

    def end_session(self):
        """Notify Rust that the current pill session has ended so the next wake starts a fresh chat."""
        if self.session_active or self.current_session:
            session_id = self.current_session
            if session_id:
                self.last_session = session_id
            self.session_active = False
            self.current_session = None
            self.io.emit(session_end_event(account=self.active_account, session=session_id))

    def sleep(self):
        self.open = 0.0
        self.held = ""
        self.partial = ""
        self.glow = 0.0
        self.card = None
        self.last_reply = None
        self.end_session()
        hook = getattr(self.io, "on_sleep", None)
        if callable(hook):
            hook()

    def reveal_reply(self):
        """Toggle displaying `last_reply` on click. Returns True if reply card is now open."""
        if self.card is not None:
            self.card = None
            return False
        if self.last_reply is not None:
            self.card = self.last_reply
            return True
        return False

    def is_engaged(self):
        """True whenever the pill has live UI/voice activity and should be visible under auto_hide."""
        return bool(
            self.approvals
            or self.busy
            or self.talking
            or self.partial
            or self.held
            or self.attentive()
            or self.card is not None
        )

    def tick(self):
        if self.open and (self.busy or self.talking or self.approvals or self.card is not None):
            self.stay()
        elif self.open and not self.attentive():
            self.sleep()
        if self.held and not self.talking and self.now() - self.held_at > 4.0:
            if unfinished(self.held) < 2:
                text, self.held = self.held, ""
                self.take(text, text.casefold(), True, False, via="voice")
            elif not self.nudged:
                self.nudged = True
                self.say("Go on, I'm listening.", remember=False)

    # Talking

    def say(self, text, remember=True):
        clean_text = spoken(text)
        if not clean_text:
            return
        if remember:
            self.reply = clean_text
        self.speaking = clean_text
        self.talking = True
        self.io.speak(clean_text)

    def said(self, ok=True):
        """TTS playback finished naturally."""
        self.quiet_from = self.now()
        self.talking = False
        self.speaking = ""
        self.held_at = self.now()
        if self.awake:
            self.stay()

    def hush(self):
        if self.talking:
            self.io.hush()
        self.talking = False
        self.speaking = ""

    # Hearing & typing

    def heard(self, raw, partial=False):
        if self.state != "idle":
            return
        line = clean(raw)
        rest = called(line)
        wake = rest is not None
        text = rest if wake else line
        key = text.casefold()
        order = key in STOP | QUIET | SLEEP

        if self.talking and line:
            if not wake and not order and (echo(line, self.speaking) or not self.clean_mic):
                return
            if not partial or wake or order or len(line.split()) > 1:
                self.hush()
                self.stay()
        elif line and not wake and self.now() - self.quiet_from < 1.5 and len(line.split()) > 2 and echo(line, self.reply):
            return

        if partial:
            active = wake or self.attentive() or self.busy or bool(self.approvals)
            self.partial = text if active and line else ""
            if wake or self.partial:
                self.held_at = self.now()
                self.stay()
            return

        self.partial = ""
        if not line:
            return
        active = wake or self.attentive()
        if active:
            self.stay()
        if self.held and active:
            if not order and not self.approvals:
                text = clean(self.held + " " + text)
            self.held = ""
            key = text.casefold()
        if active and not order and not self.approvals and unfinished(text):
            self.held = text
            self.held_at = self.now()
            self.nudged = False
            return
        self.take(text, key, active, wake, via="voice")

    def typed(self, text):
        """Typed input needs no wake word and sends `via: "text"`."""
        cleaned = clean(WAKE.sub("", clean(text)))
        if not cleaned or self.state != "idle":
            return
        self.hush()
        self.take(cleaned, cleaned.casefold(), True, True, via="text")

    def take(self, text, key, active, was_called, via="voice"):
        engaged = active or self.busy or bool(self.approvals)
        if not engaged and not (self.card and key in HIDE):
            return
        if key in QUIET:
            return
        if key in STOP:
            self.stop()
            return
        if key in SLEEP:
            self.stop()
            self.sleep()
            return
        if key in HIDE:
            self.card = None
            return
        if key in OPEN_APP:
            self._open_current_app()
            return
        if self.approvals:
            self.decide(text, key, via=via)
            return
        if self.busy:
            self.steer(text, key, was_called, via=via)
            return
        if not key:
            self.stay()
            return
        if key in THANKS:
            if key.startswith("thank"):
                self.say("Any time.", remember=False)
            return
        if key in FILLER and not was_called:
            return
        if key in AGAIN:
            self.say(self.reply or "I have not said anything yet.", remember=False)
            return
        self.request(text, via=via)

    def _open_current_app(self):
        session = self.current_session or self.last_session
        try:
            self.io.open_app(self.active_account, session)
        except TypeError:
            self.io.open_app(self.active_account)

    def request(self, text, via="voice"):
        self.card = None
        self.last_reply = None
        self.busy = True
        self.session_active = True
        self.problem = False
        self.step = "Thinking"
        self.lines.append(("you", clamp_pill_text(text, max_chars=180, max_lines=3)))
        self.io.emit(say_event(text, account=self.active_account, via=via))

    def steer(self, text, key, was_called, via="voice"):
        if not key:
            return
        if via == "voice" and key in FILLER | THANKS:
            return
        if via == "text" or was_called or (self.awake and len(key.split()) > 1):
            self.session_active = True
            self.lines.append(("you", clamp_pill_text(text, max_chars=180, max_lines=3)))
            self.io.emit(say_event(text, account=self.active_account, via=via))

    def decide(self, text, key, via="voice"):
        """Strict voice/text decision while an approval card is active."""
        if YES.fullmatch(key):
            self.verdict(True, always=False)
        elif NO.fullmatch(key):
            self.verdict(False, always=False)
        elif len(key.split()) > 1 and CORRECTION.match(key):
            # Explicit spoken correction ("no, make it five o'clock"): deny pending action and steer.
            self.verdict(False, always=False, quiet=True)
            self.lines.append(("you", clamp_pill_text(text, max_chars=180, max_lines=3)))
            self.io.emit(say_event(text, account=self.active_account, via=via))
        # Any other loose sentence (e.g. "okay", "yes but later", "I said yes to him yesterday")
        # MUST NOT approve.

    def verdict(self, allow, always=False, quiet=False):
        """Resolve the current approval by voice or button click."""
        if not self.approvals:
            return
        item = self.approvals.pop(0)
        self.hush()
        allow_always = bool(always) and bool(allow) and not item.destructive
        if not quiet:
            self.lines.append(("you", "Allowed" if allow else "Denied"))
        self.io.emit(approval_event(item.id, allow, always=allow_always))
        if self.approvals:
            self._announce_approval(self.approvals[0])

    def stop(self):
        self.hush()
        # Unblock any pending approval as denied before signalling stop so local tool calls exit cleanly.
        while self.approvals:
            item = self.approvals.pop(0)
            self.io.emit(approval_event(item.id, False, always=False))
        if self.busy:
            self.io.emit(stop_event(account=self.active_account))
        self.partial = ""
        self.held = ""
        self.card = None

    def select_account(self, account_id):
        if account_id and account_id != self.active_account:
            self.active_account = account_id

    # Inbound events from muse-client Rust backend

    def _track_session(self, session_val):
        if isinstance(session_val, str) and session_val.strip():
            sid = session_val.strip()
            self.current_session = sid
            self.last_session = sid
            self.session_active = True

    def _announce_approval(self, item):
        aloud = f"Warning, destructive action. {item.title}. Should I allow it?" if item.destructive else f"{item.title}. Should I allow it?"
        self.say(aloud, remember=False)

    def handle_backend(self, msg):
        """Apply one parsed JSON event from Rust stdin."""
        kind = msg.get("t")
        if kind == "accounts":
            items = msg.get("items") or []
            self.accounts = [
                {
                    "id": str(it.get("id", "")),
                    "label": str(it.get("label") or it.get("id") or ""),
                    "busy": bool(it.get("busy", False)),
                }
                for it in items
                if isinstance(it, dict) and it.get("id")
            ]
            active = msg.get("active")
            if active:
                self.active_account = str(active)
            elif self.accounts and not any(a["id"] == self.active_account for a in self.accounts):
                self.active_account = self.accounts[0]["id"]
            elif not self.accounts:
                self.active_account = None
        elif kind == "status":
            if msg.get("session"):
                self._track_session(msg.get("session"))
            state = msg.get("state") or "idle"
            label = str(msg.get("label") or "")
            if state == "working":
                self.busy = True
                self.session_active = True
                self.problem = False
                self.step = label or "Thinking"
            elif state == "error":
                self.busy = False
                self.step = ""
                self.problem = True
                self.glow = self.now() + 2.0
                if label:
                    compact_err = clamp_pill_text(label)
                    self.lines.append(("error", compact_err))
                    # Store error for click-to-reveal without auto-popping a card.
                    self.last_reply = (compact_err, True)
            else:
                self.busy = False
                self.step = ""
        elif kind == "reply":
            if msg.get("session"):
                self._track_session(msg.get("session"))
            self.busy = False
            self.step = ""
            stopped = bool(msg.get("stopped", False))
            is_error = bool(msg.get("error", False))
            text = str(msg.get("text") or "").strip()
            self.problem = is_error
            if stopped:
                self.glow = 0.0
                return
            self.glow = self.now() + 1.8
            if text:
                compact = clamp_pill_text(text)
                self.lines.append(("error" if is_error else "muse", compact))
                # Store for click-to-reveal ONLY; never auto-expand reply card or show tokens.
                self.last_reply = (compact, is_error)
            if "speak" in msg and msg["speak"] is not None:
                to_speak = str(msg["speak"]).strip()
            else:
                to_speak = spoken(text)
            if to_speak:
                if len(to_speak) > 320:
                    first = re.split(r"(?<=[.!?])\s+", to_speak)[0]
                    self.say(first)
                else:
                    self.say(to_speak)
        elif kind == "session_summary":
            # Accepted silently for protocol backward compatibility; never rendered on the pill.
            session = msg.get("session")
            if isinstance(session, str) and session.strip():
                self.last_session = session.strip()
        elif kind == "approval":
            if "id" not in msg:
                return
            item = Approval(msg)
            if item.chat_session:
                self._track_session(item.chat_session)
            # Deduplicate by exact id.
            for idx, existing in enumerate(self.approvals):
                if existing.id == item.id:
                    self.approvals[idx] = item
                    return
            was_empty = not self.approvals
            self.approvals.append(item)
            self.lines.append(("muse", f"Approve: {item.title}"))
            if was_empty:
                hook = getattr(self.io, "on_wake", None)
                if callable(hook):
                    hook()
                self._announce_approval(item)
        elif kind == "approval_cleared":
            target = msg.get("id")
            if target is None:
                self.approvals.clear()
            else:
                try:
                    tid = int(target)
                except (TypeError, ValueError):
                    return
                was_front = bool(self.approvals and self.approvals[0].id == tid)
                self.approvals = [a for a in self.approvals if a.id != tid]
                if was_front:
                    self.hush()
                    if self.approvals:
                        self._announce_approval(self.approvals[0])

    def _account_label(self, account_id):
        if account_id:
            for acc in self.accounts:
                if acc["id"] == account_id:
                    return acc["label"] or "Muse"
        return "Muse"
