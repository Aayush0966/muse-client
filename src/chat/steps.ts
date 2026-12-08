// What Muse did between its messages: the tools it ran, on its own computer
// or in this app.
import { el } from "./markdown";

export type Step = {
  id: string;
  at_ms: number;
  done_ms: number | null;
  source: "muse" | "app";
  title: string;
  detail: string;
  state: "running" | "done" | "failed";
  output: string;
};

/** More finished steps than this fold away. */
const SHOWN = 4;

const took = (step: Step) => {
  const seconds = step.done_ms === null ? 0 : Math.round((step.done_ms - step.at_ms) / 1000);
  return seconds < 2 ? "" : seconds < 90 ? `${seconds}s` : `${Math.round(seconds / 60)} min`;
};

function row(step: Step, open: Set<string>): HTMLElement {
  const more = step.output || step.detail.length > 60;
  const node = el(more ? "details" : "div", `step ${step.state} from-${step.source}`);
  const head = el(more ? "summary" : "div", "step-head");
  const mark = el("span", "step-mark");
  mark.setAttribute("role", "img");
  mark.setAttribute("aria-label", step.state === "running" ? "Running" : step.state === "done" ? "Done" : "Failed");
  head.append(mark, el("b", "", step.title), el("span", "step-detail", step.detail));
  if (step.source === "app") head.append(el("span", "step-where", "in this app"));
  const time = took(step);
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

/** One run of steps. `open` remembers what the user unfolded. */
export function stepsView(steps: Step[], open: Set<string>): HTMLElement {
  const wrap = el("div", "steps");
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
