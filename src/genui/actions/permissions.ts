// Who may do what. Local interactions run at once; anything that touches the
// computer needs a real click (not a script's), a preview the user can read,
// and then the app's own approval, which this file cannot grant or skip.
import type { Action, Host, Reach } from "../core/types";
import { reach } from "./contracts";

/** The last time a person (not a script) clicked, typed or touched the page. */
let gesture = 0;
if (typeof document !== "undefined") {
  for (const type of ["pointerdown", "keydown", "click", "touchstart"]) {
    document.addEventListener(type, (event) => { if (event.isTrusted) gesture = Date.now(); }, { capture: true, passive: true });
  }
}

/** A real user gesture happened in the last second and a half. */
export const touched = () => Date.now() - gesture < 1_500;

/** These verbs act outside the widget, so a script driving the page must not
    trigger them. */
const NEEDS_TOUCH = new Set(["open", "copy", "ask", "tool", "app"]);

export function allowed(a: Action, host: Host): { ok: true } | { ok: false; why: string } {
  if (NEEDS_TOUCH.has(a.kind) && !touched()) return { ok: false, why: "Only a click can do that." };
  const r: Reach = reach(a);
  if (r !== "local" && !host.canAct) return { ok: false, why: "Open the chat this came from to run it." };
  if (a.kind === "ask" && !host.send) return { ok: false, why: "This view cannot message Muse." };
  return { ok: true };
}

/** Web links only, no credentials in them. */
export function webUrl(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  try {
    const u = new URL(raw.trim());
    if ((u.protocol !== "https:" && u.protocol !== "http:") || u.username || u.password) return null;
    return u.href;
  } catch {
    return null;
  }
}

/** What the user is shown before a privileged action. */
export function preview(a: Action): { title: string; lines: [string, string][]; risk: "low" | "medium" | "high" } {
  if (a.kind === "app" && a.app === "kill_process") {
    return { title: "Stop a process", lines: [["Process", `${a.name ?? "?"} (pid ${a.pid})`], ["Command", `kill ${a.pid}`]], risk: "high" };
  }
  const tool = String(a.tool);
  const lines: [string, string][] = [["Tool", tool]];
  for (const key of ["path", "repo", "cwd"]) if (typeof a[key] === "string") lines.push([key, String(a[key])]);
  if (Array.isArray(a.argv)) lines.push(["Command", (a.argv as string[]).join(" ")]);
  else if (typeof a.command === "string") lines.push(["Command", a.command]);
  if (typeof a.content === "string") lines.push(["Writes", `${a.content.length} characters`]);
  if (typeof a.old === "string") lines.push(["Replaces", a.old.slice(0, 200)], ["With", String(a.new ?? "").slice(0, 200)]);
  const risk = tool === "run_command" ? "high" : tool === "write_file" || tool === "edit_file" ? "medium" : "low";
  return { title: ({ read_file: "Read a file", list_dir: "List a folder", git_status: "Git status", git_diff: "Git diff", run_command: "Run a command", write_file: "Write a file", edit_file: "Edit a file" } as Record<string, string>)[tool] ?? tool, lines, risk };
}
