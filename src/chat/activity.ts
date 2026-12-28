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
    : failed ? "Check steps" : task.shared ? "Activity" : task.sharedReply ? "Shared reply" : "Awaiting reply";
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
