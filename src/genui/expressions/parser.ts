// A small expression language for calculators and bindings. It is parsed into
// a tree and walked by evaluator.ts: nothing here ever reaches eval() or
// new Function(), and there is no way to name a global, call a method, or
// build a function. Numbers, strings, booleans, lists, names from the shared
// state, `a.b` and `a[i]` on plain data, a fixed set of functions, and the
// usual operators.
import { LIMITS } from "../core/types";

export type Expr =
  | { t: "num"; v: number }
  | { t: "str"; v: string }
  | { t: "lit"; v: boolean | null }
  | { t: "id"; name: string }
  | { t: "arr"; items: Expr[] }
  | { t: "member"; o: Expr; k: string }
  | { t: "index"; o: Expr; i: Expr }
  | { t: "call"; name: string; args: Expr[] }
  | { t: "un"; op: "-" | "!" | "+"; a: Expr }
  | { t: "bin"; op: string; l: Expr; r: Expr }
  | { t: "cond"; c: Expr; a: Expr; b: Expr };

type Tok = { k: "num" | "str" | "id" | "op" | "end"; v: string; n?: number };

const OPS = ["===", "!==", "**", "==", "!=", "<=", ">=", "&&", "||", "??", "+", "-", "*", "/", "%", "<", ">", "!", "?", ":", "(", ")", "[", "]", ",", "."];
const WORDS: Record<string, string> = { and: "&&", or: "||", not: "!" };

function lex(src: string): Tok[] {
  const out: Tok[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (c === " " || c === "\t" || c === "\n" || c === "\r") {
      i++;
      continue;
    }
    if ((c >= "0" && c <= "9") || (c === "." && src[i + 1] >= "0" && src[i + 1] <= "9")) {
      let j = i;
      while (j < src.length && ((src[j] >= "0" && src[j] <= "9") || src[j] === ".")) j++;
      if ((src[j] === "e" || src[j] === "E") && /[0-9+-]/.test(src[j + 1] ?? "")) {
        j += 2;
        while (j < src.length && src[j] >= "0" && src[j] <= "9") j++;
      }
      const n = Number(src.slice(i, j));
      if (!Number.isFinite(n)) throw new Error("bad number");
      out.push({ k: "num", v: src.slice(i, j), n });
      i = j;
      continue;
    }
    if (c === '"' || c === "'") {
      let j = i + 1;
      let text = "";
      while (j < src.length && src[j] !== c) {
        if (src[j] === "\\" && j + 1 < src.length) j++;
        text += src[j++];
      }
      if (src[j] !== c) throw new Error("unclosed string");
      out.push({ k: "str", v: text });
      i = j + 1;
      continue;
    }
    if (/[A-Za-z_$]/.test(c)) {
      let j = i + 1;
      while (j < src.length && /[A-Za-z0-9_$]/.test(src[j])) j++;
      const word = src.slice(i, j);
      out.push(WORDS[word] ? { k: "op", v: WORDS[word] } : { k: "id", v: word });
      i = j;
      continue;
    }
    const op = OPS.find((o) => src.startsWith(o, i));
    if (!op) throw new Error(`unexpected "${c}"`);
    out.push({ k: "op", v: op });
    i += op.length;
  }
  out.push({ k: "end", v: "" });
  return out;
}

/** Binding power of each binary operator. Higher binds tighter. */
const POWER: Record<string, number> = {
  "??": 1,
  "||": 2,
  "&&": 3,
  "==": 4, "!=": 4, "===": 4, "!==": 4,
  "<": 5, ">": 5, "<=": 5, ">=": 5,
  "+": 6, "-": 6,
  "*": 7, "/": 7, "%": 7,
  "**": 9,
};

