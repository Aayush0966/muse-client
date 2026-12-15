// Runs the actions of an event. Local ones (state, copy, links, asking Muse)
// run now. Ones that reach the computer never run from here directly: they
// open a preview the user reads and confirms with a real click, then go to
// the Rust side, which asks the app's own approval and reports what really
// happened. Success is only ever shown after the backend says so.
import { invoke } from "@tauri-apps/api/core";
import { clean } from "../core/clean";
import type { Action, Node, Scope } from "../core/types";
import { evaluate, fill, show } from "../expressions/evaluator";
import { button, copyText, h } from "../render/dom";
import type { Widget } from "../render/widget";
import { reach } from "./contracts";
import { allowed, preview, webUrl } from "./permissions";

const text = (v: unknown) => show(v);

/** Fill `{{ }}` in every string of a value, a few levels deep. */
function inject(value: unknown, scope: Scope, depth = 0): unknown {
  if (typeof value === "string") return fill(value, scope);
  if (depth > 5 || !value || typeof value !== "object") return value;
  if (Array.isArray(value)) return value.slice(0, 100).map((v) => inject(v, scope, depth + 1));
  const out: Record<string, unknown> = Object.create(null);
  for (const key of Object.keys(value)) out[key] = inject((value as Record<string, unknown>)[key], scope, depth + 1);
  return out;
}

/** What goes to Muse when the user asks about a widget or submits a form:
    the text, plus exactly the values named, kept short. */
export function question(w: Widget, a: Action, scope: Scope): string {
  let out = text(fill(String(a.text ?? ""), scope)).slice(0, 1000);
  const keys = (a.include as string[] | undefined) ?? [];
  const values: Record<string, unknown> = {};
  for (const key of keys) if (w.store.has(key)) values[key] = w.store.get(key);
  if (a.values && scope.has("values")) Object.assign(values, scope.get("values") as object);
  if (Object.keys(values).length) out += `\n\n${JSON.stringify(values).slice(0, 1200)}`;
  return out;
}

export function run(w: Widget, list: Action[], scope: Scope, from: Node, _extra?: Record<string, unknown>) {
  // After the current update settles, so an effect that emits never tracks what the action reads.
  queueMicrotask(() => {
    void (async () => {
      for (const a of list) {
        const ok = await one(w, a, scope, from);
        if (!ok) return;
      }
    })();
  });
}

async function one(w: Widget, a: Action, scope: Scope, from: Node): Promise<boolean> {
  const check = allowed(a, w.host);
  if (!check.ok) {
    w.host.notice?.(check.why);
    return false;
  }
  switch (a.kind) {
    case "set":
      w.store.set(String(a.key), typeof a.to === "string" ? fill(a.to, scope) : a.to);
      return true;
    case "toggle":
      w.store.set(String(a.key), !w.store.get(String(a.key)));
      return true;
    case "reset":
      if (a.key) w.store.reset(String(a.key));
      else w.reset();
      return true;
    case "add": {
      const key = String(a.key);
      const list = Array.isArray(w.store.get(key)) ? (w.store.get(key) as unknown[]) : [];
      if (list.length >= Number(a.max ?? 200)) return false;
      w.store.set(key, [...list, clean(inject(a.item, scope))]);
      return true;
    }
    case "remove": {
      const key = String(a.key);
      const list = Array.isArray(w.store.get(key)) ? (w.store.get(key) as unknown[]) : [];
      const at = typeof a.at === "string" ? evaluate(a.at, scope) : a.at;
      if (typeof at !== "number") return false;
      w.store.set(key, list.filter((_, i) => i !== Math.trunc(at)));
      return true;
    }
    case "copy":
      return copyText(text(fill(String(a.text ?? ""), scope)));
    case "open": {
      const url = webUrl(fill(String(a.url ?? ""), scope));
      if (!url) {
        w.host.notice?.("That is not a web link.");
        return false;
      }
      w.host.open(url);
      return true;
    }
    case "refresh":
      w.refresh();
      return true;
    case "ask": {
      const body = question(w, a, scope);
      if (!body.trim()) return false;
      return confirmAsk(w, body);
    }
    case "tool":
    case "app":
      return privileged(w, a, from);
    default:
      return false;
  }
}

/** Sending to Muse speaks as the user, so it is shown first. */
function confirmAsk(w: Widget, body: string): Promise<boolean> {
  return new Promise((done) => {
    const panel = w.panel();
    panel.replaceChildren();
    panel.append(
      h("p", "gu-panel-title", "Send this to Muse?"),
      h("pre", "gu-panel-pre", body),
      row(
        button("Send", "gu-primary", async (event) => {
          if (!event.isTrusted) return;
          panel.replaceChildren(h("p", "gu-panel-note", "Sending…"));
          const sent = (await w.host.send?.(body, w.host.message || null)) ?? false;
          panel.replaceChildren(h("p", "gu-panel-note", sent ? "Sent." : "Could not send."));
          setTimeout(() => w.closePanel(), 1500);
          done(sent);
        }),
        button("Cancel", "", () => {
          w.closePanel();
          done(false);
        }),
      ),
    );
    w.openPanel();
  });
}

const row = (...kids: HTMLElement[]) => {
  const r = h("div", "gu-panel-row");
  r.append(...kids);
  return r;
};

/** Preview, confirm, then hand to the app. */
function privileged(w: Widget, a: Action, _from: Node): Promise<boolean> {
  const info = preview(a);
  const level = reach(a);
  return new Promise((done) => {
    const panel = w.panel();
    panel.replaceChildren();
    const list = h("dl", "gu-panel-list");
    for (const [k, v] of info.lines) list.append(h("dt", "", k), h("dd", "", v));
    const status = h("p", "gu-panel-note", level === "read" ? "Reads only. The app may still ask you." : "The app will ask you to approve this in the chat before anything runs.");
    status.setAttribute("role", "status");
    const out = h("pre", "gu-panel-pre");
    out.hidden = true;
    const go = button("Request", `gu-primary${info.risk === "high" ? " gu-danger" : ""}`, async (event) => {
      if (!event.isTrusted) return;
      go.disabled = true;
      cancel.textContent = "Close";
      status.textContent = "Waiting for the app… approve it in the chat if it asks.";
      w.store.setEphemeral("$action", { status: "pending", title: info.title });
      try {
        const result = await invoke<{ ok: boolean; text: string }>("genui_action", { session: w.host.session, action: a });
        // Only now is it known.
        status.textContent = result.ok ? "Done." : "Failed.";
        status.className = `gu-panel-note ${result.ok ? "gu-ok" : "gu-bad"}`;
        out.textContent = result.text.slice(0, 6000);
        out.hidden = !result.text;
        w.store.setEphemeral("$action", { status: result.ok ? "done" : "failed", title: info.title, output: result.text.slice(0, 800) });
        done(result.ok);
      } catch (e) {
        status.textContent = `Not done: ${String(e)}`;
        status.className = "gu-panel-note gu-bad";
        w.store.setEphemeral("$action", { status: "failed", title: info.title, output: String(e).slice(0, 400) });
        go.disabled = false;
        done(false);
      }
    });
    const cancel = button("Cancel", "", () => {
      w.closePanel();
      done(false);
    });
    panel.append(h("p", "gu-panel-title", info.title), h("span", `gu-risk gu-risk-${info.risk}`, info.risk === "high" ? "Can change your computer" : info.risk === "medium" ? "Changes files" : "Read only"), list, status, out, row(go, cancel));
    w.openPanel();
  });
}
