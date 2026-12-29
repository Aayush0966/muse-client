// Working-status state machine for the chat page.
//
// Boss report: Muse looked stopped — no status said it was working, and he
// had to ask "done?" before the finished reply appeared. Two halves:
// the indicator must stay up for the whole run, and a silent stream must
// resync on its own instead of hanging until the user pokes it. The status
// itself is one short line in the header (statusLine), never a timer.

/** No state event for this long while working: resync (re-subscribe). */
export const STALL_MS = 30_000;
/** Never resync more often than this. */
export const RESYNC_EVERY_MS = 30_000;

export type WorkState = {
  /** When the current run started (ms), null when idle. */
  since: number | null;
  /** Last state event from the backend (ms). */
  lastEvent: number;
  /** Last watchdog resync attempt (ms). */
  lastResync: number;
  /** A resync is in flight / stream is quiet: say so, keep showing work. */
  reconnecting: boolean;
};

export const idleWork = (now: number): WorkState => ({
  since: null,
  lastEvent: now,
  lastResync: 0,
  reconnecting: false,
});

/** A fresh state event arrived. Working starts on the rising edge only, so
    elapsed time covers the whole run; it clears only when the backend
    reports not-working (real completion), never on silence. */
export function onEvent(state: WorkState, working: boolean, now: number): WorkState {
  return {
    since: working ? (state.since ?? now) : null,
    lastEvent: now,
    lastResync: state.lastResync,
    reconnecting: false,
  };
}

/** One-second tick: decide whether the stream looks stalled. Returns the
    next state and whether the caller should resync now. */
export function onTick(state: WorkState, now: number): { state: WorkState; resync: boolean } {
  if (state.since === null) return { state, resync: false };
  const quiet = now - state.lastEvent >= STALL_MS;
  if (!quiet) return { state: { ...state, reconnecting: false }, resync: false };
  const due = now - state.lastResync >= RESYNC_EVERY_MS;
  return {
    state: { ...state, reconnecting: true, lastResync: due ? now : state.lastResync },
    resync: due,
  };
}

/** Words that say "reachable" or "busy" without saying what: not worth a line. */
const EMPTY = /^(working|busy|active|online|available|thinking|ready|idle|pending[ _-]init)$/i;

export type StatusLine = { tone: "work" | "wait" | "quiet"; text: string; detail?: string } | null;

/** The one status line in the chat header. No timer and no stacked labels:
    what Muse is doing in a few words, or nothing at all when it is ready. */
export function statusLine(input: {
  connection: string;
  busy: boolean;
  asking: boolean;
  status: string | null;
  tool: string | null;
  reconnecting: boolean;
  syncingMemory?: boolean;
}): StatusLine {
  const { connection, busy, asking, status, tool, reconnecting, syncingMemory } = input;
  if (connection === "signed_out" || connection === "expired") return null;
  if (connection === "offline") return { tone: "quiet", text: busy ? "Reconnecting…" : "Offline", detail: "Trying again on its own" };
  if (connection === "connecting") return { tone: "quiet", text: "Connecting…" };
  if (asking) return { tone: "wait", text: "Needs your OK" };
  if (syncingMemory) return { tone: "work", text: "Updating Muse memory…", detail: "One-time app setup before sending" };
  if (!busy) return null;
  if (reconnecting) return { tone: "work", text: "Catching up…", detail: "No news from Muse for a while; checking in" };
  if (tool) return { tone: "work", text: tool, detail: `Using ${tool}` };
  const said = status?.trim().replace(/[.…]+$/, "") ?? "";
  if (said && !EMPTY.test(said)) return { tone: "work", text: said, detail: said };
  if (/^thinking$/i.test(said)) return { tone: "work", text: "Thinking…" };
  return { tone: "work", text: "Working…" };
}
