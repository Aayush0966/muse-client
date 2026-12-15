// Helpers the component families share.
import type { Ctx } from "../core/types";
import { h } from "../render/dom";

export const TONES = ["neutral", "good", "bad", "wait"] as const;

/** A control's value: seeded once, then read back from the shared state. */
export function bound<T>(ctx: Ctx, initial: T): () => T {
  ctx.widget.state.seed(ctx.key, initial);
  return () => ctx.get(ctx.key) as T;
}

/** Wrap a control with its label and hint. */
export function field(ctx: Ctx, control: HTMLElement, id: string, extra?: HTMLElement): HTMLElement {
  const box = h("div", "gu-field");
  const label = h("label", "", undefined, { for: id });
  const name = h("span", "");
  label.append(name);
  if (extra) label.append(extra);
  box.append(label, control);
  const hint = h("span", "gu-hint");
  hint.hidden = true;
  box.append(hint);
  ctx.effect(() => {
    const text = ctx.p<string>("label");
    name.textContent = text;
    label.hidden = !text;
    const note = ctx.p<string>("hint");
    hint.textContent = note;
    hint.hidden = !note;
  });
  return box;
}

/** A small safe subset of Markdown, built as DOM: paragraphs, lists, **bold**,
    *italic*, `code` and links (shown as text; opening is up to the host). */
export function inlineMd(text: string, open?: (url: string) => void): DocumentFragment {
  const frag = document.createDocumentFragment();
  const lines = text.split("\n");
  let list: HTMLElement | null = null;
  let para: HTMLElement | null = null;
  for (const line of lines) {
    const item = /^\s*(?:[-*]|\d+\.)\s+(.*)$/.exec(line);
    if (item) {
      para = null;
      if (!list) frag.append((list = h(/^\s*\d/.test(line) ? "ol" : "ul")));
      const li = h("li");
      inline(item[1], li, open);
      list.append(li);
    } else if (!line.trim()) {
      list = null;
      para = null;
    } else {
      list = null;
      if (!para) frag.append((para = h("p")));
      else para.append(document.createElement("br"));
      inline(line, para, open);
    }
  }
  return frag;
}

function inline(text: string, into: HTMLElement, open?: (url: string) => void) {
  const re = /(\*\*[^*]+\*\*|\*[^*]+\*|`[^`]+`|\[[^\]]+\]\(https?:\/\/[^)\s]+\))/g;
  let at = 0;
  for (const m of text.matchAll(re)) {
    if (m.index! > at) into.append(text.slice(at, m.index));
    const t = m[0];
    if (t.startsWith("**")) into.append(h("strong", "", t.slice(2, -2)));
    else if (t.startsWith("`")) into.append(h("code", "", t.slice(1, -1)));
    else if (t.startsWith("[")) {
      const [, label, url] = /^\[([^\]]+)\]\((.*)\)$/.exec(t)!;
      const a = h("a", "", label, { href: "#", title: url });
      a.addEventListener("click", (e) => {
        e.preventDefault();
        if (e.isTrusted) open?.(url);
      });
      into.append(a);
    } else into.append(h("em", "", t.slice(1, -1)));
    at = m.index! + t.length;
  }
  if (at < text.length) into.append(text.slice(at));
}

/** A number as text with a unit, for labels. */
export const withUnit = (value: unknown, unit: string, prefix = "") => {
  const n = typeof value === "number" ? value : Number(value);
  const text = Number.isFinite(n) ? n.toLocaleString(undefined, { maximumFractionDigits: 2 }) : String(value ?? "—");
  return `${prefix}${text}${unit ? (unit.length <= 2 ? "" : " ") + unit : ""}`;
};

/** An array of rows from several shapes: [[a,b]], [{..}], or [a, b]. */
export function rowsOf(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

export const num = (v: unknown, fallback = 0): number => {
  const n = typeof v === "number" ? v : typeof v === "string" && v.trim() !== "" ? Number(v) : NaN;
  return Number.isFinite(n) ? n : fallback;
};
