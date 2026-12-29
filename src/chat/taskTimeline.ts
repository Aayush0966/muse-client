import type { Step } from "./steps";

export type TaskUpdate = {
  id: number;
  title: string;
  state: "queued" | "working" | "blocked" | "done" | "failed" | "cancelled";
  note: string;
  progress?: number | null;
};

type Message = {
  id: string; role: "user" | "assistant"; text: string; at_ms: number;
  task_updates?: TaskUpdate[];
};

export type Task = {
  id: string;
  title: string;
  state: TaskUpdate["state"] | "unassigned";
  steps: Step[];
  reports: { at: number; text: string }[];
  progress?: number | null;
  reply?: { id: string; number: number };
};

export const statusLabel = {
  queued: "Queued", working: "Working", blocked: "Blocked", done: "Done",
  failed: "Failed", cancelled: "Cancelled", unassigned: "Not assigned to a task",
};

const label = /^\s*(?:#{1,4}\s+)?(?:\*\*)?task\s+(\d+)\b(?:\*\*)?[\s.:–—-]*(?:\*\*)?\s*/i;
const numbered = /^(\d+)[.)]\s+/;

// Only top-level lists and explicit labels. A code sample can contain both.
function sections(text: string, lists = false) {
  const parts: { number: number; text: string }[] = [];
  let fence = "";
  let kind = "";
  for (const line of text.split("\n")) {
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})/)?.[1];
    if (marker) fence = fence ? (marker.startsWith(fence) ? "" : fence) : marker;
    const match = !fence && (label.exec(line) || (lists && numbered.exec(line)));
    const bullet = !fence && lists && /^[-*]\s+/.exec(line);
    const style = match ? (label.test(line) ? "task" : "number") : bullet ? "bullet" : "";
    if (style && (!kind || style === kind)) {
      kind = style;
      const n = match ? Number(match[1]) : parts.length + 1;
      parts.push({ number: n, text: line.slice((match || bullet || [""])[0].length) });
    } else if (parts.length) parts[parts.length - 1].text += "\n" + line;
  }
  return parts;
}

export function addTask(text: string) {
  const value = text.trimEnd();
  if (!value) return "Task 1: ";
  const parts = sections(value, true);
  if (!parts.length) return `Task 1: ${value}\nTask 2: `;
  const last = parts[parts.length - 1];
  if (!last.text.trim()) return value + " ";
  const prefix = value.split("\n").some((line) => label.test(line)) ? `Task ${last.number + 1}:`
    : /^[-*]\s+/m.test(value) ? "-" : `${last.number + 1}.`;
  return `${value}\n${prefix} `;
}

export function separateAnswers(text: string) {
  if (!/task\s+\d+/i.test(text) || sections(text).length < 2) return text;
  let fence = "";
  return text.split("\n").map((line) => {
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})/)?.[1];
    if (marker) fence = fence ? (marker.startsWith(fence) ? "" : fence) : marker;
    return !fence && label.test(line) ? "\n" + line : line;
  }).join("\n").trimStart();
}

// Only Muse's structured reports create tasks or change their state.
// Neither a completed reply nor an idle chat finishes an individual job.
export function tasks(messages: Message[], steps: Step[], session: string | null = null): Task[] {
  const byId = new Map<number, Task>();
  for (const message of messages) {
    if (message.role !== "assistant" || !message.task_updates?.length) continue;
    for (const update of message.task_updates) {
      const { id, title, state, note, progress } = update;
      const task: Task = byId.get(id) ?? {
        id: JSON.stringify([session, id]), title, state, reports: [], steps: [],
      };
      task.title = id + ". " + title;
      task.state = state;
      task.progress = progress;
      const report = note || statusLabel[state];
      if (task.reports[task.reports.length - 1]?.text !== report) {
        task.reports.push({ at: message.at_ms, text: report });
      }
      // Only link to the message carrying the current update. A later
      // progress-only report must not point to an earlier answer.
      task.reply = message.text.trim() ? { id: message.id, number: id } : undefined;
      byId.set(id, task);
    }
  }
  const other: Step[] = [];
  for (const step of steps) {
    const n = step.muse_task ?? Number(/^Task (\d+):/i.exec(step.title)?.[1]);
    const task = byId.get(n);
    if (task) task.steps.push(step);
    else other.push(step);
  }
  const list = [...byId.values()];
  list.sort((a, b) => Number(isOpen(b)) - Number(isOpen(a)));
  if (other.length) list.push({
    id: JSON.stringify([session, null]), title: "Other activity", state: "unassigned", steps: other, reports: [],
  });
  return list;
}

export function isOpen(task: Task) {
  return task.state === "working" || task.state === "blocked" || task.state === "queued";
}
