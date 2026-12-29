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
