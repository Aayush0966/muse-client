import type { IconName } from "./components/icons";

// Mirrors src-tauri/src/workflows/model.rs.
export type Input = { name: string; label: string; kind: "text" | "number" | "choice" | "secret"; default: string; required: boolean; options: string[]; hint: string };
export type Op = "is" | "is_not" | "contains" | "lacks" | "empty" | "not_empty" | "over" | "under";
export type Test = { left: string; op: Op; right: string };
export type Branch = Test & { label: string; next: string };
export type Choice = { label: string; when: string; next: string };
export type Target = { selector?: string; text?: string; tag?: string; role?: string; name?: string; test_id?: string; href?: string; near?: string };
export type Kind =
  | "open" | "click" | "type" | "select" | "key" | "wait" | "read" | "command"
  | "app_focus" | "app_key" | "app_type" | "app_check" | "app_pick"
  | "check" | "decide" | "write" | "approve" | "handoff" | "finish";
export type Step = {
  id: string;
  kind: Kind;
  title: string;
  save: string;
  next: string;
  on_error: "stop" | "skip";
  url?: string;
  target?: Target;
  ask?: boolean;
  text?: string;
  submit?: boolean;
  option?: string;
  key?: string;
  gone?: boolean;
  seconds?: number;
  argv?: string[];
  cwd?: string;
  until?: Test & { every: number; up_to: number };
  branches?: Branch[];
  question?: string;
  about?: string;
  options?: Choice[];
  prompt?: string;
  message?: string;
  detail?: string;
  signed_in?: boolean;
  until_text?: string;
  failed?: boolean;
  app?: string;
  mode?: string;
};
export type Workflow = {
  id: string;
  name: string;
  about: string;
  inputs: Input[];
  steps: Step[];
  version: number;
  made_by: string;
  note: string;
  updated_at: number;
};
export type Problem = { step: string | null; text: string };
export type Status = "running" | "waiting" | "done" | "failed" | "stopped" | "skipped";
export type RunLine = { id: string; workflow: string; name: string; by: string; status: Status; started: number; ended: number; message: string; inputs: Record<string, string>; steps: Status[] };
export type Listed = Workflow & { problems: Problem[]; last_run: RunLine | null };

// Mirrors src-tauri/src/workflows/engine.rs.
export type Visit = { step: string; title: string; kind: Kind; status: Status; started: number; ended: number; note: string; output: string; next: string };
export type Waiting = {
  kind: "approve" | "command" | "click" | "heal" | "choose" | "handoff" | "stuck" | "takeover";
  title: string;
  detail: string;
  approval: number | null;
  options: string[];
  was: Target | null;
  now: Target | null;
  score: number;
};
export type Run = {
  id: string;
  workflow: string;
  name: string;
  version: number;
  account: string;
  by: string;
  status: Status;
  started: number;
  ended: number;
  inputs: Record<string, string>;
  trail: Visit[];
  waiting: Waiting | null;
  message: string;
  tab: string | null;
  url: string;
  flow: Workflow;
};
export type Taping = { on: boolean; account: string; tab: string; title: string; steps: Step[]; selected: boolean };

export const END = "end";
export const isOver = (status: Status) => status === "done" || status === "failed" || status === "stopped";

/** Every kind of step: its name, its picture, and what it is for. */
export const KINDS: Record<Kind, { name: string; icon: IconName; what: string }> = {
  open: { name: "Open a page", icon: "globe", what: "Goes to an address in a page of its own" },
  click: { name: "Click", icon: "pointer", what: "Presses a button or a link" },
  type: { name: "Fill in", icon: "cursor", what: "Types into a field" },
  select: { name: "Choose from a list", icon: "list", what: "Picks one entry of a menu" },
  key: { name: "Press a key", icon: "key", what: "Enter, Escape, Tab…" },
  wait: { name: "Wait for the page", icon: "clock", what: "Until the page shows something" },
  read: { name: "Read the page", icon: "skills", what: "Keeps what the page says" },
  app_focus: { name: "Focus an app", icon: "workspace", what: "Brings a desktop app window to the front" },
  app_key: { name: "Press a key in an app", icon: "key", what: "Ctrl+K, Enter, Escape… in a desktop app" },
  app_type: { name: "Type in an app", icon: "cursor", what: "Types into a desktop app, keyboard only" },
  app_check: { name: "Screenshot an app", icon: "search", what: "Reads the app window and keeps yes or no" },
  app_pick: { name: "Pick from an app list", icon: "check", what: "Finds the exact row on screen and picks it" },
  command: { name: "Run a command", icon: "terminal", what: "Runs a program and keeps what it prints" },
  check: { name: "Check a value", icon: "fork", what: "Goes one way or another by a rule" },
  decide: { name: "Muse decides", icon: "now", what: "Muse reads and picks one of your options" },
  write: { name: "Muse writes", icon: "pen", what: "A summary, notes, a reply" },
  approve: { name: "Ask me first", icon: "hand", what: "Nothing goes on until you say yes" },
  handoff: { name: "Hand over to me", icon: "person", what: "You sign in or do something, then it goes on" },
  finish: { name: "Finish", icon: "flag", what: "Ends here and says how it went" },
};