class Parser {
  at = 0;
  count = 0;
  constructor(private toks: Tok[]) {}
  peek() { return this.toks[this.at]; }
  next() { return this.toks[this.at++]; }
  is(v: string) { const t = this.peek(); return t.k === "op" && t.v === v; }
  eat(v: string) { if (!this.is(v)) throw new Error(`expected "${v}"`); this.at++; }
  node<T extends Expr>(e: T, depth: number): T {
    if (++this.count > LIMITS.exprNodes) throw new Error("expression too large");
    if (depth > 24) throw new Error("expression too deep");
    return e;
  }
  expr(depth = 0): Expr {
    const c = this.binary(0, depth);
    if (this.is("?")) {
      this.next();
      const a = this.expr(depth + 1);
      this.eat(":");
      const b = this.expr(depth + 1);
      return this.node({ t: "cond", c, a, b }, depth);
    }
    return c;
  }
  binary(min: number, depth: number): Expr {
    let left = this.unary(depth);
    for (;;) {
      const t = this.peek();
      const power = t.k === "op" ? POWER[t.v] : undefined;
      if (power === undefined || power < min) return left;
      this.next();
      // ** is right-associative; the rest are left.
      const right = this.binary(t.v === "**" ? power : power + 1, depth + 1);
      left = this.node({ t: "bin", op: t.v, l: left, r: right }, depth);
    }
  }
  unary(depth: number): Expr {
    if (this.is("-") || this.is("!") || this.is("+")) {
      const op = this.next().v as "-" | "!" | "+";
      return this.node({ t: "un", op, a: this.unary(depth + 1) }, depth);
    }
    return this.postfix(depth);
  }
  postfix(depth: number): Expr {
    let e = this.primary(depth);
    for (;;) {
      if (this.is(".")) {
        this.next();
        const t = this.next();
        if (t.k !== "id") throw new Error("expected a name after .");
        e = this.node({ t: "member", o: e, k: t.v }, depth);
      } else if (this.is("[")) {
        this.next();
        const i = this.expr(depth + 1);
        this.eat("]");
        e = this.node({ t: "index", o: e, i }, depth);
      } else return e;
    }
  }
  primary(depth: number): Expr {
    const t = this.next();
    if (t.k === "num") return this.node({ t: "num", v: t.n! }, depth);
    if (t.k === "str") return this.node({ t: "str", v: t.v }, depth);
    if (t.k === "id") {
      if (t.v === "true" || t.v === "false") return this.node({ t: "lit", v: t.v === "true" }, depth);
      if (t.v === "null") return this.node({ t: "lit", v: null }, depth);
      if (this.is("(")) {
        this.next();
        const args: Expr[] = [];
        while (!this.is(")")) {
          args.push(this.expr(depth + 1));
          if (this.is(",")) this.next();
          else if (!this.is(")")) throw new Error('expected "," or ")"');
          if (args.length > 12) throw new Error("too many arguments");
        }
        this.eat(")");
        return this.node({ t: "call", name: t.v, args }, depth);
      }
      return this.node({ t: "id", name: t.v }, depth);
    }
    if (t.k === "op" && t.v === "(") {
      const e = this.expr(depth + 1);
      this.eat(")");
      return e;
    }
    if (t.k === "op" && t.v === "[") {
      const items: Expr[] = [];
      while (!this.is("]")) {
        items.push(this.expr(depth + 1));
        if (this.is(",")) this.next();
        else if (!this.is("]")) throw new Error('expected "," or "]"');
        if (items.length > 100) throw new Error("list too long");
      }
      this.eat("]");
      return this.node({ t: "arr", items }, depth);
    }
    throw new Error(t.k === "end" ? "unexpected end" : `unexpected "${t.v}"`);
  }
}

const cache = new Map<string, Expr | Error>();

/** The tree of `src`, cached. Throws a plain Error when it is not valid. */
export function parse(src: string): Expr {
  const hit = cache.get(src);
  if (hit instanceof Error) throw hit;
  if (hit) return hit;
  try {
    if (src.length > LIMITS.expr) throw new Error("expression too long");
    const parser = new Parser(lex(src));
    const tree = parser.expr();
    if (parser.peek().k !== "end") throw new Error(`unexpected "${parser.peek().v}"`);
    remember(src, tree);
    return tree;
  } catch (e) {
    const error = e instanceof Error ? e : new Error(String(e));
    remember(src, error);
    throw error;
  }
}

function remember(src: string, value: Expr | Error) {
  if (cache.size > 600) cache.delete(cache.keys().next().value as string);
  cache.set(src, value);
}

/** The text pieces of "a {{ x + 1 }} b": strings and expression sources. */
export type Part = string | { expr: string };
const templates = new Map<string, Part[] | null>();

export function template(text: string): Part[] | null {
  if (templates.has(text)) return templates.get(text)!;
  let parts: Part[] | null = null;
  if (text.includes("{{")) {
    parts = [];
    let at = 0;
    for (;;) {
      const open = text.indexOf("{{", at);
      if (open < 0) break;
      const close = text.indexOf("}}", open + 2);
      if (close < 0) break;
      if (open > at) parts.push(text.slice(at, open));
      parts.push({ expr: text.slice(open + 2, close).trim() });
      at = close + 2;
      if (parts.length > 40) break;
    }
    if (at < text.length) parts.push(text.slice(at));
    if (!parts.some((p) => typeof p !== "string")) parts = null;
  }
  if (templates.size > 600) templates.delete(templates.keys().next().value as string);
  templates.set(text, parts);
  return parts;
}
