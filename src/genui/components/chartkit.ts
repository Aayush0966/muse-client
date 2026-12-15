// What the charts share: reading data in its several shapes, scales, paths, a
// tooltip, a legend, and the "live / cached / simulated" label for data that
// came from somewhere.
import type { Ctx, DataResult } from "../core/types";
import { format } from "../expressions/operations";
import { button, h, s } from "../render/dom";
import { num } from "./shared";

export type Series = { name: string; values: number[]; color?: string };
export type Cat = { labels: string[]; series: Series[] };

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Categories and series from [["a",1]], [{label,value}], [{x:"a",s1:1,s2:2}],
    [1,2,3], {labels, series} and {rows, columns}. */
export function categories(data: unknown, series?: unknown, labels?: unknown): Cat {
  const L = Array.isArray(labels) ? labels.map(String) : null;
  if (Array.isArray(series) && series.length && series.every(isObj)) {
    const ss = (series as Record<string, unknown>[]).slice(0, 12).map((x, i) => ({ name: String(x.name ?? `Series ${i + 1}`), values: (Array.isArray(x.data) ? x.data : Array.isArray(x.values) ? x.values : []).map((v) => num(Array.isArray(v) ? v[1] : isObj(v) ? v.y ?? v.value : v, NaN)) }));
    const n = Math.max(...ss.map((x) => x.values.length), 0);
    return { labels: L ?? Array.from({ length: n }, (_, i) => String(i + 1)), series: ss };
  }
  if (isObj(data) && (Array.isArray(data.series) || Array.isArray(data.labels))) return categories(data.data, data.series, data.labels ?? labels);
  if (isObj(data) && Array.isArray(data.rows)) return categories(data.rows, undefined, labels);
  const rows = Array.isArray(data) ? data : [];
  if (!rows.length) return { labels: [], series: [] };
  if (rows.every((r) => typeof r === "number" || typeof r === "string")) {
    return { labels: L ?? rows.map((_, i) => String(i + 1)), series: [{ name: "Value", values: rows.map((r) => num(r, NaN)) }] };
  }
  if (rows.every((r) => Array.isArray(r))) {
    const width = Math.max(...(rows as unknown[][]).map((r) => r.length));
    if (width <= 2) return { labels: (rows as unknown[][]).map((r) => String(r[0])), series: [{ name: "Value", values: (rows as unknown[][]).map((r) => num(r[1], NaN)) }] };
    // [label, a, b, c...]
    return { labels: (rows as unknown[][]).map((r) => String(r[0])), series: Array.from({ length: width - 1 }, (_, i) => ({ name: `Series ${i + 1}`, values: (rows as unknown[][]).map((r) => num(r[i + 1], NaN)) })) };
  }
  const objs = rows.filter(isObj) as Record<string, unknown>[];
  const keys = [...new Set(objs.flatMap((o) => Object.keys(o)))];
  const labelKey = ["label", "name", "x", "category", "month", "day", "key"].find((k) => keys.includes(k)) ?? keys.find((k) => objs.some((o) => typeof o[k] === "string"));
  const valueKeys = keys.filter((k) => k !== labelKey && objs.some((o) => typeof o[k] === "number" || (typeof o[k] === "string" && o[k] !== "" && Number.isFinite(Number(o[k])))));
  const vk = valueKeys.includes("value") ? ["value"] : valueKeys.includes("y") ? ["y"] : valueKeys;
  return {
    labels: objs.map((o, i) => (labelKey ? String(o[labelKey]) : String(i + 1))),
    series: vk.slice(0, 12).map((k) => ({ name: k === "value" || k === "y" ? "Value" : k, values: objs.map((o) => num(o[k], NaN)) })),
  };
}

export type Points = { name: string; points: [number, number, number?][] }[];

/** x/y points from [[x,y]], [{x,y,r}] or series of them. */
export function points(data: unknown, series?: unknown): Points {
  const one = (list: unknown[]): [number, number, number?][] =>
    list
      .map((p): [number, number, number?] => (Array.isArray(p) ? [num(p[0], NaN), num(p[1], NaN), p[2] === undefined ? undefined : num(p[2], 0)] : isObj(p) ? [num(p.x, NaN), num(p.y, NaN), p.r === undefined ? undefined : num(p.r, 0)] : [NaN, NaN]))
      .filter((p) => Number.isFinite(p[0]) && Number.isFinite(p[1]));
  if (Array.isArray(series) && series.every(isObj)) return (series as Record<string, unknown>[]).slice(0, 8).map((x, i) => ({ name: String(x.name ?? `Series ${i + 1}`), points: one(Array.isArray(x.data) ? x.data : []) }));
  return [{ name: "Points", points: one(Array.isArray(data) ? data : []) }];
}

export function niceTicks(min: number, max: number, count = 5): number[] {
  if (!Number.isFinite(min) || !Number.isFinite(max)) return [0, 1];
  if (min === max) {
    max = min + 1;
    if (min > 0) min = 0;
  }
  const span = max - min;
  const raw = span / Math.max(1, count);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((x) => x >= raw) ?? mag * 10;
  const out: number[] = [];
  for (let v = Math.floor(min / step) * step; v <= Math.ceil(max / step) * step + step * 1e-9 && out.length < 12; v += step) out.push(Math.round(v / step) * step);
  return out;
}

