// Checks a prop against its spec. Muse's values are never trusted: each one is
// coerced to the declared type, clamped to its range, or replaced by the
// default, so a component only ever sees what it declared.
import { clean } from "./clean";
import { LIMITS, type PropSpec } from "./types";

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

export function coerce<T = unknown>(spec: PropSpec, value: unknown): T {
  const fallback = spec.d as T;
  if (value === undefined || value === null) return fallback;
  switch (spec.t) {
    case "str": {
      const text = typeof value === "string" ? value : typeof value === "number" || typeof value === "boolean" ? String(value) : undefined;
      return (text === undefined ? fallback : text.slice(0, spec.max ?? LIMITS.string)) as T;
    }
    case "num": {
      const n = typeof value === "number" ? value : typeof value === "string" && value.trim() !== "" ? Number(value) : NaN;
      if (!Number.isFinite(n)) return fallback;
      return Math.min(spec.max ?? Infinity, Math.max(spec.min ?? -Infinity, n)) as T;
    }
    case "bool":
      return (typeof value === "boolean" ? value : value === "true" ? true : value === "false" ? false : fallback) as T;
    case "enum":
      return (typeof value === "string" && spec.of?.includes(value) ? value : fallback) as T;
    case "arr":
      return (Array.isArray(value) ? (clean(value.slice(0, spec.max ?? LIMITS.items)) as unknown[]) : fallback) as T;
    case "obj":
      return (isObject(value) ? clean(value) : fallback) as T;
    case "any":
      return clean(value) as T;
    case "node":
    case "nodes":
      return fallback;
  }
}

// Short forms for writing prop specs.
export const str = (d = "", max?: number): PropSpec => ({ t: "str", d, max });
export const num = (d: number, min?: number, max?: number): PropSpec => ({ t: "num", d, min, max });
export const bool = (d = false): PropSpec => ({ t: "bool", d });
export const en = (of: readonly string[], d?: string): PropSpec => ({ t: "enum", of, d: d ?? of[0] });
export const arr = (d: unknown[] = [], max?: number): PropSpec => ({ t: "arr", d, max });
export const obj = (d: Record<string, unknown> = {}): PropSpec => ({ t: "obj", d });
export const any = (d?: unknown): PropSpec => ({ t: "any", d });
