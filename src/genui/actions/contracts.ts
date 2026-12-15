// What a button or control may ask for. Every action is one object with one
// verb. This file is the allowlist: a verb or tool not listed here is dropped
// when the block is read, so it can never be run. The Rust side checks the
// same list again (src-tauri/src/genui/actions.rs) before anything privileged.
import { safeKey } from "../core/clean";
import type { Action, Reach } from "../core/types";

export const MOST_ACTIONS = 8;

/** Tools of the app's computer access a widget may request. */
export const TOOLS = {
  read_file: { reach: "read", args: { path: "str", offset: "num" } },
  list_dir: { reach: "read", args: { path: "str", offset: "num" } },
  git_status: { reach: "read", args: { repo: "str" } },
  git_diff: { reach: "read", args: { repo: "str", path: "str", staged: "bool" } },
  run_command: { reach: "privileged", args: { argv: "strs", command: "str", cwd: "str", timeout_secs: "num" } },
  write_file: { reach: "privileged", args: { path: "str", content: "str" } },
  edit_file: { reach: "privileged", args: { path: "str", old: "str", new: "str", all: "bool" } },
} as const;

/** Named actions the app itself performs, each with fixed arguments. */
export const APP_ACTIONS = {
  kill_process: { reach: "privileged", title: "Stop a process", args: { pid: "num", name: "str" } },
} as const;

type ArgKind = "str" | "num" | "bool" | "strs";

function arg(value: unknown, kind: ArgKind): unknown {
  switch (kind) {
    case "str": return typeof value === "string" ? value.slice(0, 100_000) : undefined;
    case "num": return typeof value === "number" && Number.isFinite(value) ? value : undefined;
    case "bool": return typeof value === "boolean" ? value : undefined;
    case "strs": return Array.isArray(value) && value.length <= 40 && value.every((v) => typeof v === "string" && v.length <= 400) ? value : undefined;
  }
}

const text = (v: unknown, max = 2000) => (typeof v === "string" ? v.slice(0, max) : undefined);

/** One action from raw JSON, or a reason it is refused. */
export function action(raw: unknown): Action | string {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return "an action must be an object";
  const o = raw as Record<string, unknown>;
  if (typeof o.set === "string") return safeKey(o.set.split(".")[0]) ? { kind: "set", key: o.set, to: o.to ?? null } : "bad state key";
  if (typeof o.toggle === "string") return safeKey(o.toggle) ? { kind: "toggle", key: o.toggle } : "bad state key";
  if ("reset" in o) return { kind: "reset", key: typeof o.reset === "string" && safeKey(o.reset) ? o.reset : undefined };
  if (typeof o.add === "string") return safeKey(o.add) ? { kind: "add", key: o.add, item: o.item ?? null, max: 200 } : "bad state key";
  if (typeof o.remove === "string") return safeKey(o.remove) ? { kind: "remove", key: o.remove, at: o.at ?? null } : "bad state key";
  if (typeof o.copy === "string") return { kind: "copy", text: text(o.copy, 20_000) };
  if (typeof o.open === "string") return { kind: "open", url: text(o.open, 2000) };
  if ("refresh" in o) return { kind: "refresh" };
  if (typeof o.ask === "string") {
    const include = Array.isArray(o.include) ? o.include.filter((k): k is string => typeof k === "string" && safeKey(k)).slice(0, 12) : [];
    return { kind: "ask", text: text(o.ask, 1000), include, values: o.values === true };
  }
  if (typeof o.tool === "string") {
    const spec = (TOOLS as Record<string, { reach: Reach; args: Record<string, ArgKind> }>)[o.tool];
    if (!Object.prototype.hasOwnProperty.call(TOOLS, o.tool) || !spec) return `"${o.tool.slice(0, 30)}" is not a tool a widget may ask for`;
    const out: Action = { kind: "tool", tool: o.tool };
    for (const [name, kind] of Object.entries(spec.args)) {
      const v = arg(o[name], kind);
      if (v !== undefined) out[name] = v;
    }
    if (o.tool === "run_command" && !out.argv && !out.command) return "run_command needs argv or command";
    return out;
  }
  if (typeof o.app === "string") {
    const spec = (APP_ACTIONS as Record<string, { args: Record<string, ArgKind> }>)[o.app];
    if (!Object.prototype.hasOwnProperty.call(APP_ACTIONS, o.app) || !spec) return `"${o.app.slice(0, 30)}" is not an app action`;
    const out: Action = { kind: "app", app: o.app };
    for (const [name, kind] of Object.entries(spec.args)) {
      const v = arg(o[name], kind);
      if (v !== undefined) out[name] = v;
    }
    if (o.app === "kill_process" && !(typeof out.pid === "number" && out.pid > 1 && Number.isInteger(out.pid))) return "kill_process needs a pid";
    return out;
  }
  return "unknown action";
}

/** A list of actions, the valid ones, and why others were dropped. */
export function actions(raw: unknown, issues: string[], where: string): Action[] {
  const list = Array.isArray(raw) ? raw : raw === undefined || raw === null ? [] : [raw];
  const out: Action[] = [];
  for (const item of list.slice(0, MOST_ACTIONS)) {
    const a = action(item);
    if (typeof a === "string") issues.push(`${where}: ${a}`);
    else out.push(a);
  }
  return out;
}

/** How far an action reaches. */
export function reach(a: Action): Reach {
  if (a.kind === "tool") return (TOOLS as Record<string, { reach: Reach }>)[a.tool as string]?.reach ?? "privileged";
  if (a.kind === "app") return "privileged";
  return "local";
}
