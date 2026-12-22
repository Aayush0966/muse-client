// What Muse did between its messages: what it was thinking, and the tools
// it ran, on its own computer or in this app, as one timeline.
import { el } from "./markdown";

export type Step = {
  id: string;
  at_ms: number;
  done_ms: number | null;
  source: "muse" | "app" | "think";
  name: string;
  title: string;
  detail: string;
  state: "running" | "done" | "failed";
  output: string;
};

/** More finished steps than this fold away. */
const SHOWN = 8;

const clock = (ms: number) =>
  new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

export const span = (ms: number) => {
  const seconds = ms / 1000;
  if (seconds < 1) return `${Math.max(1, Math.round(ms))}ms`;
  if (seconds < 90) return `${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)}s`;
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)}m ${whole % 60}s`;
};

const took = (step: Step) => (step.done_ms === null ? "" : span(step.done_ms - step.at_ms));

export function row(step: Step, open: Set<string>): HTMLElement {
  const more = step.output || step.detail.length > 60;
  const node = el(more ? "details" : "div", `step ${step.state} from-${step.source}`);
  const head = el(more ? "summary" : "div", "step-head");
  const mark = el("span", "step-mark");
  mark.setAttribute("role", "img");
  mark.setAttribute(
    "aria-label",
    step.source === "think" ? "Thinking" : step.state === "running" ? "Running" : step.state === "done" ? "Done" : "Failed",
  );
  head.append(mark, el("span", "step-clock", clock(step.at_ms)), el("b", "", step.title));
  if (step.name && step.name !== step.title) head.append(el("code", "step-name", step.name));
  head.append(el("span", "step-detail", step.detail));
  if (step.source === "app") head.append(el("span", "step-where", "in this app"));
  // The activity panel has no room for these (chat.css).
  head.title = [clock(step.at_ms), step.source === "app" ? "in this app" : ""].filter(Boolean).join(" · ");
  const time = step.state === "running" ? "running…" : took(step);
  if (time) head.append(el("span", "step-time", time));
  node.append(head);
  if (more) {
    const details = node as HTMLDetailsElement;
    details.open = open.has(step.id);
    details.addEventListener("toggle", () => (details.open ? open.add(step.id) : open.delete(step.id)));
    if (step.detail.length > 60) node.append(el("p", "step-full", step.detail));
    if (step.output) node.append(el("pre", "", step.output));
  }
  return node;
}

/** One run of steps, hidden until the user asks to see the timeline.
    `open` remembers what the user unfolded. */
export function stepsView(steps: Step[], open: Set<string>): HTMLElement {
  const wrap = el("details", "steps");
  const key = `run-${steps[0]?.id ?? ""}`;
  wrap.open = open.has(key);
  wrap.addEventListener("toggle", () => (wrap.open ? open.add(key) : open.delete(key)));
  const failed = steps.filter((s) => s.state === "failed").length;
  const running = steps.find((s) => s.state === "running");
  const start = steps[0]?.at_ms ?? 0;
  const end = Math.max(...steps.map((s) => s.done_ms ?? s.at_ms), start);
  // One quiet line, like Claude's "Worked for 1m 20s": open it for detail.
  const count = `${steps.length} ${steps.length === 1 ? "step" : "steps"}`;
  const bits = running ? [`Working · ${running.title}`, count] : [end > start ? `Worked for ${span(end - start)}` : "Worked", count];
  if (failed) bits.push(`${failed} failed`);
  wrap.append(el("summary", "steps-head", bits.join(" · ")));
  const fold = steps.length > SHOWN + 1 ? steps.length - SHOWN : 0;
  if (fold) {
    const earlier = el("details", "steps-earlier");
    const key = `earlier-${steps[0].id}`;
    earlier.open = open.has(key);
    earlier.addEventListener("toggle", () => (earlier.open ? open.add(key) : open.delete(key)));
    earlier.append(el("summary", "", `${fold} earlier steps`), ...steps.slice(0, fold).map((s) => row(s, open)));
    wrap.append(earlier);
  }
  wrap.append(...steps.slice(fold).map((s) => row(s, open)));
  return wrap;
}
