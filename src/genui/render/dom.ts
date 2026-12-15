// Small DOM helpers. Text is always set as text, never as HTML.

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls = "",
  text?: string | number | null,
  attrs?: Record<string, string | number | boolean | undefined>,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined && text !== null) node.textContent = String(text);
  if (attrs) for (const [k, v] of Object.entries(attrs)) if (v !== undefined && v !== false) node.setAttribute(k, v === true ? "" : String(v));
  return node;
}

const NS = "http://www.w3.org/2000/svg";

export function s<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number | undefined> = {},
  ...kids: (SVGElement | string)[]
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== undefined) node.setAttribute(k, String(v));
  for (const kid of kids) node.append(typeof kid === "string" ? document.createTextNode(kid) : kid);
  return node;
}

export function button(label: string, cls = "", onClick?: (event: MouseEvent) => void, attrs?: Record<string, string | undefined>): HTMLButtonElement {
  const b = h("button", cls, label, attrs);
  b.type = "button";
  if (onClick) b.addEventListener("click", onClick);
  return b;
}

let counter = 0;
export const uid = (prefix = "gu") => `${prefix}${(++counter).toString(36)}`;

export const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

export function bytes(n: unknown): string {
  const v = typeof n === "number" ? n : Number(n);
  if (!Number.isFinite(v)) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let x = Math.abs(v);
  let i = 0;
  while (x >= 1024 && i < units.length - 1) {
    x /= 1024;
    i++;
  }
  return `${v < 0 ? "-" : ""}${x >= 100 || i === 0 ? Math.round(x) : x.toFixed(x >= 10 ? 1 : 2)} ${units[i]}`;
}

export function duration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const d = Math.floor(s / 86400);
  const hrs = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  return d ? `${d}d ${hrs}h` : hrs ? `${hrs}h ${m}m` : m ? `${m}m ${s % 60}s` : `${s}s`;
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const area = h("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.cssText = "position:fixed;opacity:0";
    document.body.append(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  }
}

/** A short-lived note on a button: "Copied". */
export function flash(b: HTMLElement, text: string, ms = 1400) {
  const was = b.dataset.was ?? b.textContent ?? "";
  b.dataset.was = was;
  b.textContent = text;
  setTimeout(() => {
    b.textContent = was;
    delete b.dataset.was;
  }, ms);
}

/** Make `node` a keyboard-reachable control. */
export function clickable(node: HTMLElement, label: string, run: (event: Event) => void) {
  node.tabIndex = 0;
  node.setAttribute("role", "button");
  node.setAttribute("aria-label", label);
  node.addEventListener("click", run);
  node.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      run(event);
    }
  });
}

export const reduced = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Download text as a file; falls back to copying when the webview refuses. */
export function save(name: string, text: string, type = "application/json"): Promise<boolean> {
  try {
    const url = URL.createObjectURL(new Blob([text], { type }));
    const a = h("a");
    a.href = url;
    a.download = name;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 4000);
    return Promise.resolve(true);
  } catch {
    return copyText(text);
  }
}
