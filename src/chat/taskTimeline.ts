import type { Step } from "./steps";

type Message = {
  id: string; role: "user" | "assistant"; text: string; at_ms: number;
  done: boolean; push: boolean; reply_to: string | null; tool_result: string | null;
  files: unknown[];
};

export type Task = {
  id: string; title: string; steps: Step[]; current: boolean;
  reply?: { id: string; excerpt: string; done: boolean; number?: number };
  shared?: boolean;
  sharedReply?: boolean;
  progress?: boolean;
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

function makeTask(id: string, title: string, shared = false): Task {
  return { id, title: title.trim().split("\n")[0].slice(0, 100) || "Files", steps: [], current: false, shared };
}

// A reply can target an earlier request. Untagged tool events have no parent
// in the wire format, so show them once in a shared trail during overlap.
// Message.done only means the text stream ended. An acknowledgement
// does not finish the job, even when another prompt follows immediately.
function inProgress(text: string) {
  return /^(?:on it\b|working on (?:it|that)\b|(?:i['’]m|i am|i['’]ll|i will|let me)\s+(?:now\s+)?(?:check|look|run|start|work|rename|review|test|build|fix|investigat|updat|deploy|open|search|read|verify|compar))/i.test(text.trim().replace(/^[*#\s]+/, ""));
}

export function tasks(messages: Message[], steps: Step[], working: boolean): Task[] {
  const groups: Task[][] = [];
  const byRequest = new Map<string, Task[]>();
  let batch: Task[] = [];
  let shared: Task | undefined;
  function common() {
    if (!shared) {
      shared = makeTask("shared-" + (batch[0]?.id ?? "past"), batch.length ? "Shared activity" : "Earlier activity", true);
      groups.push([shared]);
    }
    return shared;
  }
  const events = [
    ...messages.filter(m => !m.push && m.tool_result === null).map(message => ({ at: message.at_ms, message })),
    ...steps.map(step => ({ at: step.at_ms, step })),
  ].sort((a, b) => a.at - b.at);
  for (const event of events) {
    if ("step" in event) {
      const step = event.step;
      const n = Number(label.exec(step.title)?.[1]);
      const open = batch.filter(t => !t.reply?.done);
      const owner = batch[n - 1] ?? (batch.length === 1 ? batch[0] : !n && open.length === 1 ? open[0] : common());
      owner.steps.push(step);
      if (step.state === "running" && owner.reply) owner.reply.done = false;
      continue;
    }
    const m = event.message;
    if (m.role === "user") {
      const parts = sections(m.text, true);
      const separate = parts.length > 1 && parts.every((p, i) => p.number === i + 1 && p.text.trim());
      const group = separate
        ? parts.map(p => makeTask(`${m.id}-${p.number}`, `${p.number}. ${p.text.trim()}`))
        : [makeTask(m.id, m.text || (m.files.length ? "Review attachments" : "Request"))];
      if (batch.every(t => t.reply?.done) || shared?.reply?.done) {
        batch = [];
        shared = undefined;
      }
      batch.push(...group);
      byRequest.set(m.id, group);
      groups.push(group);
    } else if (m.text.trim() || m.files.length) {
      const targets = m.reply_to ? byRequest.get(m.reply_to) : batch;
      if (!targets?.length) continue;
      const bind = (task: Task, text: string, number?: number) => {
        task.progress = inProgress(text);
        task.reply = { id: m.id, number, excerpt: text.trim().slice(0, 180) || "View reply", done: m.done && !task.progress };
      };
      const parts = sections(m.text);
      // A natural-language prompt can be divided by Muse's explicit headings.
      // Keep its original steps, separating only the ones Muse labelled.
      if (targets.length === 1 && targets[0] === batch[0] && batch.length === 1 &&
          parts.length > 1 && parts.every((p, i) => p.number === i + 1)) {
        const original = targets[0];
        const group = groups.find(g => g[0] === original)!;
        const split = parts.map(p => makeTask(`${original.id}-${p.number}`, `Task ${p.number} · ${original.title}`));
        for (const step of original.steps) {
          const index = Number(label.exec(step.title)?.[1]) - 1;
          (split[index] ?? common()).steps.push(step);
        }
        group.splice(0, 1, ...split);
        batch.splice(0, 1, ...split);
      }
      if (targets.length === 1) bind(targets[0], m.text);
      else if (parts.length && parts.every(p => targets[p.number - 1])) {
        for (const p of parts) if (p.text.trim()) bind(targets[p.number - 1], p.text, p.number);
      } else {
        const open = targets.filter(t => !t.reply?.done);
        const latest = open[open.length - 1];
        if (latest && !latest.reply && open.slice(0, -1).every(t => t.progress)) {
          bind(latest, m.text);
          continue;
        }
        bind(open.length === 1 ? open[0] : common(), m.text);
        if (open.length > 1 && m.done) for (const task of open) task.sharedReply = true;
      }
    }
  }
  // The gateway can finish streaming a progress note while still running
  // the latest request. Preserve earlier acknowledgements independently.
  if (working) {
    const open = batch.filter(t => !t.reply?.done);
    for (const task of open) {
      task.current = !!task.progress || task.reply?.done === false || open.length === 1 ||
        task.steps.some(s => s.state === "running");
    }
    const latest = batch[batch.length - 1];
    if (latest && (batch.length === 1 || open.some(task => task.progress)) &&
        !latest.reply?.number && !latest.steps.some(s => s.state === "failed")) latest.current = true;
    if (!batch.length || (open.length > 1 && !open.some(t => t.current))) common().current = true;
  }
  return groups.reverse().flat();
}
