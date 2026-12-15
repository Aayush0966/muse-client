// Walks an expression tree (parser.ts). The tree is the only program there is:
// names resolve through the given Scope (the widget's own state and `each`
// variables), never through window or the page. Property access is limited to
// own keys of plain data and refuses the names that reach prototypes.
import { LIMITS, type Scope } from "../core/types";
import { CONSTANTS, FUNCTIONS, toNumber } from "./operations";
import { parse, template, type Expr, type Part } from "./parser";

const BANNED = new Set(["__proto__", "constructor", "prototype", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__"]);

class Budget {
  steps = 0;
  tick() {
    if (++this.steps > LIMITS.steps) throw new Error("expression too slow");
  }
}

function own(object: unknown, key: string | number): unknown {
  if (object === null || object === undefined) return undefined;
  if (typeof object === "string") return key === "length" ? object.length : typeof key === "number" ? object[key] : undefined;
  if (typeof object !== "object") return undefined;
  if (typeof key === "string" && BANNED.has(key)) return undefined;
  if (Array.isArray(object)) return key === "length" ? object.length : typeof key === "number" ? object[key] : undefined;
  return Object.prototype.hasOwnProperty.call(object, key) ? (object as Record<string, unknown>)[key] : undefined;
}

function walk(e: Expr, scope: Scope, budget: Budget): unknown {
  budget.tick();
  switch (e.t) {
    case "num":
    case "str":
    case "lit":
      return e.v;
    case "id": {
      if (scope.has(e.name)) return scope.get(e.name);
      return e.name in CONSTANTS ? CONSTANTS[e.name] : undefined;
    }
    case "arr":
      return e.items.map((i) => walk(i, scope, budget));
    case "member":
      return own(walk(e.o, scope, budget), e.k);
    case "index": {
      const key = walk(e.i, scope, budget);
      return own(walk(e.o, scope, budget), typeof key === "number" ? Math.trunc(key) : String(key));
    }
    case "call": {
      const fn = Object.prototype.hasOwnProperty.call(FUNCTIONS, e.name) ? FUNCTIONS[e.name] : undefined;
      if (!fn) throw new Error(`unknown function ${e.name}`);
      return fn(e.args.map((a) => walk(a, scope, budget)));
    }
    case "un": {
      const v = walk(e.a, scope, budget);
      return e.op === "!" ? !v : e.op === "-" ? -toNumber(v) : toNumber(v);
    }
    case "cond":
      return walk(e.c, scope, budget) ? walk(e.a, scope, budget) : walk(e.b, scope, budget);
    case "bin": {
      // Short-circuit forms first: the right side may be an error.
      if (e.op === "&&") { const l = walk(e.l, scope, budget); return l ? walk(e.r, scope, budget) : l; }
      if (e.op === "||") { const l = walk(e.l, scope, budget); return l ? l : walk(e.r, scope, budget); }
      if (e.op === "??") { const l = walk(e.l, scope, budget); return l ?? walk(e.r, scope, budget); }
      const l = walk(e.l, scope, budget);
      const r = walk(e.r, scope, budget);
      switch (e.op) {
        case "+": return typeof l === "string" || typeof r === "string" ? `${l ?? ""}${r ?? ""}`.slice(0, 2000) : toNumber(l) + toNumber(r);
        case "-": return toNumber(l) - toNumber(r);
        case "*": return toNumber(l) * toNumber(r);
        case "/": return toNumber(l) / toNumber(r);
        case "%": return toNumber(l) % toNumber(r);
        case "**": return Math.abs(toNumber(r)) > 400 ? NaN : toNumber(l) ** toNumber(r);
        case "==": case "===": return l === r || (typeof l === "number" && typeof r === "string" && l === toNumber(r));
        case "!=": case "!==": return !(l === r || (typeof l === "number" && typeof r === "string" && l === toNumber(r)));
        case "<": return typeof l === "string" && typeof r === "string" ? l < r : toNumber(l) < toNumber(r);
        case ">": return typeof l === "string" && typeof r === "string" ? l > r : toNumber(l) > toNumber(r);
        case "<=": return typeof l === "string" && typeof r === "string" ? l <= r : toNumber(l) <= toNumber(r);
        case ">=": return typeof l === "string" && typeof r === "string" ? l >= r : toNumber(l) >= toNumber(r);
      }
      throw new Error(`unknown operator ${e.op}`);
    }
  }
}

/** The value of `source`, or undefined when it does not parse or fails. A
    failure is reported through `onError` when given. */
export function evaluate(source: string, scope: Scope, onError?: (message: string) => void): unknown {
  try {
    return walk(parse(source), scope, new Budget());
  } catch (e) {
    onError?.(e instanceof Error ? e.message : String(e));
    return undefined;
  }
}

/** Show a value as text, the way a label would. */
export function show(value: unknown): string {
  if (value === undefined || value === null) return "";
  if (typeof value === "number") return Number.isFinite(value) ? (Number.isInteger(value) ? String(value) : String(Math.round(value * 1e6) / 1e6)) : "—";
  if (typeof value === "string") return value;
  if (typeof value === "boolean") return value ? "yes" : "no";
  try {
    return JSON.stringify(value).slice(0, 400);
  } catch {
    return "";
  }
}

/** Fill the `{{ }}` of a text. A text that is only one expression keeps the
    type of its value (a number stays a number). */
export function fill(text: string, scope: Scope, onError?: (message: string) => void): unknown {
  const parts: Part[] | null = template(text);
  if (!parts) return text;
  if (parts.length === 1 && typeof parts[0] !== "string") return evaluate(parts[0].expr, scope, onError);
  return parts.map((p) => (typeof p === "string" ? p : show(evaluate(p.expr, scope, onError)))).join("");
}

/** Does `text` contain anything to fill? */
export const isTemplate = (text: unknown): text is string => typeof text === "string" && template(text) !== null;

/** Names an expression or template reads, for knowing what to watch. */
export function reads(text: string): string[] {
  const names = new Set<string>();
  const sources = template(text)?.flatMap((p) => (typeof p === "string" ? [] : [p.expr])) ?? [text];
  for (const source of sources) {
    try {
      collect(parse(source), names);
    } catch {
      // A bad expression reads nothing.
    }
  }
  return [...names];
}

function collect(e: Expr, into: Set<string>) {
  switch (e.t) {
    case "id": into.add(e.name); break;
    case "arr": e.items.forEach((i) => collect(i, into)); break;
    case "member": collect(e.o, into); break;
    case "index": collect(e.o, into); collect(e.i, into); break;
    case "call": e.args.forEach((a) => collect(a, into)); break;
    case "un": collect(e.a, into); break;
    case "bin": collect(e.l, into); collect(e.r, into); break;
    case "cond": collect(e.c, into); collect(e.a, into); collect(e.b, into); break;
    default: break;
  }
}
