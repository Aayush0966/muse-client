// Data visualisation: charts drawn as plain SVG (no charting library), a
// sparkline, a gauge, tables with sorting, filtering and virtual rows, a
// comparison table and statistic cards. Data is inline, computed, or a
// reference to a tool result; nothing is invented when it is missing.
import "../styles/base.css";
import "../styles/charts.css";
import { define } from "../core/registry";
import { any, arr, bool, en, num as nump, obj, str } from "../core/schemas";
import type { Ctx, DataResult } from "../core/types";
import { format } from "../expressions/operations";
import { button, clamp, h, s } from "../render/dom";
import { categories, colorOf, dataNote, legend, niceTicks, path, points, sized, short, svgRoot, tooltip, type Cat } from "./chartkit";
import { bound, num, TONES } from "./shared";

const VARIANTS = ["bar", "hbar", "line", "area", "pie", "donut", "scatter", "radar", "heatmap", "histogram"] as const;
const el = (parent: Element, tag: keyof SVGElementTagNameMap, attrs: Record<string, string | number | undefined> = {}) => {
  const n = s(tag, attrs);
  parent.append(n);
  return n;
};

/** The data of a chart: inline, or from a source once it has arrived. */
function dataOf(ctx: Ctx, remote: DataResult | null): unknown {
  if (ctx.raw("source") !== undefined && ctx.raw("data") === undefined) {
    const v = remote?.value;
    return v;
  }
  return ctx.p("data");
}

