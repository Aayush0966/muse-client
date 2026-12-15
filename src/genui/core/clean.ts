// Copies untrusted JSON into plain data: no prototypes, no names that reach
// them, bounded size and depth. Every value from Muse, from a saved state or
// from a data source passes through here before anything reads it.
import { LIMITS } from "./types";

const BANNED = new Set(["__proto__", "constructor", "prototype"]);

export type Cap = { items: number; string: number; depth: number; budget: number };
export const CAPS: Cap = { items: LIMITS.items, string: LIMITS.string, depth: 12, budget: 20_000 };
/** For data that arrives from tools and may be big. */
export const BIG: Cap = { items: LIMITS.rows, string: 200_000, depth: 8, budget: 200_000 };

export function clean(value: unknown, cap: Cap = CAPS): unknown {
  const left = { n: cap.budget };
  return walk(value, cap, 0, left);
}

function walk(value: unknown, cap: Cap, depth: number, left: { n: number }): unknown {
  if (--left.n < 0) return undefined;
  switch (typeof value) {
    case "string":
      return value.length > cap.string ? value.slice(0, cap.string) : value;
    case "number":
      return Number.isFinite(value) ? value : null;
    case "boolean":
      return value;
    case "object": {
      if (value === null) return null;
      if (depth >= cap.depth) return undefined;
      if (Array.isArray(value)) return value.slice(0, cap.items).map((v) => walk(v, cap, depth + 1, left) ?? null);
      const out: Record<string, unknown> = Object.create(null);
      let n = 0;
      for (const key of Object.keys(value)) {
        if (BANNED.has(key) || key.length > 80) continue;
        if (++n > 200) break;
        const v = walk((value as Record<string, unknown>)[key], cap, depth + 1, left);
        if (v !== undefined) out[key] = v;
      }
      return out;
    }
    default:
      return undefined;
  }
}

/** A key a widget may use in its state. */
export const KEY = /^[A-Za-z_][A-Za-z0-9_]{0,39}$/;
export const safeKey = (key: unknown): key is string => typeof key === "string" && KEY.test(key) && !BANNED.has(key);

/** Names that look like secrets are never saved. */
export const SECRET = /pass(word|wd)?|secret|token|api[-_]?key|credential|auth/i;