export const OPS: Record<Op, string> = {
  is: "is",
  is_not: "is not",
  contains: "contains",
  lacks: "does not contain",
  empty: "is empty",
  not_empty: "is not empty",
  over: "is more than",
  under: "is less than",
};

const short = (text: string, most: number) => (text.length > most ? `${text.slice(0, most - 1)}…` : text);

/** As `title` in engine.rs. */
export function stepTitle(step: Step): string {
  if (step.title.trim()) return step.title;
  const on = short(step.target?.text || step.target?.selector || "something", 40);
  switch (step.kind) {
    case "open": return step.url ? `Open ${short(step.url.split("://").pop()!, 40)}` : KINDS.open.name;
    case "click": return `Click ${on}`;
    case "type": return `Fill in ${on}`;
    case "select": return `Choose ${short(step.option || "an entry", 24)} in ${on}`;
    case "key": return `Press ${step.key || "a key"}`;
    case "wait": return `Wait until ${short(step.text || step.url || "it", 32)} ${step.gone ? "is gone" : "shows"}`;
    case "read": return step.target?.text ? `Read ${on}` : step.target?.selector ? "Read part of the page" : KINDS.read.name;
    case "app_focus": return `Focus ${step.app || "an app"}`;
    case "app_key": return `Press ${step.key || "a key"} in ${step.app || "an app"}`;
    case "app_type": return `Type in ${step.app || "an app"}`;
    case "app_check": return `Screenshot ${step.app || "an app"}: shows ${short(step.text || "it", 32)}?`;
    case "app_pick": return `Pick ${short(step.text || "an entry", 32)} in ${step.app || "an app"}`;
    case "command": return step.argv?.length ? `Run ${short(step.argv.join(" "), 40)}` : KINDS.command.name;
    case "decide": return short(step.question || KINDS.decide.name, 60);
    case "write": return short(step.prompt || KINDS.write.name, 60);
    case "approve": return short(step.message || KINDS.approve.name, 60);
    case "handoff": return short(step.message || KINDS.handoff.name, 60);
    case "finish": return step.failed ? "Stop here" : "Done";
    default: return KINDS[step.kind].name;
  }
}

/** The names a step may use: inputs, and what steps above it keep. */
export function namesFor(flow: Workflow, step?: Step): { name: string; from: string }[] {
  const at = step ? flow.steps.findIndex((s) => s.id === step.id) : flow.steps.length;
  return [
    ...flow.inputs.filter((i) => i.name).map((i) => ({ name: i.name, from: i.label || i.name })),
    ...flow.steps.slice(0, at).filter((s) => s.save).map((s) => ({ name: s.save, from: stepTitle(s) })),
    { name: "today", from: "Today's date" },
  ];
}

export function when(at: number): string {
  if (!at) return "";
  const date = new Date(at);
  const time = date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const midnight = new Date().setHours(0, 0, 0, 0);
  if (at >= midnight) return `today ${time}`;
  if (at >= midnight - 86_400_000) return `yesterday ${time}`;
  return `${date.toLocaleDateString([], { day: "numeric", month: "short" })} ${time}`;
}

