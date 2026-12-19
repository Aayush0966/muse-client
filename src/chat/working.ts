// Working-status state machine for the chat page.
//
// Boss report: Muse looked stopped — no status said it was working, and he
// had to ask "done?" before the finished reply appeared. Two halves:
// the indicator must stay up for the whole run (elapsed time ticking, so
// quiet work still looks alive), and a silent stream must resync on its
// own instead of hanging until the user pokes it.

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

export function elapsedLabel(since: number, now: number): string {
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

/** The one line in the working bar: activity, elapsed, reconnecting note. */
export function doingLabel(base: string, state: WorkState, now: number): string {
  if (state.since === null) return base;
  const bits = [base.replace(/…$/, ""), elapsedLabel(state.since, now)];
  if (state.reconnecting) bits.push("reconnecting…");
  return bits.join(" · ");
}
