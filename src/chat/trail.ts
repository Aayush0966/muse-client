// What Muse did on the way to an answer, as one line that opens: while it
// works, what it is doing now; afterwards, how long it took.
import { el } from "./markdown";
import { row, span } from "./steps";
import type { Part } from "./turns";

/** Lines shown under the head while Muse works. */
const LIVE_LINES = 3;

const activeClocks = new Set<HTMLElement>();

const time = (p: Part) => ("note" in p ? p.note.at_ms : p.step.at_ms);
const note = (text: string) => el("p", "trail-note", text);

export function trailView(
  id: string,
  parts: Part[],
  running: boolean,
  doing: string,
  open: Set<string>,
  stepsOpen: Set<string>,
  sinceMs?: number | null,
): HTMLElement {
  const wrap = el("details", `trail${running ? " running" : ""}`);
  const steps = parts.flatMap((p) => ("step" in p && p.step.source !== "think" ? [p.step] : []));
  const failed = steps.filter((s) => s.state === "failed").length;
  const start = parts.length ? time(parts[0]) : (sinceMs ?? Date.now());
  const end = Math.max(start, ...parts.map((p) => ("note" in p ? p.note.at_ms : (p.step.done_ms ?? p.step.at_ms))));
  // Which messages are in here, for search.
  wrap.dataset.holds = parts.flatMap((p) => ("note" in p ? [p.note.id] : [])).join(" ");
  wrap.dataset.key = id;

  const head = el("summary", "trail-head");
  const mark = el("span", "trail-mark");
  mark.setAttribute("aria-hidden", "true");
  head.append(mark);
  if (running) {
    head.append(el("b", "", "Working"));
    const clock = el("span", "trail-count", span(Math.max(0, Date.now() - start)));
    clock.dataset.clock = String(start);
    activeClocks.add(clock);
    head.append(clock);
  } else head.append(el("b", "", end - start >= 1000 ? `Worked for ${span(end - start)}` : "Worked"));
  const counts = [steps.length ? `${steps.length} step${steps.length === 1 ? "" : "s"}` : "", failed ? `${failed} failed` : ""].filter(Boolean).join(", ");
  if (counts) head.append(el("span", "trail-count", counts));
  wrap.append(head);

  // Built when it is first opened: a long task has hundreds of steps.
  const list = el("div", "trail-list");
  const fill = () => {
    if (!list.childNodes.length) list.append(...parts.map((p) => ("note" in p ? note(p.note.text) : row(p.step, stepsOpen))));
  };
  wrap.append(list);
  wrap.open = open.has(id) && parts.length > 0;
  if (wrap.open) fill();
  wrap.addEventListener("toggle", () => {
    if (wrap.open) {
      fill();
      // Opened just now, not drawn again: bring what was asked for into view.
      if (!open.has(id)) requestAnimationFrame(() => wrap.scrollIntoView({ block: "nearest" }));
      open.add(id);
    } else open.delete(id);
  });
  if (!running) return wrap;

  // The last few things, newest last; `doing` is Muse's own word for now.
  const said = parts.slice(-12).map((p) => {
    if ("note" in p) return p.note.text;
    const { title, detail } = p.step;
    return detail && detail.length < 90 && !detail.includes("\n") ? `${title}: ${detail}` : title;
  });
  const lines = said.filter((line, i) => line && line !== said[i - 1]).slice(-LIVE_LINES);
  if (!lines.length && doing && !/^working[.…]*$/i.test(doing.trim())) lines.push(doing);
  const box = el("div", "trail-box");
  const live = el("div", "trail-live");
  live.append(...lines.map((line) => el("p", "", line)));
  box.append(wrap, live);
  return box;
}

/** Keep the clocks of running trails going without a redraw. */
export function startTrailClock(_root: HTMLElement) {
  setInterval(() => {
    if (document.hidden || !activeClocks.size) return;
    const now = Date.now();
    for (const node of activeClocks) {
      if (!node.isConnected) {
        activeClocks.delete(node);
        continue;
      }
      node.textContent = span(Math.max(0, now - Number(node.dataset.clock)));
    }
  }, 1000);
}
