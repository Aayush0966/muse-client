// The panel beside the chat: the pages Muse works in (pages.ts), and under
// them what it did, grouped by the task IDs Muse reports.
import { el } from "./markdown";
import { row, span } from "./steps";
import { isOpen, statusLabel, type Task } from "./taskTimeline";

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

function taskView(task: Task, first: boolean): HTMLElement {
  const node = el("details", "task");
  node.open = chosen.get(task.id) ?? (first || isOpen(task));
  node.classList.add(task.state);
  const head = el("summary", "task-head");
  head.addEventListener("click", () => chosen.set(task.id, !node.open));
  const latest = task.reports[task.reports.length - 1];
  const percent = task.progress == null ? "" : " · " + task.progress + "%";
  const time = latest ? " · " + new Date(latest.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : "";
  head.append(el("b", "", task.title), el("span", "task-state", statusLabel[task.state] + percent + time));
  node.append(head);
  if (task.progress != null) {
    const meter = el("progress", "task-progress");
    meter.max = 100;
    meter.value = task.progress;
    meter.setAttribute("aria-label", "Progress reported by Muse");
    node.append(meter);
  }
  if (latest) {
    const text = el("p", "task-now", latest.text);
    text.title = "Muse updated this task at " + new Date(latest.at).toLocaleTimeString();
    if (latest.text !== statusLabel[task.state]) node.append(text);
    if (task.reports.length > 1) {
      const history = el("details", "task-history");
      history.append(el("summary", "", "Earlier updates"));
      for (const report of task.reports.slice(0, -1)) {
        const time = new Date(report.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
        history.append(el("p", "", time + " · " + report.text));
      }
      node.append(history);
    }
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
    const jump = el("button", "task-answer", "View reply ↗");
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
  return node;
}

export function drawActivity(root: HTMLElement, list: Task[]) {
  const keep = new Set<string>();
  const nodes = list.map((task, i) => {
    const key = JSON.stringify([task, i === 0]);
    keep.add(task.id);
    let card = cards.get(task.id);
    if (card?.key !== key) {
      const node = taskView(task, i === 0);
      const history = node.querySelector<HTMLDetailsElement>(".task-history");
      if (history && card?.node.querySelector(".task-history[open]")) history.open = true;
      card = { key, node };
      cards.set(task.id, card);
    }
    return card.node;
  });
  for (const id of cards.keys()) if (!keep.has(id)) {
    cards.delete(id);
    chosen.delete(id);
  }
  if (!nodes.length) nodes.push(el("p", "task-none", "No task updates from Muse yet."));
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
