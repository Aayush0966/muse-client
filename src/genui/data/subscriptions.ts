// One poll per source, however many widgets read it, and only while at least
// one of them is on screen in a visible page. A widget that scrolls away or a
// window that hides stops the loop; coming back starts it with the cached
// result already shown.
import type { DataResult, Host } from "../core/types";
import { keep, last } from "./cache";
import { fetchSource, resolve, type Src } from "./providers";

export interface Sub {
  kind?: string;
  /** Milliseconds between refreshes; 0 fetches once. */
  every: number;
  active: () => boolean;
  cb: (r: DataResult) => void;
}

interface Entry {
  src: Src;
  host: Host;
  subs: Set<Sub>;
  timer?: ReturnType<typeof setTimeout>;
  busy: boolean;
  fetchedAt: number;
  good?: DataResult;
  once: boolean;
}

const entries = new Map<string, Entry>();
const FLOOR = 1_000;
const CEIL = 60_000;

function deliver(entry: Entry, result: DataResult) {
  // After one good result, a failure keeps the old numbers, marked stale.
  const shown: DataResult =
    (result.state === "error" || result.state === "unavailable") && entry.good && result.state === "error"
      ? { state: "stale", value: entry.good.value, reason: result.reason, at: entry.good.at }
      : result;
  if (result.state === "live" || result.state === "cached" || result.state === "simulated") entry.good = result;
  keep(entry.src.key, shown);
  for (const sub of entry.subs) sub.cb(shown);
}

async function tick(entry: Entry, force = false) {
  clearTimeout(entry.timer);
  entry.timer = undefined;
  const active = [...entry.subs].filter((s) => s.active());
  if (!active.length || entry.busy) return;
  // Not fetched again if a neighbour just did.
  if (!force && Date.now() - entry.fetchedAt < 400) return schedule(entry, active);
  entry.busy = true;
  const kinds = [...new Set(active.map((s) => s.kind).filter((k): k is string => !!k))];
  const result = await fetchSource(entry.src, kinds, entry.host);
  entry.busy = false;
  entry.fetchedAt = Date.now();
  if (!entries.has(entry.src.key)) return;
  deliver(entry, result);
  entry.once = true;
  schedule(entry, [...entry.subs].filter((s) => s.active()));
}

function schedule(entry: Entry, active: Sub[]) {
  clearTimeout(entry.timer);
  const every = Math.min(...active.map((s) => s.every || Infinity));
  if (!active.length || !Number.isFinite(every)) return;
  entry.timer = setTimeout(() => void tick(entry), Math.min(CEIL, Math.max(FLOOR, every)));
}

export interface Handle {
  stop(): void;
  /** Visibility changed: start or pause. */
  poke(): void;
  /** Fetch now. */
  refresh(): void;
}

/** Follow `source`. Returns null (and calls back once with why) when the
    source is not one a widget may read. */
export function subscribe(source: unknown, host: Host, sub: Sub): Handle | null {
  const src = resolve(source, host);
  if (!src || "error" in src) {
    sub.cb({ state: "unavailable", reason: src ? src.error : "no data source", at: Date.now() });
    return null;
  }
  let entry = entries.get(src.key);
  if (!entry) {
    entry = { src, host, subs: new Set(), busy: false, fetchedAt: 0, once: false };
    entries.set(src.key, entry);
  }
  entry.subs.add(sub);
  const cached = last(src.key);
  if (cached) sub.cb(cached.state === "live" ? { ...cached, state: "cached" } : cached);
  else sub.cb({ state: "loading", at: Date.now() });
  const owner = entry;
  void tick(owner, true);
  return {
    stop() {
      owner.subs.delete(sub);
      if (!owner.subs.size) {
        clearTimeout(owner.timer);
        entries.delete(owner.src.key);
      }
    },
    poke() {
      if (owner.timer === undefined && !owner.busy) void tick(owner);
    },
    refresh() {
      void tick(owner, true);
    },
  };
}