export const defs = [
  define({
    type: "chart",
    binds: true,
    data: ["inline", "local", "ref"],
    tools: ["data"],
    events: ["select"],
    props: {
      variant: en(VARIANTS),
      title: str("", 200),
      data: any(),
      series: arr(),
      labels: arr(),
      source: any(),
      height: nump(220, 90, 600),
      stack: bool(false),
      smooth: bool(true),
      unit: str("", 12),
      prefix: str("", 12),
      bins: nump(8, 2, 40),
      legend: en(["auto", "show", "hide"]),
      center: str("", 40),
      rows: arr(),
      cols: arr(),
    },
    example: { type: "chart", variant: "bar", title: "Visits", data: [["Mon", 12], ["Tue", 18], ["Wed", 9], ["Thu", 15]] },
    render(ctx) {
      const root = ctx.el;
      root.classList.add("gu-chart");
      const head = h("div", "gu-chart-head");
      const title = h("span", "gu-chart-title");
      let note = dataNote(null);
      head.append(title, note);
      const keys = h("div", "gu-legend-slot");
      const plot = h("div", "gu-plot");
      const tip = tooltip(plot);
      root.append(head, keys, plot);
      const sel = bound<string | null>(ctx, null);
      ctx.widget.state.seed(`${ctx.key}_off`, []);
      let remote: DataResult | null = null;
      let model: { cat?: Cat; pts?: ReturnType<typeof points>; matrix?: { rows: string[]; cols: string[]; v: number[][] } } = {};
      let hoverSeries: number | null = null;
      let animated = false;
      const off = () => new Set(((ctx.get(`${ctx.key}_off`) as number[]) ?? []).map(Number));

      const build = () => {
        const variant = ctx.p<string>("variant");
        const raw = dataOf(ctx, remote);
        model = {};
        if (variant === "scatter") model.pts = points(raw, ctx.p("series"));
        else if (variant === "heatmap") {
          const rows = ctx.p<unknown[]>("rows").map(String);
          const cols = ctx.p<unknown[]>("cols").map(String);
          const m = Array.isArray(raw) ? (raw as unknown[]) : [];
          if (m.every((r) => Array.isArray(r)) && m.length && (m[0] as unknown[]).length !== 3) {
            const grid = (m as unknown[][]).map((r) => r.map((v) => num(v, NaN)));
            model.matrix = { rows: rows.length ? rows : grid.map((_, i) => String(i + 1)), cols: cols.length ? cols : (grid[0] ?? []).map((_, i) => String(i + 1)), v: grid };
          } else {
            const triples = (m as unknown[][]).filter((t) => Array.isArray(t) && t.length >= 3);
            const R = [...new Set(triples.map((t) => String(t[0])))];
            const C = [...new Set(triples.map((t) => String(t[1])))];
            const grid = R.map(() => C.map(() => NaN));
            for (const t of triples) grid[R.indexOf(String(t[0]))][C.indexOf(String(t[1]))] = num(t[2], NaN);
            model.matrix = { rows: R, cols: C, v: grid };
          }
        } else if (variant === "histogram") {
          const xs = (Array.isArray(raw) ? raw : []).map((v) => num(v, NaN)).filter(Number.isFinite);
          const lo = Math.min(...xs);
          const hi = Math.max(...xs);
          const n = ctx.p<number>("bins");
          const width = (hi - lo || 1) / n;
          const counts = Array.from({ length: n }, () => 0);
          for (const x of xs) counts[Math.min(n - 1, Math.floor((x - lo) / width))]++;
          model.cat = { labels: counts.map((_, i) => short(lo + i * width)), series: [{ name: "Count", values: counts }] };
        } else model.cat = categories(raw, ctx.p("series"), ctx.p("labels"));
      };

      const names = (): { name: string; color: string }[] => {
        const v = ctx.p<string>("variant");
        if (model.cat && (v === "pie" || v === "donut")) return model.cat.labels.map((name, i) => ({ name, color: colorOf(i) }));
        if (model.cat) return model.cat.series.map((x, i) => ({ name: x.name, color: model.cat!.series.length === 1 ? "var(--gu-1)" : colorOf(i) }));
        if (model.pts) return model.pts.map((x, i) => ({ name: x.name, color: colorOf(i) }));
        return [];
      };

      const select = (label: string, value: unknown) => {
        ctx.set(ctx.key, sel() === label ? null : label);
        ctx.emit("select", { label, value, selected: sel() });
      };

      const draw = (w: number) => {
        const v = ctx.p<string>("variant");
        const height = ctx.p<number>("height");
        const hidden = off();
        const unit = ctx.p<string>("unit");
        const pre = ctx.p<string>("prefix");
        const val = (n: number) => `${pre}${format(n, Number.isInteger(n) ? 0 : 2)}${unit ? (unit.length <= 2 ? "" : " ") + unit : ""}`;
        const label = `${ctx.p<string>("title") || "Chart"}, ${v}`;
        const svg = svgRoot(w, v === "pie" || v === "donut" ? Math.min(height, 260) : height, label);
        plot.querySelector("svg")?.remove();
        plot.prepend(svg);
        const grow = !animated ? " gu-anim" : "";
        animated = true;
        const H = Number(svg.getAttribute("height"));
        const empty = () => {
          const t = el(svg, "text", { x: w / 2, y: H / 2, "text-anchor": "middle", class: "gu-axis" });
          t.textContent = remote && remote.state !== "live" && remote.state !== "cached" && remote.state !== "simulated" && remote.state !== "stale" ? (remote.state === "loading" ? "Loading…" : remote.reason ?? "No data") : "No data";
        };
        const cat = model.cat;
        if (cat && (v === "bar" || v === "histogram" || v === "line" || v === "area")) {
          const vis = cat.series.map((x, i) => ({ x, i })).filter(({ i }) => !hidden.has(i));
          const n = cat.labels.length;
          if (!n || !cat.series.length) return empty();
          const stack = ctx.p<boolean>("stack") && vis.length > 1 && v !== "line";
          const all = vis.flatMap(({ x }) => x.values.filter(Number.isFinite));
          const tot = cat.labels.map((_, j) => vis.reduce((a, { x }) => a + (Number.isFinite(x.values[j]) ? x.values[j] : 0), 0));
          const hiV = Math.max(...(stack ? tot : all), 0);
          const loV = Math.min(...all, 0);
          const ticks = niceTicks(loV, hiV === loV ? loV + 1 : hiV, 4);
          const top = ticks[ticks.length - 1];
          const bot = ticks[0];
          const left = Math.max(...ticks.map((t) => short(t).length)) * 6.4 + 12;
          const right = 10;
          const topM = 8;
          const botM = 24;
          const iw = Math.max(10, w - left - right);
          const ih = Math.max(10, H - topM - botM);
          const y = (val2: number) => topM + ih - ((val2 - bot) / (top - bot || 1)) * ih;
          const step = iw / n;
          const x = (j: number) => left + (v === "line" || v === "area" ? (n === 1 ? iw / 2 : (j / (n - 1)) * iw) : step * (j + 0.5));
          for (const t of ticks) {
            el(svg, "line", { x1: left, x2: w - right, y1: y(t), y2: y(t), class: "gu-grid" });
            const tx = el(svg, "text", { x: left - 6, y: y(t) + 3.5, "text-anchor": "end", class: "gu-axis" });
            tx.textContent = short(t);
          }
          const every = Math.ceil(n / Math.max(1, Math.floor(iw / 54)));
          cat.labels.forEach((l, j) => {
            if (j % every) return;
            const tx = el(svg, "text", { x: x(j), y: H - 7, "text-anchor": "middle", class: "gu-axis" });
            tx.textContent = l.length > 10 ? `${l.slice(0, 9)}…` : l;
          });
          const g = el(svg, "g");
          if (v === "bar" || v === "histogram") {
            const bw = Math.max(2, Math.min(44, (step * (v === "histogram" ? 0.94 : 0.7)) / (stack ? 1 : vis.length)));
            const base = new Array(n).fill(0);
            vis.forEach(({ x: sr, i }, k) => {
              sr.values.forEach((val2, j) => {
                if (!Number.isFinite(val2)) return;
                const y0 = stack ? y(base[j]) : y(Math.max(0, bot));
                const y1 = stack ? y((base[j] += val2)) : y(val2);
                const bx = stack ? x(j) - bw / 2 : x(j) - (bw * vis.length) / 2 + k * bw;
                const r = el(g, "rect", { x: bx + (stack ? 0 : 0.5), y: Math.min(y0, y1), width: Math.max(1, bw - (stack ? 0 : 1)), height: Math.max(1, Math.abs(y0 - y1)), rx: 2.5, class: `gu-mark${grow}${sel() === cat.labels[j] ? " is-selected" : ""}`, fill: cat.series.length === 1 ? "var(--gu-1)" : colorOf(i) });
                (r as SVGElement).style.animationDelay = `${j * 18}ms`;
                r.dataset.s = String(i);
              });
            });
          } else {
            const base = new Array(n).fill(0);
            vis.forEach(({ x: sr, i }) => {
              const color = cat.series.length === 1 ? "var(--gu-1)" : colorOf(i);
              const pts: [number, number][] = [];
              const lows: [number, number][] = [];
              sr.values.forEach((val2, j) => {
                if (!Number.isFinite(val2)) return;
                lows.push([x(j), y(stack ? base[j] : Math.max(0, bot))]);
                pts.push([x(j), y(stack ? (base[j] += val2) : val2)]);
              });
              if (!pts.length) return;
              const smooth = ctx.p<boolean>("smooth");
              if (v === "area") {
                const d = `${path(pts, smooth)}L${lows[lows.length - 1][0]},${lows[lows.length - 1][1]}${lows.slice().reverse().map((p) => `L${p[0]},${p[1]}`).join("")}Z`;
                el(g, "path", { d, fill: color, class: `gu-area${grow}`, "data-s": i });
              }
              el(g, "path", { d: path(pts, smooth), stroke: color, class: `gu-line${grow}`, "data-s": i, pathLength: 1 });
              if (pts.length <= 24) for (const p of pts) el(g, "circle", { cx: p[0], cy: p[1], r: 2.6, fill: color, class: "gu-dot-mark", "data-s": i });
            });
          }
          if (hoverSeries !== null) g.querySelectorAll<SVGElement>("[data-s]").forEach((n2) => n2.classList.toggle("is-dim", n2.dataset.s !== String(hoverSeries)));
          const guide = el(svg, "line", { class: "gu-guide", y1: topM, y2: topM + ih, opacity: 0 });
          const hit = el(svg, "rect", { x: left, y: topM, width: iw, height: ih, fill: "transparent", class: "gu-hit" });
          const at = (e: { clientX: number }) => {
            const box = svg.getBoundingClientRect();
            const px = ((e.clientX - box.left) / box.width) * w;
            return clamp(v === "line" || v === "area" ? Math.round(n === 1 ? 0 : ((px - left) / iw) * (n - 1)) : Math.floor((px - left) / step), 0, n - 1);
          };
          hit.addEventListener("pointermove", (e) => {
            const pe = e as PointerEvent;
            const j = at(pe);
            guide.setAttribute("x1", String(x(j)));
            guide.setAttribute("x2", String(x(j)));
            guide.setAttribute("opacity", v === "line" || v === "area" ? "1" : "0");
            const box = plot.getBoundingClientRect();
            tip.show(pe.clientX - box.left, pe.clientY - box.top, cat.labels[j], vis.map(({ x: sr, i }) => [sr.name, val(sr.values[j]), cat.series.length === 1 ? "var(--gu-1)" : colorOf(i)]));
          });
          hit.addEventListener("pointerleave", () => {
            tip.hide();
            guide.setAttribute("opacity", "0");
          });
          hit.addEventListener("click", (e) => {
            const j = at(e as MouseEvent);
            select(cat.labels[j], vis.map(({ x: sr }) => sr.values[j])[0]);
          });
          return;
        }
        if (cat && v === "hbar") {
          const vis = cat.series.map((x, i) => ({ x, i })).filter(({ i }) => !hidden.has(i));
          const n = cat.labels.length;
          if (!n || !vis.length) return empty();
          const all = vis.flatMap(({ x }) => x.values.filter(Number.isFinite));
          const ticks = niceTicks(Math.min(0, ...all), Math.max(...all, 0), 4);
          const top = ticks[ticks.length - 1];
          const bot = ticks[0];
          const left = Math.min(w * 0.4, Math.max(...cat.labels.map((l) => Math.min(l.length, 18))) * 6.4 + 12);
          const hh = Math.max(24, Math.min(40, (H - 26) / n));
          const total = n * hh + 22;
          svg.setAttribute("viewBox", `0 0 ${w} ${total}`);
          svg.setAttribute("height", String(total));
          const iw = w - left - 14;
          const x = (val2: number) => left + ((val2 - bot) / (top - bot || 1)) * iw;
          for (const t of ticks) {
            el(svg, "line", { x1: x(t), x2: x(t), y1: 0, y2: n * hh, class: "gu-grid" });
            const tx = el(svg, "text", { x: x(t), y: n * hh + 14, "text-anchor": "middle", class: "gu-axis" });
            tx.textContent = short(t);
          }
          cat.labels.forEach((l, j) => {
            const tx = el(svg, "text", { x: left - 8, y: j * hh + hh / 2 + 4, "text-anchor": "end", class: "gu-axis" });
            tx.textContent = l.length > 18 ? `${l.slice(0, 17)}…` : l;
            const bh = Math.min(22, (hh - 8) / vis.length);
            vis.forEach(({ x: sr, i }, k) => {
              const val2 = sr.values[j];
              if (!Number.isFinite(val2)) return;
              const r = el(svg, "rect", { x: x(Math.min(0, val2)), y: j * hh + (hh - bh * vis.length) / 2 + k * bh, width: Math.max(1, Math.abs(x(val2) - x(0))), height: bh - 2, rx: 3, class: `gu-mark gu-mark-h${grow}${sel() === l ? " is-selected" : ""}`, fill: cat.series.length === 1 ? "var(--gu-1)" : colorOf(i) });
              r.addEventListener("pointermove", (e) => {
                const box = plot.getBoundingClientRect();
                tip.show((e as PointerEvent).clientX - box.left, (e as PointerEvent).clientY - box.top, l, [[sr.name, val(val2), colorOf(i)]]);
              });
              r.addEventListener("pointerleave", () => tip.hide());
              r.addEventListener("click", () => select(l, val2));
              (r as SVGElement).style.animationDelay = `${j * 22}ms`;
            });
          });
          return;
        }
        if (cat && (v === "pie" || v === "donut")) {
          const vals = cat.series[0]?.values ?? [];
          const items = cat.labels.map((l, i) => ({ l, v: Math.max(0, vals[i] || 0), i })).filter((it) => it.v > 0 && !hidden.has(it.i));
          const sum = items.reduce((a, b) => a + b.v, 0);
          if (!sum) return empty();
          const R = Math.min(H / 2 - 6, w / 2 - 6);
          const cx = w / 2;
          const cy = H / 2;
          const inner = v === "donut" ? R * 0.62 : 0;
          let a0 = -Math.PI / 2;
          for (const it of items) {
            const a1 = a0 + (it.v / sum) * Math.PI * 2;
            const big = a1 - a0 > Math.PI ? 1 : 0;
            const p = (r: number, a: number) => `${(cx + r * Math.cos(a)).toFixed(2)},${(cy + r * Math.sin(a)).toFixed(2)}`;
            const full = items.length === 1;
            const d = full
              ? `M${p(R, a0)}A${R},${R} 0 1 1 ${p(R, a0 + Math.PI)}A${R},${R} 0 1 1 ${p(R, a0)}${inner ? `M${p(inner, a0)}A${inner},${inner} 0 1 0 ${p(inner, a0 + Math.PI)}A${inner},${inner} 0 1 0 ${p(inner, a0)}` : ""}Z`
              : `M${p(R, a0)}A${R},${R} 0 ${big} 1 ${p(R, a1)}${inner ? `L${p(inner, a1)}A${inner},${inner} 0 ${big} 0 ${p(inner, a0)}` : `L${cx},${cy}`}Z`;
            const slice = el(svg, "path", { d, fill: colorOf(it.i), class: `gu-mark gu-slice${grow}${sel() === it.l ? " is-selected" : ""}`, "fill-rule": "evenodd", stroke: "var(--panel)", "stroke-width": 1.5 });
            const mid = (a0 + a1) / 2;
            slice.addEventListener("pointermove", (e) => {
              const box = plot.getBoundingClientRect();
              tip.show((e as PointerEvent).clientX - box.left, (e as PointerEvent).clientY - box.top, it.l, [["Value", val(it.v), colorOf(it.i)], ["Share", `${Math.round((it.v / sum) * 1000) / 10}%`]]);
              (slice as SVGElement).style.transform = `translate(${Math.cos(mid) * 3}px,${Math.sin(mid) * 3}px)`;
            });
            slice.addEventListener("pointerleave", () => {
              tip.hide();
              (slice as SVGElement).style.transform = "";
            });
            slice.addEventListener("click", () => select(it.l, it.v));
            a0 = a1;
          }
          if (inner) {
            const t1 = el(svg, "text", { x: cx, y: cy + 2, "text-anchor": "middle", class: "gu-center" });
            t1.textContent = ctx.p<string>("center") || short(sum);
            const t2 = el(svg, "text", { x: cx, y: cy + 18, "text-anchor": "middle", class: "gu-axis" });
            t2.textContent = ctx.p<string>("center") ? "" : "total";
          }
          return;
        }
        if (model.pts && v === "scatter") {
          const vis = model.pts.map((x, i) => ({ x, i })).filter(({ i }) => !hidden.has(i));
          const all = vis.flatMap(({ x }) => x.points);
          if (!all.length) return empty();
          const xt = niceTicks(Math.min(...all.map((p) => p[0])), Math.max(...all.map((p) => p[0])), 5);
          const yt = niceTicks(Math.min(...all.map((p) => p[1])), Math.max(...all.map((p) => p[1])), 4);
          const left = Math.max(...yt.map((t) => short(t).length)) * 6.4 + 12;
          const iw = w - left - 12;
          const ih = H - 32;
          const X = (val2: number) => left + ((val2 - xt[0]) / (xt[xt.length - 1] - xt[0] || 1)) * iw;
          const Y = (val2: number) => 8 + ih - ((val2 - yt[0]) / (yt[yt.length - 1] - yt[0] || 1)) * ih;
          for (const t of yt) {
            el(svg, "line", { x1: left, x2: w - 12, y1: Y(t), y2: Y(t), class: "gu-grid" });
            const tx = el(svg, "text", { x: left - 6, y: Y(t) + 3.5, "text-anchor": "end", class: "gu-axis" });
            tx.textContent = short(t);
          }
          for (const t of xt) {
            const tx = el(svg, "text", { x: X(t), y: H - 8, "text-anchor": "middle", class: "gu-axis" });
            tx.textContent = short(t);
          }
          for (const { x: sr, i } of vis) {
            for (const p of sr.points.slice(0, 1500)) {
              const c = el(svg, "circle", { cx: X(p[0]), cy: Y(p[1]), r: clamp(p[2] ?? 4, 2, 18), fill: colorOf(i), class: `gu-mark gu-pt${grow}` });
              c.addEventListener("pointermove", (e) => {
                const box = plot.getBoundingClientRect();
                tip.show((e as PointerEvent).clientX - box.left, (e as PointerEvent).clientY - box.top, sr.name, [["x", format(p[0])], ["y", format(p[1])]]);
              });
              c.addEventListener("pointerleave", () => tip.hide());
            }
          }
          return;
        }
        if (cat && v === "radar") {
          const vis = cat.series.map((x, i) => ({ x, i })).filter(({ i }) => !hidden.has(i));
          const n = cat.labels.length;
          if (n < 3 || !vis.length) return empty();
          const max = Math.max(...vis.flatMap(({ x }) => x.values.filter(Number.isFinite)), 1);
          const ticks = niceTicks(0, max, 4);
          const top = ticks[ticks.length - 1];
          const R = Math.min(H / 2 - 24, w / 2 - 40);
          const cx = w / 2;
          const cy = H / 2;
          const P = (j: number, r: number): [number, number] => [cx + Math.sin((j / n) * Math.PI * 2) * r, cy - Math.cos((j / n) * Math.PI * 2) * r];
          for (const t of ticks.slice(1)) el(svg, "polygon", { points: cat.labels.map((_, j) => P(j, (t / top) * R).join(",")).join(" "), class: "gu-ring" });
          cat.labels.forEach((l, j) => {
            const [ex, ey] = P(j, R);
            el(svg, "line", { x1: cx, y1: cy, x2: ex, y2: ey, class: "gu-grid" });
            const [lx, ly] = P(j, R + 12);
            const tx = el(svg, "text", { x: lx, y: ly + 3.5, "text-anchor": Math.abs(lx - cx) < 6 ? "middle" : lx > cx ? "start" : "end", class: "gu-axis" });
            tx.textContent = l.length > 12 ? `${l.slice(0, 11)}…` : l;
          });
          for (const { x: sr, i } of vis) {
            const pts = cat.labels.map((_, j) => P(j, (clamp(sr.values[j] || 0, 0, top) / top) * R));
            const poly = el(svg, "polygon", { points: pts.map((p) => p.join(",")).join(" "), fill: colorOf(i), stroke: colorOf(i), class: `gu-radar${grow}` });
            poly.addEventListener("pointermove", (e) => {
              const box = plot.getBoundingClientRect();
              tip.show((e as PointerEvent).clientX - box.left, (e as PointerEvent).clientY - box.top, sr.name, cat.labels.map((l, j) => [l, val(sr.values[j])]));
            });
            poly.addEventListener("pointerleave", () => tip.hide());
          }
          return;
        }
        if (model.matrix && v === "heatmap") {
          const { rows, cols, v: grid } = model.matrix;
          const flat = grid.flat().filter(Number.isFinite);
          if (!flat.length) return empty();
          const lo = Math.min(...flat);
          const hi = Math.max(...flat);
          const left = Math.min(w * 0.3, Math.max(...rows.map((r) => Math.min(r.length, 14)), 1) * 6.4 + 10);
          const cw = (w - left - 6) / Math.max(1, cols.length);
          const ch = clamp((H - 24) / Math.max(1, rows.length), 16, 34);
          const total = rows.length * ch + 22;
          svg.setAttribute("viewBox", `0 0 ${w} ${total}`);
          svg.setAttribute("height", String(total));
          cols.forEach((c, j) => {
            const tx = el(svg, "text", { x: left + j * cw + cw / 2, y: 12, "text-anchor": "middle", class: "gu-axis" });
            tx.textContent = cw < 34 ? c.slice(0, 3) : c.length > 8 ? `${c.slice(0, 7)}…` : c;
          });
          rows.forEach((r, i) => {
            const tx = el(svg, "text", { x: left - 6, y: 22 + i * ch + ch / 2 + 3.5, "text-anchor": "end", class: "gu-axis" });
            tx.textContent = r.length > 14 ? `${r.slice(0, 13)}…` : r;
            cols.forEach((c, j) => {
              const val2 = grid[i]?.[j];
              const t = Number.isFinite(val2) ? (val2 - lo) / (hi - lo || 1) : 0;
              const cell = el(svg, "rect", { x: left + j * cw + 1, y: 22 + i * ch + 1, width: Math.max(1, cw - 2), height: ch - 2, rx: 3, fill: Number.isFinite(val2) ? `color-mix(in srgb, var(--gu-1) ${Math.round(8 + t * 82)}%, var(--panel))` : "transparent", class: `gu-cell${grow}`, stroke: Number.isFinite(val2) ? "none" : "var(--line)" });
              cell.addEventListener("pointermove", (e) => {
                const box = plot.getBoundingClientRect();
                tip.show((e as PointerEvent).clientX - box.left, (e as PointerEvent).clientY - box.top, `${r} · ${c}`, [["Value", Number.isFinite(val2) ? val(val2) : "—"]]);
              });
              cell.addEventListener("pointerleave", () => tip.hide());
              if (cw >= 30 && ch >= 20 && Number.isFinite(val2)) {
                const lab = el(svg, "text", { x: left + j * cw + cw / 2, y: 22 + i * ch + ch / 2 + 3.5, "text-anchor": "middle", class: "gu-cell-label" });
                lab.textContent = short(val2);
              }
            });
          });
          return;
        }
        empty();
      };

      const view = sized(ctx, plot, draw);
      let drawnLegend = "";
      ctx.effect(() => {
        title.textContent = ctx.p<string>("title");
        title.hidden = !title.textContent;
        build();
        const hidden = off();
        const sig = JSON.stringify([names(), [...hidden], ctx.p("legend")]);
        const items = names();
        const want = ctx.p<string>("legend");
        const show = want === "show" || (want === "auto" && items.length > 1 && items.length <= 14);
        if (sig !== drawnLegend) {
          drawnLegend = sig;
          keys.replaceChildren();
          if (show) {
            keys.append(legend(items, hidden, (i) => {
              const next = new Set(hidden);
              if (next.has(i)) next.delete(i);
              else if (next.size < items.length - 1) next.add(i);
              ctx.set(`${ctx.key}_off`, [...next]);
            }, (i) => {
              hoverSeries = i;
              plot.querySelectorAll<SVGElement>("[data-s]").forEach((n) => n.classList.toggle("is-dim", i !== null && n.dataset.s !== String(i)));
            }));
          }
          keys.hidden = !show;
        }
        void sel();
        view.redraw();
      });
      if (ctx.raw("source") !== undefined) {
        ctx.data(ctx.raw("source"), undefined, 0, (r) => {
          remote = r;
          const fresh = dataNote(r);
          note.replaceWith(fresh);
          note = fresh;
          ctx.widget.state.set("$chart_" + ctx.key, r.state);
          build();
          view.redraw();
        });
      }
      ctx.exporter(() => (model.cat ? model.cat.labels.map((l, j) => [l, ...model.cat!.series.map((x) => x.values[j])]) : model.pts ?? model.matrix ?? []));
    },
  }),
  define({
    type: "spark",
    props: { data: any(), height: nump(28, 14, 80), color: en(["accent", "good", "bad", "wait"]), fill: bool(true), last: bool(true) },
    example: { type: "spark", data: [3, 5, 4, 8, 7, 11, 9] },
    render(ctx) {
      ctx.el.classList.add("gu-spark");
      sized(ctx, ctx.el, () => {}).redraw();
      ctx.effect(() => {
        const vals = categories(ctx.p("data")).series[0]?.values.filter(Number.isFinite) ?? [];
        const w = Math.max(60, ctx.el.clientWidth || 120);
        const H = ctx.p<number>("height");
        const svg = svgRoot(w, H, `Trend of ${vals.length} values`);
        if (vals.length > 1) {
          const lo = Math.min(...vals);
          const hi = Math.max(...vals);
          const pts: [number, number][] = vals.map((x, i) => [3 + (i / (vals.length - 1)) * (w - 6), H - 3 - ((x - lo) / (hi - lo || 1)) * (H - 6)]);
          const color = ctx.p<string>("color") === "accent" ? "var(--gu-1)" : `var(--${ctx.p<string>("color")})`;
          if (ctx.p<boolean>("fill")) el(svg, "path", { d: `${path(pts, true)}L${pts[pts.length - 1][0]},${H}L${pts[0][0]},${H}Z`, fill: color, opacity: 0.14 });
          el(svg, "path", { d: path(pts, true), stroke: color, class: "gu-line", fill: "none" });
          if (ctx.p<boolean>("last")) el(svg, "circle", { cx: pts[pts.length - 1][0], cy: pts[pts.length - 1][1], r: 2.8, fill: color });
        }
        ctx.el.replaceChildren(svg);
      });
    },
  }),
  define({
    type: "gauge",
    props: { value: nump(0), min: nump(0), max: nump(100), label: str("", 80), unit: str("", 12), warn: nump(70), bad: nump(90), invert: bool(false), size: nump(150, 90, 260) },
    example: { type: "gauge", label: "CPU", value: 62, unit: "%" },
    render(ctx) {
      ctx.el.classList.add("gu-gauge");
      ctx.effect(() => {
        const size = ctx.p<number>("size");
        const min = ctx.p<number>("min");
        const max = ctx.p<number>("max");
        const value = clamp(ctx.p<number>("value"), min, max);
        const ratio = (value - min) / (max - min || 1);
        const bad = ctx.p<boolean>("invert") ? ratio * 100 <= 100 - ctx.p<number>("bad") : ratio * 100 >= ctx.p<number>("bad");
        const warn = ctx.p<boolean>("invert") ? ratio * 100 <= 100 - ctx.p<number>("warn") : ratio * 100 >= ctx.p<number>("warn");
        const color = bad ? "var(--bad)" : warn ? "var(--wait)" : "var(--gu-1)";
        const R = size / 2 - 12;
        const cx = size / 2;
        const cy = size / 2 + 6;
        const a0 = Math.PI * 0.8;
        const sweep = Math.PI * 1.4;
        const pt = (a: number): string => `${(cx + R * Math.cos(a)).toFixed(2)},${(cy + R * Math.sin(a)).toFixed(2)}`;
        const arc = (t: number) => `M${pt(a0)}A${R},${R} 0 ${sweep * t > Math.PI ? 1 : 0} 1 ${pt(a0 + sweep * t)}`;
        const svg = svgRoot(size, size * 0.82, `${ctx.p<string>("label") || "Gauge"}: ${format(value)}`);
        el(svg, "path", { d: arc(1), class: "gu-gauge-track" });
        if (ratio > 0.001) el(svg, "path", { d: arc(ratio), class: "gu-gauge-fill", stroke: color });
        const v = el(svg, "text", { x: cx, y: cy + 4, "text-anchor": "middle", class: "gu-center" });
        v.textContent = `${format(value, Number.isInteger(value) ? 0 : 1)}${ctx.p<string>("unit")}`;
        const l = el(svg, "text", { x: cx, y: cy + 22, "text-anchor": "middle", class: "gu-axis" });
        l.textContent = ctx.p<string>("label");
        ctx.el.replaceChildren(svg);
      });
    },
  }),
  define({
    type: "table",
    binds: true,
    tools: ["data"],
    data: ["inline", "local", "ref"],
    events: ["select"],
    props: { columns: arr(), rows: any(), source: any(), sortable: bool(true), filter: bool(false), title: str("", 200), maxHeight: nump(360, 120, 900), compact: bool(false), selectable: bool(false), empty: str("Nothing to show.", 200) },
    example: { type: "table", filter: true, columns: ["Name", "Qty", "Price"], rows: [["Tea", 3, 4.5], ["Coffee", 1, 6], ["Cocoa", 2, 5.25]] },
    render(ctx) {
      ctx.el.classList.add("gu-table-wrap");
      ctx.widget.state.seed(`${ctx.key}_sort`, null);
      ctx.widget.state.seed(`${ctx.key}_q`, "");
      const sel = bound<number | null>(ctx, null);
      const head = h("div", "gu-chart-head");
      const title = h("span", "gu-chart-title");
      let note = dataNote(null);
      head.append(title, note);
      const bar = h("div", "gu-table-bar");
      const search = h("input", "gu-input", undefined, { type: "search", placeholder: "Filter rows", "aria-label": "Filter rows" });
      bar.append(search);
      const scroll = h("div", "gu-scroll");
      const table = h("table", "gu-table");
      const thead = h("thead");
      const tbody = h("tbody");
      table.append(thead, tbody);
      scroll.append(table);
      const foot = h("div", "gu-table-foot");
      ctx.el.append(head, bar, scroll, foot);
      let remote: DataResult | null = null;
      type Row = { cells: unknown[]; raw: unknown };
      let cols: { label: string; key: string | number; align: string }[] = [];
      let rows: Row[] = [];
      let view: Row[] = [];
      const ROW = 30;
      const virtual = () => view.length > 150;

      const load = () => {
        const given = ctx.p<unknown[]>("columns");
        let data: unknown = ctx.raw("source") !== undefined && ctx.raw("rows") === undefined ? remote?.value : ctx.p("rows");
        if (data && typeof data === "object" && !Array.isArray(data) && Array.isArray((data as { rows?: unknown }).rows)) data = (data as { rows: unknown[] }).rows;
        const list = Array.isArray(data) ? data.slice(0, 5000) : [];
        const objs = list.length > 0 && list.every((r) => r && typeof r === "object" && !Array.isArray(r));
        const keys = objs ? [...new Set(list.flatMap((r) => Object.keys(r as object)))].slice(0, 30) : [];
        cols = given.length
          ? given.slice(0, 30).map((c, i) => {
              const o = c && typeof c === "object" ? (c as Record<string, unknown>) : null;
              return { label: String(o ? (o.label ?? o.key ?? "") : c), key: objs ? String(o ? (o.key ?? o.label) : c) : i, align: String(o?.align ?? "") };
            })
          : objs ? keys.map((k) => ({ label: k, key: k, align: "" })) : Array.from({ length: Math.max(0, ...list.map((r) => (Array.isArray(r) ? r.length : 1))) }, (_, i) => ({ label: `Column ${i + 1}`, key: i, align: "" }));
        rows = list.map((r) => ({ raw: r, cells: cols.map((c) => (objs ? (r as Record<string, unknown>)[c.key as string] : Array.isArray(r) ? r[c.key as number] : r)) }));
        for (const c of cols) if (!c.align && rows.slice(0, 20).every((r) => typeof r.cells[cols.indexOf(c)] === "number" || r.cells[cols.indexOf(c)] === undefined)) c.align = "end";
      };
      const shown = (v: unknown) => (typeof v === "number" ? (Number.isFinite(v) ? (Number.isInteger(v) ? v.toLocaleString() : v.toLocaleString(undefined, { maximumFractionDigits: 2 })) : "—") : v === null || v === undefined ? "" : typeof v === "object" ? JSON.stringify(v) : String(v));
      const cell = (a: unknown, b: unknown, dir: number) => {
        const x = typeof a === "number" || typeof b === "number" ? num(a, -Infinity) - num(b, -Infinity) : String(a ?? "").localeCompare(String(b ?? ""), undefined, { numeric: true });
        return (Number.isNaN(x) ? 0 : x) * dir;
      };
      const paint = () => {
        const sort = ctx.get(`${ctx.key}_sort`) as { col: number; dir: number } | null;
        const q = String(ctx.get(`${ctx.key}_q`) ?? "").toLowerCase();
        view = q ? rows.filter((r) => r.cells.some((c) => shown(c).toLowerCase().includes(q))) : rows.slice();
        if (sort && cols[sort.col]) view.sort((a, b) => cell(a.cells[sort.col], b.cells[sort.col], sort.dir));
        thead.replaceChildren();
        const tr = h("tr");
        cols.forEach((c, i) => {
          const th = h("th", c.align === "end" ? "is-end" : "", undefined, { scope: "col" });
          if (ctx.p<boolean>("sortable")) {
            const b = button(c.label, "gu-th", () => {
              const cur = ctx.get(`${ctx.key}_sort`) as { col: number; dir: number } | null;
              ctx.set(`${ctx.key}_sort`, cur?.col === i ? (cur.dir === 1 ? { col: i, dir: -1 } : null) : { col: i, dir: 1 });
            });
            if (sort?.col === i) {
              b.append(h("span", "gu-sort", sort.dir === 1 ? "▲" : "▼"));
              th.setAttribute("aria-sort", sort.dir === 1 ? "ascending" : "descending");
            }
            th.append(b);
          } else th.textContent = c.label;
          tr.append(th);
        });
        thead.append(tr);
        window.cancelAnimationFrame(frame);
        frame = requestAnimationFrame(fill);
        const all = rows.length;
        foot.textContent = !all ? "" : view.length === all ? `${all} row${all === 1 ? "" : "s"}` : `${view.length} of ${all} rows`;
        foot.hidden = !all;
      };
      let frame = 0;
      const fill = () => {
        tbody.replaceChildren();
        if (!view.length) {
          const tr = h("tr");
          tr.append(h("td", "gu-empty", ctx.p<string>("empty"), { colspan: Math.max(1, cols.length) }));
          tbody.append(tr);
          return;
        }
        const useVirtual = virtual();
        const first = useVirtual ? Math.max(0, Math.floor(scroll.scrollTop / ROW) - 8) : 0;
        const last = useVirtual ? Math.min(view.length, first + Math.ceil(scroll.clientHeight / ROW) + 16) : view.length;
        if (useVirtual && first > 0) {
          const pad = h("tr", "gu-pad");
          pad.style.height = `${first * ROW}px`;
          tbody.append(pad);
        }
        for (let i = first; i < last; i++) {
          const r = view[i];
          const tr = h("tr", ctx.p<boolean>("selectable") ? "is-pick" : "");
          if (sel() === rows.indexOf(r)) tr.classList.add("is-selected");
          r.cells.forEach((c, j) => tr.append(h("td", cols[j]?.align === "end" ? "is-end" : "", shown(c))));
          if (ctx.p<boolean>("selectable")) {
            tr.tabIndex = 0;
            const pick = () => {
              const at = rows.indexOf(r);
              ctx.set(ctx.key, sel() === at ? null : at);
              ctx.emit("select", { row: r.raw, index: at });
            };
            tr.addEventListener("click", pick);
            tr.addEventListener("keydown", (e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), pick()));
          }
          tbody.append(tr);
        }
        if (useVirtual && last < view.length) {
          const pad = h("tr", "gu-pad");
          pad.style.height = `${(view.length - last) * ROW}px`;
          tbody.append(pad);
        }
      };
      scroll.addEventListener("scroll", () => virtual() && (cancelAnimationFrame(frame), (frame = requestAnimationFrame(fill))), { passive: true });
      ctx.onCleanup(() => cancelAnimationFrame(frame));
      search.addEventListener("input", () => ctx.set(`${ctx.key}_q`, search.value));
      ctx.effect(() => {
        title.textContent = ctx.p<string>("title");
        title.hidden = !title.textContent;
        scroll.style.maxHeight = `${ctx.p<number>("maxHeight")}px`;
        ctx.el.classList.toggle("is-compact", ctx.p<boolean>("compact"));
        bar.hidden = !ctx.p<boolean>("filter");
        if (search.value !== String(ctx.get(`${ctx.key}_q`) ?? "")) search.value = String(ctx.get(`${ctx.key}_q`) ?? "");
        load();
        void sel();
        paint();
      });
      if (ctx.raw("source") !== undefined) {
        ctx.data(ctx.raw("source"), undefined, 0, (r) => {
          remote = r;
          const fresh = dataNote(r);
          note.replaceWith(fresh);
          note = fresh;
          load();
          paint();
        });
      }
      ctx.exporter(() => [cols.map((c) => c.label), ...view.map((r) => r.cells)]);
    },
  }),
  define({
    type: "compare",
    binds: true,
    events: ["select"],
    props: { options: arr(), rows: arr(), title: str("", 200), score: bool(true), unit: obj() },
    example: { type: "compare", options: ["Plan A", "Plan B", "Plan C"], rows: [{ label: "Price / mo", values: [9, 14, 12], better: "low" }, { label: "Storage GB", values: [50, 200, 100], better: "high" }, { label: "Support", values: ["Email", "24/7", "Chat"] }] },
    render(ctx) {
      ctx.el.classList.add("gu-table-wrap");
      const pick = bound<number | null>(ctx, null);
      const scroll = h("div", "gu-scroll");
      const table = h("table", "gu-table gu-compare");
      scroll.append(table);
      ctx.el.append(scroll);
      ctx.effect(() => {
        const options = ctx.p<unknown[]>("options").map(String).slice(0, 8);
        const rows = ctx.p<{ label?: unknown; values?: unknown[]; better?: string; weight?: number }[]>("rows").slice(0, 40);
        const wins = options.map(() => 0);
        table.replaceChildren();
        const thead = h("thead");
        const hr = h("tr");
        hr.append(h("th", "", ctx.p<string>("title")));
        options.forEach((o, i) => {
          const th = h("th", pick() === i ? "is-picked" : "");
          th.append(button(o, "gu-th", () => {
            ctx.set(ctx.key, pick() === i ? null : i);
            ctx.emit("select", { option: o, index: i });
          }));
          hr.append(th);
        });
        thead.append(hr);
        const body = h("tbody");
        for (const r of rows) {
          const vals = (r.values ?? []).slice(0, options.length);
          const nums = vals.map((v) => (typeof v === "number" ? v : NaN));
          const best = r.better === "high" ? Math.max(...nums.filter(Number.isFinite)) : r.better === "low" ? Math.min(...nums.filter(Number.isFinite)) : NaN;
          const tr = h("tr");
          tr.append(h("th", "gu-row-head", ctx.text(r.label), { scope: "row" }));
          options.forEach((_, i) => {
            const v = vals[i];
            const win = Number.isFinite(best) && nums[i] === best;
            if (win) wins[i] += num(r.weight, 1);
            const td = h("td", `${win ? "is-best" : ""}${pick() === i ? " is-picked" : ""}`, typeof v === "number" ? v.toLocaleString(undefined, { maximumFractionDigits: 2 }) : v === true ? "Yes" : v === false ? "No" : String(v ?? "—"));
            if (win) td.setAttribute("aria-label", `${td.textContent}, best`);
            tr.append(td);
          });
          body.append(tr);
        }
        if (ctx.p<boolean>("score") && rows.some((r) => r.better)) {
          const top = Math.max(...wins);
          const tr = h("tr", "gu-total");
          tr.append(h("th", "gu-row-head", "Best on", { scope: "row" }));
          wins.forEach((w) => tr.append(h("td", w === top && top > 0 ? "is-best" : "", `${w} of ${rows.filter((r) => r.better).length}`)));
          body.append(tr);
        }
        table.append(thead, body);
      });
      ctx.exporter(() => ({ options: ctx.p("options"), rows: ctx.p("rows") }));
    },
  }),
  define({
    type: "stat",
    props: { items: arr(), cols: nump(0, 0, 6) },
    example: { type: "stat", items: [{ label: "Income", value: 28000, prefix: "NPR " }, { label: "Spent", value: 18500, prefix: "NPR " }, { label: "Left", value: 9500, tone: "good" }] },
    render(ctx) {
      ctx.el.classList.add("gu-stats");
      ctx.effect(() => {
        const items = ctx.p<Record<string, unknown>[]>("items").slice(0, 12);
        ctx.el.style.setProperty("--cols", String(ctx.p<number>("cols") || Math.min(items.length, 4) || 1));
        ctx.el.replaceChildren(
          ...items.map((it) => {
            const box = h("div", "gu-stat");
            const t = String(it.tone ?? "");
            box.append(h("span", "gu-metric-label", String(it.label ?? "")), h("span", "gu-metric-value", `${it.prefix ?? ""}${typeof it.value === "number" ? it.value.toLocaleString(undefined, { maximumFractionDigits: 2 }) : String(it.value ?? "—")}${it.unit ? ` ${it.unit}` : ""}`));
            if (it.note) {
              const n = h("span", "gu-metric-note", String(it.note));
              if (TONES.includes(t as (typeof TONES)[number]) && t !== "neutral") n.dataset.tone = t;
              box.append(n);
            }
            return box;
          }),
        );
      });
    },
  }),
];

