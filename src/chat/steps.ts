// One thing Muse did: what it was thinking, or a tool it ran, on its own
// computer or in this app. Shown in a turn's trail and the Activity panel.
import { el } from "./markdown";

export type Step = {
  muse_task?: number | null;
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

const clock = (ms: number) =>
  new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

export const span = (ms: number) => {
  const seconds = ms / 1000;
  if (seconds < 1) return `${Math.max(1, Math.round(ms))}ms`;
  if (seconds < 90) return `${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)}s`;
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)}m ${whole % 60}s`;
};

const took = (step: Step) => {
  if (step.source === "think" || step.done_ms === null || step.done_ms <= step.at_ms) return "";
  return span(step.done_ms - step.at_ms);
};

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
  head.append(mark, el("b", "", step.title), el("span", "step-detail", step.detail));
  head.title = [clock(step.at_ms), step.name === step.title ? "" : step.name, step.source === "app" ? "in this app" : ""].filter(Boolean).join(" · ");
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
