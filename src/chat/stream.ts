// A stream frame replaces the tail starting at the first unfinished message.
// Use the most recent queued snapshot even if it hasn't painted yet.
type Row = { seq: number; id: string; done: boolean };
type Frame<M extends Row> = {
  session: string | null;
  messages: M[];
  prefix?: [number, number, string] | null;
};

export function streamMessages<M extends Row>(base: Frame<M> | null, frame: Frame<M>): M[] | null {
  if (!frame.prefix) return frame.messages;
  if (!base || base.session !== frame.session) return null;
  const [count, seq, id] = frame.prefix;
  const last = base.messages[count - 1];
  if (!last?.done || last.seq !== seq || last.id !== id) return null;
  return base.messages.slice(0, count).concat(frame.messages);
}

type TextRow = Row & {
  role: string;
  at_ms: number;
  text: string;
  files: unknown[];
  choices: unknown[];
  voices: unknown[];
  html: unknown;
  card: unknown;
  tool_result: unknown;
  reply_to: unknown;
};

/** An ordinary trailing draft cannot change earlier turn boundaries. Require
 * reference equality for every completed row: a queued full snapshot can
 * precede a delta in the same paint, even when prefix lengths still match. */
export function textDelta<M extends TextRow>(previous: M[], messages: M[], prefix?: Frame<M>["prefix"]): boolean {
  const index = messages.length - 1;
  if (!prefix || prefix[0] !== index || previous.length !== messages.length) return false;
  const before = previous[index];
  const after = messages[index];
  const simple = (m: M) => !m.done && m.role === "assistant" && !!m.text.trim() &&
    !m.files.length && !m.choices.length && !m.voices.length && m.html === null && !m.card &&
    m.tool_result === null && !m.reply_to && !/!\[|```|~~~/.test(m.text);
  if (!before || before.id !== after.id || before.seq !== after.seq || before.at_ms !== after.at_ms ||
      !simple(before) || !simple(after)) return false;
  for (let i = 0; i < index; i++) if (previous[i] !== messages[i]) return false;
  return true;
}
