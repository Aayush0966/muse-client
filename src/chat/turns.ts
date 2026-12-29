// The conversation in turns. Everything Muse says and does for one request is
// one turn: its name once, what it did on the way as one trail, and what it
// has to tell you as messages.
import { isAsk } from "./askcard";
import type { Step } from "./steps";

/** What this file needs to know of a message. */
export type Said = {
  seq: number;
  id: string;
  role: "user" | "assistant";
  text: string;
  at_ms: number;
  push: boolean;
  files: unknown[];
  choices: unknown[];
  voices: unknown[];
  card: unknown;
  html: string | null;
  tool_result: string | null;
};

export type Note = { seq: number; id: string; at_ms: number; text: string };
export type Part = { note: Note } | { step: Step };
export type Item<M> =
  | { kind: "day"; at_ms: number }
  | { kind: "head"; id: string }
  | { kind: "message"; message: M; first: boolean }
  | { kind: "ask"; step: Step }
  | { kind: "trail"; id: string; parts: Part[]; running: boolean };

/** Quiet this long, and what comes next is a turn of its own. */
const PAUSE_MS = 10 * 60_000;
const NOTE_CHARS = 220;

/** A line said in passing ("Reading all the links."), not something to keep:
    short, plain, and asking nothing. */
export function passing(m: Said): boolean {
  if (m.role !== "assistant" || m.tool_result !== null || m.push || m.card || m.html !== null) return false;
  if (m.files.length || m.choices.length || m.voices.length) return false;
  const text = m.text.trim();
  return !!text && text.length <= NOTE_CHARS && !/^task\s+\d+/im.test(text) && !text.includes("?") && !/\n\s*\n|```|^\s*(#|[-*] |\d+\. |>|\|)/m.test(text);
}

/** A note as plain words: no emphasis marks, links by their name. */
export const plain = (text: string) =>
  text.trim().replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/[*`]|(?<!\w)_|_(?!\w)/g, "").replace(/\s+/g, " ");

const day = (ms: number) => new Date(ms).toDateString();

/** `messages` and `steps` in the order to show them. `busy`: Muse is working
    on the last turn now. */
export function plan<M extends Said>(messages: M[], steps: Step[], busy: boolean): Item<M>[] {
  type Event = { at: number; end: number; message?: M; step?: Step };
  const queue = [...steps].sort((a, b) => a.at_ms - b.at_ms);
  const events: Event[] = [];
  let qi = 0;
  const upTo = (ms: number) => {
    while (qi < queue.length && queue[qi].at_ms <= ms) {
      const step = queue[qi++];
      events.push({ at: step.at_ms, end: step.done_ms ?? step.at_ms, step });
    }
  };
  for (const message of messages) {
    if (message.at_ms) upTo(message.at_ms - 1);
    events.push({ at: message.at_ms, end: message.at_ms, message });
  }
  upTo(Infinity);

  const items: Item<M>[] = [];
  let turn: Event[] = [];
  const close = (last: boolean) => {
    if (!turn.length) return;
    const working = last && busy;
    // A real reply carries text/widget/files/choices — a bare browser_task card
    // arriving later must never treat the actual text answer as a "passing" note.
    const hasContent = (m: M) =>
      !!(m.text.trim() || m.html !== null || m.files.length || m.choices.length || m.voices.length);
    const lastContentReply = turn.reduce((at, e, i) => (e.message && e.message.role === "assistant" && hasContent(e.message) ? i : at), -1);
    const lastWorkStep = turn.reduce((at, e, i) => (e.step && e.step.source !== "think" ? i : at), -1);
    let trail: Part[] = [];
    const flush = (running: boolean) => {
      if (!trail.length) return;
      // Once a turn has finished, omit trails that hold only ephemeral "think"
      // status snapshots ("is working", "is responding") with no real tool steps
      // or folded notes — keeps plain Q&A clean.
      const thinkOnly = !running && trail.every((p) => "step" in p && p.step.source === "think");
      if (!thinkOnly) {
        const start = trail[0];
        items.push({ kind: "trail", id: "note" in start ? `n${start.note.seq}` : start.step.id, parts: trail, running });
      }
      trail = [];
    };
    const { message, step } = turn[0];
    items.push({ kind: "head", id: message ? `m${message.seq}` : step!.id });
    turn.forEach(({ message, step }, i) => {
      // Only fold a short passing line into the work box when actual tool work
      // follows it (and, once done, a later content reply supersedes it).
      const folded = !!message && i < lastWorkStep && (working || i < lastContentReply) && passing(message);
      if (step && !isAsk(step)) trail.push({ step });
      else if (folded) trail.push({ note: { seq: message.seq, id: message.id, at_ms: message.at_ms, text: plain(message.text) } });
      else {
        flush(false);
        items.push(step ? { kind: "ask", step } : { kind: "message", message: message!, first: false });
      }
    });
    flush(working);
    if (working && items[items.length - 1]?.kind !== "trail") {
      items.push({ kind: "trail", id: "now", parts: [], running: true });
    }
    turn = [];
  };
  let today = "";
  let end = 0;
  for (const event of events) {
    const at = event.at || end;
    const said = event.message?.role === "user" && event.message.tool_result === null;
    if (at && day(at) !== today) {
      close(false);
      today = day(at);
      items.push({ kind: "day", at_ms: at });
    } else if (said || (end && at - end > PAUSE_MS)) close(false);
    if (said) items.push({ kind: "message", message: event.message!, first: items[items.length - 1]?.kind !== "message" });
    else turn.push(event);
    end = Math.max(end, event.end || at);
  }
  // Nothing from Muse yet on this turn: always show that it is working.
  if (busy && !turn.length) items.push({ kind: "head", id: "now" }, { kind: "trail", id: "now", parts: [], running: true });
  close(true);
  return items;
}
