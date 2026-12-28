// The panel beside the chat: the pages Muse works in (pages.ts), and under
// them what it did, one task per request, with every step of each.
import { el } from "./markdown";
import { row, span } from "./steps";
import type { Task } from "./taskTimeline";

const SLOW_MS = 60_000;

/** Steps whose output the user opened. */
const opened = new Set<string>();
/** Tasks the user folded or unfolded; the rest follow the default. */
const chosen = new Map<string, boolean>();
const cards = new Map<string, { key: string; node: HTMLElement }>();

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
  node.open = chosen.get(task.id) ?? (first || task.current || task.steps.some(s => s.state === "running"));
  const running = task.steps.filter((s) => s.state === "running");
  const failed = task.steps.filter((s) => s.state === "failed").length;
  const state = task.current || running.length ? "running" : failed ? "failed" : task.reply?.done ? "done" : "pending";
  node.classList.add(state);
  const head = el("summary", "task-head");
  head.addEventListener("click", () => chosen.set(task.id, !node.open));
  const tools = task.steps.filter(s => s.source !== "think");
  const completed = tools.filter(s => s.state === "done").length;
  const status = state === "running" ? "Working" : task.reply?.done ? "Answered"
    : failed ? "Check steps" : task.shared ? "Activity" : task.progress ? "Last update" : task.sharedReply ? "Shared reply" : "Awaiting reply";
  const count = tools.length ? `${completed}/${tools.length} steps complete` : "";
  head.append(el("b", "", task.title), el("span", "task-state",
    [status, count, failed ? `${failed} failed` : ""].filter(Boolean).join(" · ")));
  node.append(head);
  if (tools.length) {
    const meter = el("progress", "task-progress");
    meter.max = tools.length;
    meter.value = completed;
    meter.setAttribute("aria-label", "Completed steps so far");
    node.append(meter);
  }
  for (const step of task.steps) {
    const view = row(step, opened);
    if (step.state === "running") {
      view.querySelector(".step-time")?.replaceWith(live("running", step.at_ms, "span", "step-time"));
    }
    node.append(view);
  }
  if (task.reply) {
    const reply = task.reply;
    const jump = el("button", "task-answer", reply.excerpt.replace(/\*\*|__|`/g, ""));
    jump.title = "Go to reply";
    jump.onclick = () => {
      const article = document.querySelector<HTMLElement>(`article[data-id="${CSS.escape(reply.id)}"]`);
      const heading = reply.number && article && [...article.querySelectorAll("h2,h3,h4")].find(h =>
        h.textContent?.match(/^Task\s+(\d+)\b/i)?.[1] === String(reply.number));
      (heading || article)?.scrollIntoView({ block: "center" });
      article?.classList.add("found");
      setTimeout(() => article?.classList.remove("found"), 1600);
    };
    node.append(jump);
  }
  if (task.current) {
    const last = task.steps[task.steps.length - 1];
    if (doing) node.append(el("p", "task-now", doing));
    if (!running.length && last) node.append(live("No new step for", last.done_ms ?? last.at_ms, "p", "task-quiet"));
  }
  return node;
}

export function drawActivity(root: HTMLElement, list: Task[], doing: string) {
  const active = list.filter(t => t.current);
  const keep = new Set<string>();
  const nodes = list.map((task, i) => {
    const detail = active.length === 1 && active[0] === task ? doing : "";
    const key = JSON.stringify([task, detail, i === 0]);
    keep.add(task.id);
    let card = cards.get(task.id);
    if (card?.key !== key) {
      card = { key, node: taskView(task, i === 0, detail) };
      cards.set(task.id, card);
    }
    return card.node;
  });
  for (const id of cards.keys()) if (!keep.has(id)) {
    cards.delete(id);
    chosen.delete(id);
  }
  if (!nodes.length) nodes.push(el("p", "task-none", "Each task will appear here."));
  const wanted = new Set(nodes);
  for (const child of [...root.children]) if (!wanted.has(child as HTMLElement)) child.remove();
  nodes.forEach((node, index) => {
    const current = root.children.item(index);
    if (current !== node) root.insertBefore(node, current);
  });
  tick(root);
}

export function startClock(root: HTMLElement) {
  setInterval(() => { if (!document.hidden && root.offsetParent) tick(root); }, 1000);
}
