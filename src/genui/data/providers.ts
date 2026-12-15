// Where a widget's data may come from. Four kinds exist:
//  - inline data Muse wrote into the block (not handled here: it is a prop);
//  - values computed locally (expressions, not handled here);
//  - trusted local application data: `system` (src-tauri/src/genui/metrics.rs);
//  - results of tools the app ran for this chat, by opaque reference.
// A fifth, `sim:`, makes up numbers for the playground and is refused anywhere
// else. Nothing else is a source: a name that is not listed is "unavailable".
import { invoke } from "@tauri-apps/api/core";
import { BIG, clean } from "../core/clean";
import type { DataResult, Host } from "../core/types";

export type Src =
  | { type: "system"; key: string }
  | { type: "ref"; key: string; id: string; account: string; session: string | null }
  | { type: "sim"; key: string; name: string };

const REF = /^[A-Za-z0-9_-]{1,40}$/;

/** What a `source` prop names, or null when it names nothing allowed. */
export function resolve(source: unknown, host: Host): Src | { error: string } | null {
  let text: string | null = null;
  if (typeof source === "string") text = source;
  else if (source && typeof source === "object") {
    const s = source as Record<string, unknown>;
    if (typeof s.ref === "string") text = `ref:${s.ref}`;
    else if (typeof s.source === "string") text = s.source;
  }
  if (!text) return null;
  if (text === "system" || text.startsWith("system.")) {
    // The playground shows made-up readings, labelled as such, unless told otherwise.
    if (host.mode === "playground" && host.simulate) return { type: "sim", key: "sim|system", name: "system" };
    return { type: "system", key: "system" };
  }
  if (text.startsWith("ref:")) {
    const id = text.slice(4);
    if (!REF.test(id)) return { error: "that data reference is not valid" };
    return { type: "ref", key: `ref|${host.account}|${host.session ?? "main"}|${id}`, id, account: host.account, session: host.session };
  }
  if (text.startsWith("sim:")) {
    if (host.mode !== "playground") return { error: "simulated data is only for the playground" };
    return { type: "sim", key: `sim|${text}`, name: text.slice(4) };
  }
  return { error: `"${text.slice(0, 40)}" is not a data source` };
}

export type Fetch = (src: Src, kinds: string[], host: Host) => Promise<DataResult>;

export const fetchSource: Fetch = async (src, kinds, host) => {
  const at = Date.now();
  try {
    if (src.type === "system") {
      const wanted = [...new Set(kinds.flatMap((k) => k.split(",")))].filter((k) => /^[a-z_]{2,20}$/.test(k)).slice(0, 14);
      const value = await invoke<Record<string, unknown>>("genui_metrics", { kinds: wanted });
      return { state: "live", value, at };
    }
    if (src.type === "ref") {
      const row = await invoke<{ kind: string; value: unknown; at: number }>("genui_ref", {
        account: src.account,
        session: src.session,
        id: src.id,
      });
      // The result of a tool is a snapshot from when it ran.
      return { state: "cached", value: clean(row.value, BIG), at: row.at || at };
    }
    const { simulate } = await import("./simulated");
    return { state: "simulated", value: simulate(src.name, kinds, host), at };
  } catch (e) {
    const reason = String(e);
    return { state: /unavailable|unsupported|not supported/i.test(reason) ? "unavailable" : "error", reason, at };
  }
};
