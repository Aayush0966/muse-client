// Widget state kept on this computer, in the app's own database (Rust:
// src-tauri/src/genui/persistence.rs). Each value belongs to one account, one
// conversation, one message and one block, and the backend decides the
// account, so one account's widgets can never be read from another's chat.
// Only plain values the widget's own controls set are saved, never secrets.
import { invoke } from "@tauri-apps/api/core";
import { clean } from "../core/clean";
import { LIMITS, type Host } from "../core/types";

/** Bump when the shape of a saved record changes, and add a step to `migrate`. */
export const SCHEMA = 1;

export type Saved = { s: number; data: Record<string, unknown>; at: number };

const loaded = new Map<string, Promise<Map<string, Saved>>>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();

const scopeOf = (host: Pick<Host, "account" | "session">) => host.session ?? "main";
const cacheKey = (host: Pick<Host, "account" | "session">) => `${host.account}|${scopeOf(host)}`;

/** Older records become current ones; ones from the future are ignored. */
function migrate(record: Saved): Saved | null {
  if (!record || typeof record !== "object" || typeof record.s !== "number") return null;
  if (record.s > SCHEMA) return null;
  // No older shapes yet. A step goes here when SCHEMA is raised:
  // if (record.s < 2) record = { ...record, s: 2, data: rename(record.data) };
  return record.data && typeof record.data === "object" ? record : null;
}

/** Everything saved for this conversation, fetched once. */
export function preload(host: Host): Promise<Map<string, Saved>> {
  const key = cacheKey(host);
  let ready = loaded.get(key);
  if (!ready) {
    ready = invoke<Record<string, Saved>>("genui_state_load", { account: host.account, scope: scopeOf(host) }).then(
      (rows) => {
        const map = new Map<string, Saved>();
        for (const [widget, row] of Object.entries(rows ?? {})) {
          const ok = migrate(row);
          if (ok) map.set(widget, { ...ok, data: clean(ok.data) as Record<string, unknown> });
        }
        return map;
      },
      () => new Map<string, Saved>(),
    );
    loaded.set(key, ready);
  }
  return ready;
}

export async function read(host: Host, widget: string): Promise<Record<string, unknown> | undefined> {
  return (await preload(host)).get(widget)?.data;
}

/** Save soon; a burst of changes is one write. */
export function write(host: Host, widget: string, data: Record<string, unknown>) {
  const key = `${cacheKey(host)}|${widget}`;
  clearTimeout(timers.get(key));
  const text = JSON.stringify(data);
  if (text.length > LIMITS.state) return;
  timers.set(
    key,
    setTimeout(() => {
      timers.delete(key);
      const record: Saved = { s: SCHEMA, data, at: Date.now() };
      void preload(host).then((map) => map.set(widget, record));
      void invoke("genui_state_save", { account: host.account, scope: scopeOf(host), widget, schema: SCHEMA, data: text }).catch(() => {});
    }, 700),
  );
}

export function remove(host: Host, widget: string) {
  clearTimeout(timers.get(`${cacheKey(host)}|${widget}`));
  void preload(host).then((map) => map.delete(widget));
  void invoke("genui_state_delete", { account: host.account, scope: scopeOf(host), widget }).catch(() => {});
}

/** Forget what was loaded for one conversation (it is read again on next use). */
export function forget(host: Pick<Host, "account" | "session">) {
  loaded.delete(cacheKey(host));
}
