// The panel beside the chat: what Muse is doing, one task per request, with
// every step of each.
import { el } from "./markdown";
import { row, span, type Step } from "./steps";

export type Ask = { at_ms: number; text: string };
export type Task = { id: string; title: string; steps: Step[]; current: boolean };

/** A step running, or a task silent, this long is worth pointing at. */
const SLOW_MS = 60_000;

/** Each step belongs to the last thing the user asked before it. Newest first;
    the newest is kept while Muse works, even before its first step. */
export function tasks(asks: Ask[], steps: Step[], working: boolean): Task[] {
  const all: Task[] = [...asks]
    .sort((a, b) => a.at_ms - b.at_ms)
    .map((a) => ({ id: `ask-${a.at_ms}`, title: a.text.trim().split("\n")[0].slice(0, 90) || "Files", steps: [], current: false }));
  const times = [...asks].map((a) => a.at_ms).sort((a, b) => a - b);
  const earlier: Task = { id: "earlier", title: "Earlier work", steps: [], current: false };
  for (const step of [...steps].sort((a, b) => a.at_ms - b.at_ms)) {
    let i = times.length - 1;
    while (i >= 0 && times[i] > step.at_ms) i--;
    (all[i] ?? earlier).steps.push(step);
  }
  all.unshift(earlier);
  if (working) all[all.length - 1].current = true;
  return all.filter((t) => t.steps.length || t.current).reverse();
}

/** Every step prints in full until the user folds it. */
const shut = new Set<string>();
/** Tasks the user folded or unfolded; the rest follow the default. */
const chosen = new Map<string, boolean>();
let drawnKey = "";

/** Elapsed times move without new state: only their text changes. */
function tick(root: HTMLElement) {
  const now = Date.now();
  for (const node of root.querySelectorAll<HTMLElement>("[data-since]")) {
    const ran = now - Number(node.dataset.since);
    node.textContent = `${node.dataset.say} ${span(ran)}`;
    node.classList.toggle("slow", ran > SLOW_MS);
  }
}

function live(say: string, since: number, tag: string, name: string) {
  const node = el(tag as "span", name);
  node.dataset.since = String(since);
  node.dataset.say = say;
  return node;
}

function taskView(task: Task, first: boolean, doing: string): HTMLElement {
  const node = el("details", "task");
  node.open = chosen.get(task.id) ?? first;
  const running = task.steps.filter((s) => s.state === "running");
  const failed = task.steps.filter((s) => s.state === "failed").length;
  const state = task.current || running.length ? "running" : failed ? "failed" : "done";
  node.classList.add(state);
  const head = el("summary", "task-head");
  head.addEventListener("click", () => chosen.set(task.id, !node.open));
  const tools = task.steps.filter((s) => s.source !== "think").length;
  const count = `${tools} step${tools === 1 ? "" : "s"}${failed ? ` · ${failed} failed` : ""}`;
  head.append(el("b", "", task.title), el("span", "task-state", `${state === "running" ? "Working" : state === "failed" ? "Had errors" : "Done"} · ${count}`));
  node.append(head);
  for (const step of task.steps) {
    const view = row(step, new Set());
    if (view instanceof HTMLDetailsElement) {
      view.open = !shut.has(step.id);
      view.addEventListener("toggle", () => (view.open ? shut.delete(step.id) : shut.add(step.id)));
    }
    if (step.state === "running") {
      view.querySelector(".step-time")?.replaceWith(live("running", step.at_ms, "span", "step-time"));
    }
    node.append(view);
  }
  if (task.current) {
    const last = task.steps[task.steps.length - 1];
    node.append(el("p", "task-now", doing));
    if (!running.length && last) node.append(live("No new step for", last.done_ms ?? last.at_ms, "p", "task-quiet"));
  }
  return node;
}

export function drawActivity(root: HTMLElement, list: Task[], doing: string) {
  const key = JSON.stringify([list, doing]);
  if (key === drawnKey) return;
  drawnKey = key;
  const at = root.scrollTop;
  root.replaceChildren(
    ...(list.length ? list.map((task, i) => taskView(task, i === 0, doing)) : [el("p", "task-none", "Nothing yet. Ask Muse something and each step shows here.")]),
  );
  root.scrollTop = at;
  tick(root);
}

export function startClock(root: HTMLElement) {
  setInterval(() => tick(root), 1000);
}