export function took(from: number, to: number): string {
  const seconds = Math.max(0, Math.round((to - from) / 1000));
  if (seconds < 1) return "under a second";
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes} min ${seconds % 60} s` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export const RUN_WORDS: Record<Status, string> = { running: "Running", waiting: "Needs you", done: "Done", failed: "Did not finish", stopped: "Stopped", skipped: "Skipped" };

// ------------------------------------------------------------- the path ----

/** Where one step is drawn: its column and row, and the point itself. */
export type Spot = { id: string; col: number; row: number; x: number; y: number; line: number; step: Step | null };
export type Way = { from: string; to: string; label: string; d: string; lx: number; ly: number };
export type Path = { spots: Spot[]; ways: Way[]; at: Map<string, Spot>; width: number; height: number };

export const COL = 198;
export const ROW = 166;
export const BEAD = 56;
const LAST = "·end";

type Link = { to: string; label: string };

function links(flow: Workflow, i: number): Link[] {
  const step = flow.steps[i];
  if (step.kind === "finish") return [];
  const go = (next: string) => (next === END ? LAST : next === "" ? (flow.steps[i + 1]?.id ?? LAST) : flow.steps.some((s) => s.id === next) ? next : LAST);
  if (step.kind === "decide") return (step.options ?? []).map((o) => ({ to: go(o.next || step.next), label: o.label }));
  const own = { to: go(step.next), label: "" };
  return [own, ...(step.branches ?? []).map((b) => ({ to: go(b.next), label: b.label || OPS[b.op] }))];
}

/** The path drawn as large as this room allows: a long one winds down it. */
export function layIn(flow: Workflow, width: number, height: number): Path {
  let best = layOut(flow);
  if (width <= 0 || height <= 0) return best;
  const fits = (p: Path) => Math.min(1, width / p.width, height / p.height);
  for (let per = Math.round(best.width / COL) - 1; per >= 3; per--) {
    const p = layOut(flow, per);
    if (fits(p) > fits(best) * 1.04) best = p;
  }
  return best;
}

/** Lay the steps out from left to right: the usual way straight ahead, every
    branch in the nearest free row, so the drawing is the workflow itself.
    After `per` columns it turns round and comes back below. */
export function layOut(flow: Workflow, per = Infinity): Path {
  const out = new Map<string, Link[]>(flow.steps.map((s, i) => [s.id, links(flow, i)]));
  out.set(LAST, []);
  // Loops go backwards; leave them out when counting columns.
  const back = new Set<string>();
  const state = new Map<string, 1 | 2>();
  const order: string[] = [];
  const walk = (id: string) => {
    state.set(id, 1);
    for (const { to } of out.get(id)!) {
      if (state.get(to) === 1) back.add(`${id}>${to}`);
      else if (!state.has(to)) walk(to);
    }
    state.set(id, 2);
    order.unshift(id);
  };
  const roots: string[] = [];
  for (const s of flow.steps) {
    if (!state.has(s.id)) {
      roots.push(s.id);
      const before = order.length;
      walk(s.id);
      // A part nothing leads to comes after what is reached.
      if (roots.length > 1) order.push(...order.splice(0, order.length - before));
    }
  }
  const col = new Map<string, number>();
  for (const id of order) {
    if (!col.has(id)) col.set(id, 0);
    for (const { to } of out.get(id)!) if (!back.has(`${id}>${to}`)) col.set(to, Math.max(col.get(to) ?? 0, col.get(id)! + 1));
  }

  const row = new Map<string, number>();
  /** Taken columns in each row, as [from, to]. */
  const taken = new Map<number, [number, number][]>();
  const free = (r: number, a: number, b: number) => !(taken.get(r) ?? []).some(([x, y]) => a <= y && b >= x);
  const take = (r: number, a: number, b: number) => void taken.set(r, [...(taken.get(r) ?? []), [a, b]]);
  const place = (start: string, wanted: number[], from: number) => {
    // The straight line from here: always the first way on.
    const line = [start];
    for (;;) {
      const next = out.get(line[line.length - 1])!.find((l) => !back.has(`${line[line.length - 1]}>${l.to}`));
      if (!next || row.has(next.to) || line.includes(next.to)) break;
      line.push(next.to);
    }
    const last = line[line.length - 1];
    // Up to where it meets another row again.
    const joins = out.get(last)!.map((l) => col.get(l.to)!);
    const until = Math.max(col.get(last)!, Math.min(...joins, Infinity) === Infinity ? 0 : Math.min(...joins) - 1);
    const r = wanted.find((r) => free(r, from, until)) ?? wanted[wanted.length - 1];
    take(r, from, until);
    for (const id of line) row.set(id, r);
    for (const id of line) {
      for (const { to } of out.get(id)!) {
        if (!row.has(to)) place(to, Array.from({ length: 24 }, (_, k) => r + (k % 2 ? -1 : 1) * (Math.floor(k / 2) + 1)), col.get(id)! + 1);
      }
    }
  };
  for (const [i, id] of roots.entries()) if (!row.has(id)) place(id, i === 0 ? [0] : Array.from({ length: 24 }, (_, k) => k + 1), col.get(id)!);

  // Each line of the winding path is as high as the rows it uses.
  const cols = Math.max(...col.values()) + 1;
  const lines = Math.max(1, Math.ceil(cols / per));
  const wide = Math.min(cols, per);
  const side = lines > 1 ? 70 : 0;
  const band = Array.from({ length: lines }, () => [Infinity, -Infinity]);
  const lineOf = (id: string) => Math.floor(col.get(id)! / per);
  for (const [id, r] of row) band[lineOf(id)] = [Math.min(band[lineOf(id)][0], r), Math.max(band[lineOf(id)][1], r)];
  const tops = [0];
  for (const [low, high] of band) tops.push(tops[tops.length - 1] + (high - low + 1) * ROW);
  const spots: Spot[] = [...row].map(([id, r]) => {
    const line = lineOf(id);
    const c = col.get(id)! - (line ? line * per : 0);
    return {
      id, col: col.get(id)!, row: r, line,
      x: side + ((line % 2 ? wide - 1 - c : c) + 0.5) * COL,
      y: tops[line] + (r - band[line][0]) * ROW + 62,
      step: flow.steps.find((s) => s.id === id) ?? null,
    };
  });
  const at = new Map(spots.map((s) => [s.id, s]));
  const ways: Way[] = [];
  for (const [id, all] of out) {
    if (!at.has(id)) continue;
    const seen = new Map<string, Way>();
    for (const { to, label } of all) {
      const twin = seen.get(to);
      if (twin) {
        twin.label = [twin.label, label].filter(Boolean).join(" or ");
        continue;
      }
      const way = { from: id, to, label, ...draw(at.get(id)!, at.get(to)!, spots) };
      seen.set(to, way);
      ways.push(way);
    }
  }
  return { spots, ways, at, width: wide * COL + 2 * side, height: tops[lines] };
}

/** A line from bead to bead, and the place for its label. */
function draw(a: Spot, b: Spot, spots: Spot[]): { d: string; lx: number; ly: number } {
  const [x1, y1, x2, y2] = [a.x, a.y, b.x, b.y];
  /** Which way this line of the path runs. */
  const on = a.line % 2 ? -1 : 1;
  if (a.line !== b.line) {
    // Round the bend, or across to a line further on.
    const bend = b.col === a.col + 1 && b.line === a.line + 1;
    if (bend) return { d: `M${x1} ${y1} C${x1 + on * 150} ${y1} ${x2 + on * 150} ${y2} ${x2} ${y2}`, lx: x1 + on * 108, ly: (y1 + y2) / 2 };
    const mid = (y1 + y2) / 2;
    return { d: `M${x1} ${y1} C${x1 + on * 120} ${mid} ${x2 + (b.line % 2 ? 120 : -120)} ${mid} ${x2} ${y2}`, lx: x1 + (x2 - x1) * 0.18 + on * 40, ly: y1 + (y2 - y1) * 0.24 };
  }
  if (b.col <= a.col) {
    const high = Math.min(y1, y2) - 90;
    return { d: `M${x1} ${y1} C${x1 + on * 70} ${high} ${x2 - on * 70} ${high} ${x2} ${y2}`, lx: (x1 + x2) / 2, ly: high + 23 };
  }
  const across = (r: number) => spots.some((s) => s.row === r && s.line === a.line && s.col > a.col && s.col < b.col);
  if (a.row === b.row) {
    if (!across(a.row)) return { d: `M${x1} ${y1} C${x1 + (x2 - x1) * 0.35} ${y1 + 9} ${x1 + (x2 - x1) * 0.65} ${y1 - 9} ${x2} ${y2}`, lx: (x1 + x2) / 2, ly: y1 };
    const high = y1 - 76;
    return { d: `M${x1} ${y1} C${x1 + on * 90} ${high} ${x2 - on * 90} ${high} ${x2} ${y2}`, lx: (x1 + x2) / 2, ly: y1 - 57 };
  }
  const turn = (sx: number) => `C${sx + on * COL * 0.72} ${y1} ${sx + on * COL * 0.28} ${y2} ${sx + on * COL} ${y2}`;
  // A branch goes to its own row at once; one that comes back turns late.
  if (across(b.row)) return { d: `M${x1} ${y1} L${x2 - on * COL} ${y1} ${turn(x2 - on * COL)}`, lx: x1 + (on * COL) / 2, ly: y1 };
  return { d: `M${x1} ${y1} ${turn(x1)} L${x2} ${y2}`, lx: x1 + on * COL * 0.5, ly: y1 + (y2 - y1) * (Math.abs(b.row - a.row) > 1 ? 0.72 : 0.5) };
}
