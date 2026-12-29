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
    if (node.closest(".task-history:not([open])")) continue;
    const ran = Math.max(0, now - Number(node.dataset.since));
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

const clock = new Intl.DateTimeFormat([], { hour: "2-digit", minute: "2-digit" });

function taskView(task: Task, first: boolean): HTMLDetailsElement {
  const node = el("details", "task");
  node.open = chosen.get(task.id) ?? (first || isOpen(task));
  node.classList.add(task.state);
  const head = el("summary", "task-head");
  head.addEventListener("click", () => chosen.set(task.id, !node.open));
  const latest = task.reports[task.reports.length - 1];
  const percent = task.progress == null ? "" : " · " + task.progress + "%";
  const time = task.updatedAt ? " · " + clock.format(task.updatedAt) : "";
  head.append(el("b", "", task.title), el("span", "task-state", statusLabel[task.state] + percent + time));
  node.append(head);
  if (task.progress != null) {
    const meter = el("progress", "task-progress");
    meter.max = 100;
    meter.value = task.progress;
    meter.setAttribute("aria-label", "Progress reported by Muse");
    node.append(meter);
  }
  const running = task.steps.filter(s => s.state === "running").sort((a, b) => b.at_ms - a.at_ms)[0];
  if (running && (isOpen(task) || task.state === "unassigned")) {
    const current = live(running.title + " ·", running.at_ms, "span", "task-current");
    head.append(current);
  }
  if (latest && latest.text !== statusLabel[task.state] && latest.text !== running?.title) {
    node.append(el("p", "task-now", latest.text));
  }

  // Build potentially large tool output only on demand. Reports and tool
  // actions share one timeline, newest first.
  const reports = task.reports.slice(0, -1);
  if (reports.length || task.steps.length) {
    const history = el("details", "task-history");
    history.append(el("summary", "", "Timeline · " + (reports.length + task.steps.length)));
    const fill = () => {
      if (!history.open || history.childElementCount > 1) return;
      const events = [
        ...reports.map(report => ({ at: report.at, draw: () => el("p", "", clock.format(report.at) + " · " + report.text) })),
        ...task.steps.map(step => ({
          at: step.at_ms,
          draw: () => {
            const action = row(step, opened);
            const duration = action.querySelector(".step-time");
            if (step.state === "running") duration?.replaceWith(live("Running", step.at_ms, "span", "step-time"));
            else if (!duration) action.querySelector(".step-head")?.append(el("span", "step-time", clock.format(step.at_ms)));
            return action;
          },
        })),
      ];
      history.append(...events.sort((a, b) => b.at - a.at).map(e => e.draw()));
      tick(history);
    };
    history.addEventListener("toggle", fill);
    node.append(history);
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

export function resetActivity() {
  opened.clear();
  chosen.clear();
  cards.clear();
}

export function startClock(root: HTMLElement) {
  setInterval(() => {
    if (document.hidden || !document.body.classList.contains("activity-open")) return;
    if (!root.querySelector("[data-since]")) return;
    tick(root);
  }, 1000);
}