export const short = (n: number): string => {
  const a = Math.abs(n);
  if (a >= 1e9) return `${+(n / 1e9).toFixed(1)}B`;
  if (a >= 1e6) return `${+(n / 1e6).toFixed(1)}M`;
  if (a >= 1e4) return `${+(n / 1e3).toFixed(1)}k`;
  return format(n, Number.isInteger(n) ? 0 : a < 1 ? 2 : 1);
};

export const colorOf = (i: number) => `var(--gu-${(i % 8) + 1})`;

/** Smooth path through points (monotone-ish cubic), or straight segments. */
export function path(pts: [number, number][], smooth: boolean): string {
  if (!pts.length) return "";
  if (!smooth || pts.length < 3) return pts.map((p, i) => `${i ? "L" : "M"}${p[0].toFixed(1)},${p[1].toFixed(1)}`).join("");
  let d = `M${pts[0][0].toFixed(1)},${pts[0][1].toFixed(1)}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[i - 1] ?? pts[i];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[i + 2] ?? p2;
    const t = 0.18;
    // Control points stay between neighbours' heights so the curve never overshoots a peak.
    const c1y = clampBetween(p1[1] + (p2[1] - p0[1]) * t, p1[1], p2[1]);
    const c2y = clampBetween(p2[1] - (p3[1] - p1[1]) * t, p1[1], p2[1]);
    d += `C${(p1[0] + (p2[0] - p0[0]) * t).toFixed(1)},${c1y.toFixed(1)} ${(p2[0] - (p3[0] - p1[0]) * t).toFixed(1)},${c2y.toFixed(1)} ${p2[0].toFixed(1)},${p2[1].toFixed(1)}`;
  }
  return d;
}
const clampBetween = (v: number, a: number, b: number) => Math.min(Math.max(a, b), Math.max(Math.min(a, b), v));

/** A tooltip that follows the pointer inside `root`. */
export function tooltip(root: HTMLElement) {
  const tip = h("div", "gu-tip-pop", undefined, { role: "status" });
  tip.hidden = true;
  root.append(tip);
  return {
    show(x: number, y: number, title: string, rows: [string, string, string?][]) {
      tip.replaceChildren(h("b", "", title));
      for (const [k, v, color] of rows) {
        const line = h("div", "gu-tip-row");
        if (color) line.append(h("i", "", undefined, { style: `background:${color}` }));
        line.append(h("span", "", k), h("em", "", v));
        tip.append(line);
      }
      tip.hidden = false;
      const box = root.getBoundingClientRect();
      const w = tip.offsetWidth;
      tip.style.left = `${Math.min(Math.max(4, x + 12), Math.max(4, box.width - w - 4))}px`;
      tip.style.top = `${Math.max(4, y - tip.offsetHeight - 10)}px`;
    },
    hide() {
      tip.hidden = true;
    },
  };
}

/** Legend buttons. Clicking one hides or shows a series; hovering highlights it. */
export function legend(items: { name: string; color: string }[], off: Set<number>, toggle: (i: number) => void, hover: (i: number | null) => void): HTMLElement {
  const box = h("div", "gu-legend");
  items.forEach((it, i) => {
    const b = button("", "gu-legend-item", () => toggle(i), { "aria-pressed": String(!off.has(i)), title: off.has(i) ? "Show" : "Hide" });
    b.append(h("i", "", undefined, { style: `background:${it.color}` }), h("span", "", it.name));
    b.addEventListener("pointerenter", () => hover(i));
    b.addEventListener("pointerleave", () => hover(null));
    b.addEventListener("focus", () => hover(i));
    b.addEventListener("blur", () => hover(null));
    box.append(b);
  });
  return box;
}

/** Re-run `draw` with the element's width, now and whenever it changes. */
export function sized(ctx: Ctx, el: HTMLElement, draw: (width: number) => void) {
  let width = 0;
  let frame = 0;
  const run = () => {
    frame = 0;
    const w = Math.floor(el.clientWidth);
    if (w < 40) return;
    width = w;
    draw(w);
  };
  const ro = new ResizeObserver(() => {
    if (Math.abs(el.clientWidth - width) < 2) return;
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(run);
  });
  ro.observe(el);
  ctx.onCleanup(() => {
    ro.disconnect();
    cancelAnimationFrame(frame);
  });
  return { redraw: () => (width = 0, run()) };
}

const STATE_TEXT: Record<DataResult["state"], string> = {
  loading: "Loading…",
  live: "Live",
  cached: "Cached",
  stale: "Stale",
  simulated: "Simulated example",
  unavailable: "Unavailable",
  error: "Error",
};

/** A small label saying what kind of data this is and how old. */
export function dataNote(r: DataResult | null): HTMLElement {
  const n = h("span", "gu-data-note");
  if (!r) {
    n.hidden = true;
    return n;
  }
  n.dataset.state = r.state;
  const age = r.state === "live" || r.state === "loading" || r.state === "simulated" ? "" : ` · ${ago(r.at)}`;
  n.textContent = `${STATE_TEXT[r.state]}${age}`;
  if (r.reason) n.title = r.reason;
  return n;
}

export function ago(at: number): string {
  const s = Math.max(0, Math.round((Date.now() - at) / 1000));
  return s < 60 ? `${s}s ago` : s < 3600 ? `${Math.round(s / 60)} min ago` : `${Math.round(s / 3600)} h ago`;
}

export const svgRoot = (w: number, hgt: number, label: string) => s("svg", { viewBox: `0 0 ${w} ${hgt}`, width: w, height: hgt, role: "img", "aria-label": label, class: "gu-svg" });
