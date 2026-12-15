// Mini applications that calculate locally: calculators built from controls,
// expressions and outputs (with budget, savings, loan, percentage, project
// and unit presets), timers, a stopwatch, a pomodoro cycle and a function
// plotter. None of them ever asks Muse anything.
import "../styles/base.css";
import "../styles/charts.css";
import "../styles/calc.css";
import { safeKey } from "../core/clean";
import { define } from "../core/registry";
import { any, arr, bool, en, num as nump, obj, str } from "../core/schemas";
import type { Ctx, Node } from "../core/types";
import { evaluate } from "../expressions/evaluator";
import { button, clamp, h, s } from "../render/dom";
import { niceTicks, path, short, svgRoot } from "./chartkit";
import { bound, num } from "./shared";

type Input = { id: string; label?: string; kind?: string; min?: number; max?: number; step?: number; value?: unknown; unit?: string; prefix?: string; options?: unknown[] };
type Output = { label: string; expr: string; prefix?: string; unit?: string; places?: number; tone?: string; note?: string; big?: boolean };
type Config = { inputs: Input[]; outputs: Output[]; chart?: Record<string, unknown>; text?: string };

let serial = 0;
const node = (type: string, props: Record<string, unknown>, children: Node[] = []): Node => ({ type, id: `c${(++serial).toString(36)}`, props, children, on: {}, path: `calc.${serial}` });

const C = (v: unknown) => (typeof v === "string" ? v : "");

const UNITS: Record<string, [string, number][]> = {
  length: [["metre", 1], ["kilometre", 1000], ["centimetre", 0.01], ["mile", 1609.344], ["foot", 0.3048], ["inch", 0.0254]],
  mass: [["kilogram", 1], ["gram", 0.001], ["pound", 0.45359237], ["ounce", 0.028349523]],
  volume: [["litre", 1], ["millilitre", 0.001], ["gallon (US)", 3.785411784], ["cup (US)", 0.2365882365]],
  speed: [["m/s", 1], ["km/h", 0.2777778], ["mph", 0.44704], ["knot", 0.5144444]],
  data: [["byte", 1], ["kilobyte", 1000], ["megabyte", 1e6], ["gigabyte", 1e9], ["KiB", 1024], ["MiB", 1048576], ["GiB", 1073741824]],
  time: [["second", 1], ["minute", 60], ["hour", 3600], ["day", 86400], ["week", 604800]],
};

/** What each preset is: its inputs, results and chart, from a few options. */
function preset(name: string, o: Record<string, unknown>, ns: string): Config | null {
  const cur = C(o.currency);
  const k = (id: string) => ns + id;
  const val = (id: string, d: number) => (typeof (o.values as Record<string, unknown> | undefined)?.[id] === "number" ? ((o.values as Record<string, number>)[id]) : d);
  if (name === "budget") {
    const income = val("income", 28000);
    return {
      inputs: [
        { id: k("income"), label: "Income", min: 0, max: Math.max(100000, income * 3), step: 500, value: income, prefix: cur },
        { id: k("expenses"), label: "Expenses", min: 0, max: Math.max(100000, income * 3), step: 500, value: val("expenses", 18500), prefix: cur },
      ],
      outputs: [
        { label: "Remaining", expr: `${k("income")} - ${k("expenses")}`, prefix: cur, big: true, tone: `${k("income")} - ${k("expenses")} >= 0 ? "good" : "bad"` },
        { label: "Savings rate", expr: `${k("income")} > 0 ? (${k("income")} - ${k("expenses")}) / ${k("income")} * 100 : 0`, unit: "%", places: 1 },
      ],
      chart: { type: "chart", variant: "donut", height: 170, center: `{{ round(${k("income")} > 0 ? (${k("income")} - ${k("expenses")}) / ${k("income")} * 100 : 0) }}% saved`, data: [["Spent", `{{ min(${k("expenses")}, ${k("income")}) }}`], ["Left", `{{ max(${k("income")} - ${k("expenses")}, 0) }}`]] },
    };
  }
  if (name === "savings") {
    const a = ["start", "monthly", "rate", "years"].map(k);
    return {
      inputs: [
        { id: a[0], label: "Starting amount", min: 0, max: 1000000, step: 1000, value: val("start", 10000), prefix: cur },
        { id: a[1], label: "Saved each month", min: 0, max: 100000, step: 100, value: val("monthly", 500), prefix: cur },
        { id: a[2], label: "Yearly return", min: 0, max: 20, step: 0.1, value: val("rate", 6), unit: "%" },
        { id: a[3], label: "Years", min: 1, max: 40, step: 1, value: val("years", 10) },
      ],
      outputs: [
        { label: "In the end", expr: `round(grow(${a[0]}, ${a[1]}, ${a[2]}, ${a[3]}))`, prefix: cur, big: true },
        { label: "You put in", expr: `${a[0]} + ${a[1]} * ${a[3]} * 12`, prefix: cur },
        { label: "Growth", expr: `round(grow(${a[0]}, ${a[1]}, ${a[2]}, ${a[3]})) - (${a[0]} + ${a[1]} * ${a[3]} * 12)`, prefix: cur, tone: '"good"' },
      ],
      chart: { type: "chart", variant: "area", height: 190, data: `{{ growth(${a[0]}, ${a[1]}, ${a[2]}, ${a[3]}) }}`, prefix: cur, smooth: true },
    };
  }
  if (name === "loan") {
    const a = ["amount", "rate", "years"].map(k);
    return {
      inputs: [
        { id: a[0], label: "Loan amount", min: 0, max: 5000000, step: 5000, value: val("amount", 250000), prefix: cur },
        { id: a[1], label: "Yearly interest", min: 0, max: 30, step: 0.1, value: val("rate", 7.5), unit: "%" },
        { id: a[2], label: "Years", min: 1, max: 40, step: 1, value: val("years", 15) },
      ],
      outputs: [
        { label: "Monthly payment", expr: `round(pmt(${a[1]}, ${a[2]}, ${a[0]}))`, prefix: cur, big: true },
        { label: "Total paid", expr: `round(pmt(${a[1]}, ${a[2]}, ${a[0]}) * ${a[2]} * 12)`, prefix: cur },
        { label: "Interest", expr: `round(pmt(${a[1]}, ${a[2]}, ${a[0]}) * ${a[2]} * 12 - ${a[0]})`, prefix: cur, tone: '"wait"' },
      ],
      chart: { type: "chart", variant: "area", height: 170, data: `{{ amortize(${a[1]}, ${a[2]}, ${a[0]}) }}`, prefix: cur },
    };
  }
  if (name === "percent") {
    const m = k("mode");
    const a = k("a");
    const b = k("b");
    return {
      inputs: [
        { id: m, kind: "segmented", options: [{ label: "A% of B", value: "of" }, { label: "A is what % of B", value: "pct" }, { label: "A to B change", value: "change" }], value: "of" },
        { id: a, label: "A", kind: "number", value: val("a", 15) },
        { id: b, label: "B", kind: "number", value: val("b", 240) },
      ],
      outputs: [{ label: "Result", expr: `${m} == "of" ? of(${a}, ${b}) : ${m} == "pct" ? pct(${a}, ${b}) : change(${a}, ${b})`, unit: `${m} == "of" ? "" : "%"`, places: 2, big: true }],
    };
  }
  if (name === "estimator") {
    const a = ["features", "complexity", "hours", "people"].map(k);
    return {
      inputs: [
        { id: a[0], label: "Features", min: 1, max: 80, step: 1, value: val("features", 12) },
        { id: a[1], label: "Complexity (1 simple – 5 hard)", min: 1, max: 5, step: 1, value: val("complexity", 3) },
        { id: a[2], label: "Working hours per day", min: 1, max: 12, step: 0.5, value: val("hours", 5) },
        { id: a[3], label: "People", min: 1, max: 12, step: 1, value: val("people", 1) },
      ],
      outputs: [
        { label: "Working days", expr: `ceil(${a[0]} * ${a[1]} * 4 / (${a[2]} * ${a[3]}))`, big: true },
        { label: "Calendar weeks", expr: `ceil(ceil(${a[0]} * ${a[1]} * 4 / (${a[2]} * ${a[3]})) / 5)`, unit: "wk" },
        { label: "Effort", expr: `${a[0]} * ${a[1]} * 4`, unit: "hours" },
      ],
      text: "Rule of thumb: about 4 hours per feature per complexity point. Change the numbers to match your pace.",
    };
  }
  if (name === "converter") {
    const cat = C(o.category) in UNITS || C(o.category) === "temperature" ? C(o.category) : "length";
    const v = k("value");
    const f = k("from");
    const t = k("to");
    if (cat === "temperature") {
      const base = `(${f} == "C" ? ${v} : ${f} == "F" ? (${v} - 32) * 5 / 9 : ${v} - 273.15)`;
      const opts = ["C", "F", "K"];
      return {
        inputs: [{ id: v, label: "Value", kind: "number", value: val("value", 20) }, { id: f, label: "From", kind: "select", options: opts, value: "C" }, { id: t, label: "To", kind: "select", options: opts, value: "F" }],
        outputs: [{ label: "Result", expr: `${t} == "C" ? ${base} : ${t} == "F" ? ${base} * 9 / 5 + 32 : ${base} + 273.15`, places: 2, big: true, unit: t }],
      };
    }
    const list = UNITS[cat];
    const opts = list.map(([label, factor]) => ({ label, value: factor }));
    return {
      inputs: [{ id: v, label: "Value", kind: "number", value: val("value", 1) }, { id: f, label: "From", kind: "select", options: opts, value: list[1][1] }, { id: t, label: "To", kind: "select", options: opts, value: list[0][1] }],
      outputs: [{ label: "Result", expr: `${v} * ${f} / ${t}`, places: 4, big: true }],
    };
  }
  return null;
}

function inputNode(i: Input): Node {
  const common = { id: i.id, label: i.label ?? "", value: i.value };
  const kind = i.kind ?? (i.options ? "select" : "slider");
  if (kind === "number") return { ...node("number", { label: i.label ?? "", value: i.value ?? 0, min: i.min ?? -1e12, max: i.max ?? 1e12, step: i.step ?? 1 }), id: i.id };
  if (kind === "select") return { ...node("select", { label: i.label ?? "", options: i.options ?? [], value: i.value }), id: i.id };
  if (kind === "segmented") return { ...node("segmented", { options: i.options ?? [], value: i.value }), id: i.id };
  if (kind === "toggle" || kind === "checkbox") return { ...node(kind, { label: i.label ?? "", value: i.value === true }), id: i.id };
  return { ...node("slider", { label: i.label ?? "", min: i.min ?? 0, max: i.max ?? 100, step: i.step ?? 1, value: common.value ?? 0, unit: i.unit ?? "", prefix: i.prefix ?? "" }), id: i.id };
}

const timeText = (ms: number, tenths = false) => {
  const t = Math.max(0, ms);
  const m = Math.floor(t / 60000);
  const sec = Math.floor((t % 60000) / 1000);
  return `${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}${tenths ? `.${Math.floor((t % 1000) / 100)}` : ""}`;
};

/** Seconds ticking down or up, kept as timestamps so leaving and coming back loses nothing. */
type Clock = { acc: number; at: number | null };
const clockNow = (c: Clock) => c.acc + (c.at ? Date.now() - c.at : 0);

function dial(ctx: Ctx, ring: boolean) {
  const big = h("div", "gu-dial-time", "00:00", { role: "timer" });
  const row = h("div", "gu-panel-row");
  if (ring) ctx.el.classList.add("is-ring");
  const holder = h("div", "gu-dial");
  holder.append(big);
  ctx.el.append(holder, row);
  return { big, row, holder };
}

export const defs = [
  define({
    type: "calc",
    props: { preset: en(["custom", "budget", "savings", "loan", "percent", "estimator", "converter"]), inputs: arr(), outputs: arr(), chart: obj(), text: str("", 600), currency: str("", 8), category: str("length", 20), values: obj(), ns: str("", 12), title: str("", 160) },
    example: { type: "calc", preset: "budget", currency: "NPR " },
    render(ctx) {
      const name = ctx.p<string>("preset");
      const ns = ctx.p<string>("ns");
      const raw = { currency: ctx.p("currency"), category: ctx.p("category"), values: ctx.p("values") };
      const config: Config = name === "custom" ? { inputs: ctx.p<Input[]>("inputs"), outputs: ctx.p<Output[]>("outputs"), chart: ctx.p("chart"), text: ctx.p<string>("text") } : (preset(name, raw, ns) ?? { inputs: [], outputs: [] });
      ctx.el.classList.add("gu-calc");
      const kids: Node[] = [];
      const inputs = config.inputs.filter((i) => i && safeKey(i.id)).slice(0, 12);
      const fields = node("vstack", {}, inputs.map(inputNode));
      const results = node("grid", { cols: Math.min(3, Math.max(1, config.outputs.length)), fit: "auto" }, config.outputs.slice(0, 8).map((o) => {
        const wrapped = (e: string) => (/^["{]/.test(e) ? `{{ ${e} }}` : `{{ ${e} }}`);
        return node("metric", { label: o.label, value: wrapped(o.expr), prefix: o.prefix ?? "", unit: o.unit && /[=?]/.test(o.unit) ? wrapped(o.unit) : (o.unit ?? ""), places: o.places ?? -1, size: o.big ? "md" : "sm", tone: o.tone ? wrapped(o.tone) : "neutral", note: o.note ?? "" });
      }));
      kids.push(fields, results);
      if (config.chart && typeof config.chart.type === "string") kids.push(node(String(config.chart.type), { ...config.chart, type: undefined }));
      if (config.text) kids.push(node("text", { text: config.text, size: "sm" }));
      const top = node("vstack", {}, kids);
      ctx.mount([top], ctx.el);
    },
  }),
  define({
    type: "timer",
    binds: true,
    events: ["done"],
    props: { seconds: nump(300, 1, 86400), label: str("", 80), autostart: bool(false) },
    example: { type: "timer", seconds: 300, label: "Tea" },
    render(ctx) {
      const total = () => ctx.p<number>("seconds") * 1000;
      const st = bound<Clock & { fired?: boolean }>(ctx, { acc: 0, at: null });
      ctx.el.classList.add("gu-clock");
      const { big, row } = dial(ctx, false);
      const label = h("div", "gu-dial-label");
      ctx.el.prepend(label);
      const go = button("Start", "gu-btn", () => {
        const c = st();
        if (c.at) ctx.set(ctx.key, { acc: clockNow(c), at: null });
        else ctx.set(ctx.key, { acc: c.acc >= total() ? 0 : c.acc, at: Date.now() });
      }, { "data-kind": "primary" });
      const reset = button("Reset", "gu-btn", () => ctx.set(ctx.key, { acc: 0, at: null }), { "data-kind": "quiet" });
      row.append(go, reset);
      const tick = () => {
        const c = st();
        const left = total() - clockNow(c);
        big.textContent = timeText(left);
        if (left <= 0 && c.at) {
          ctx.set(ctx.key, { acc: total(), at: null, fired: true });
          ctx.emit("done");
        }
      };
      ctx.every(250, tick);
      ctx.onVisible(tick);
      ctx.effect(() => {
        const c = st();
        label.textContent = ctx.p<string>("label");
        label.hidden = !label.textContent;
        go.textContent = c.at ? "Pause" : c.acc > 0 && c.acc < total() ? "Resume" : "Start";
        big.textContent = timeText(total() - clockNow(c));
        ctx.el.classList.toggle("is-done", !c.at && c.acc >= total());
      });
      if (ctx.p<boolean>("autostart") && !st().at && !st().acc) ctx.set(ctx.key, { acc: 0, at: Date.now() });
    },
  }),
  define({
    type: "stopwatch",
    binds: true,
    props: { label: str("", 80) },
    example: { type: "stopwatch" },
    render(ctx) {
      const st = bound<Clock & { laps?: number[] }>(ctx, { acc: 0, at: null, laps: [] });
      ctx.el.classList.add("gu-clock");
      const { big, row } = dial(ctx, false);
      const laps = h("ol", "gu-laps");
      ctx.el.append(laps);
      const go = button("Start", "gu-btn", () => {
        const c = st();
        ctx.set(ctx.key, c.at ? { ...c, acc: clockNow(c), at: null } : { ...c, at: Date.now() });
      }, { "data-kind": "primary" });
      const lap = button("Lap", "gu-btn", () => {
        const c = st();
        if (c.at) ctx.set(ctx.key, { ...c, laps: [...(c.laps ?? []), clockNow(c)].slice(-30) });
      }, { "data-kind": "quiet" });
      const reset = button("Reset", "gu-btn", () => ctx.set(ctx.key, { acc: 0, at: null, laps: [] }), { "data-kind": "quiet" });
      row.append(go, lap, reset);
      const tick = () => (big.textContent = timeText(clockNow(st()), true));
      ctx.every(100, tick);
      ctx.onVisible(tick);
      ctx.effect(() => {
        const c = st();
        go.textContent = c.at ? "Pause" : c.acc ? "Resume" : "Start";
        lap.disabled = !c.at;
        tick();
        laps.replaceChildren(...(c.laps ?? []).map((t, i, all) => h("li", "", `Lap ${i + 1}  ${timeText(t, true)}  (+${timeText(t - (all[i - 1] ?? 0), true)})`)).reverse());
      });
    },
  }),
  define({
    type: "pomodoro",
    binds: true,
    events: ["done"],
    props: { focus: nump(25, 1, 180), short: nump(5, 1, 60), long: nump(15, 1, 120), every: nump(4, 2, 8) },
    example: { type: "pomodoro", focus: 25, short: 5 },
    render(ctx) {
      type S = Clock & { phase: "focus" | "short" | "long"; count: number };
      const st = bound<S>(ctx, { acc: 0, at: null, phase: "focus", count: 0 });
      ctx.el.classList.add("gu-clock");
      const { big, row } = dial(ctx, true);
      const phaseEl = h("div", "gu-dial-label");
      const meta = h("div", "gu-hint");
      ctx.el.prepend(phaseEl);
      ctx.el.append(meta);
      const len = (p: string) => ctx.p<number>(p === "focus" ? "focus" : p === "short" ? "short" : "long") * 60000;
      const go = button("Start", "gu-btn", () => {
        const c = st();
        ctx.set(ctx.key, c.at ? { ...c, acc: clockNow(c), at: null } : { ...c, at: Date.now() });
      }, { "data-kind": "primary" });
      const skip = button("Skip", "gu-btn", () => advance(false), { "data-kind": "quiet" });
      const reset = button("Reset", "gu-btn", () => ctx.set(ctx.key, { acc: 0, at: null, phase: "focus", count: 0 }), { "data-kind": "quiet" });
      row.append(go, skip, reset);
      const advance = (finished: boolean) => {
        const c = st();
        const count = c.phase === "focus" && finished ? c.count + 1 : c.count;
        const next = c.phase === "focus" ? (count % ctx.p<number>("every") === 0 && count > 0 ? "long" : "short") : "focus";
        ctx.set(ctx.key, { acc: 0, at: null, phase: next, count });
        if (finished) ctx.emit("done", { phase: c.phase });
      };
      const tick = () => {
        const c = st();
        const left = len(c.phase) - clockNow(c);
        big.textContent = timeText(left);
        const ratio = clamp(1 - left / len(c.phase), 0, 1);
        ctx.el.style.setProperty("--ratio", `${ratio * 360}deg`);
        if (left <= 0 && c.at) advance(true);
      };
      ctx.every(250, tick);
      ctx.onVisible(tick);
      ctx.effect(() => {
        const c = st();
        phaseEl.textContent = c.phase === "focus" ? "Focus" : c.phase === "short" ? "Short break" : "Long break";
        ctx.el.dataset.phase = c.phase;
        go.textContent = c.at ? "Pause" : c.acc ? "Resume" : "Start";
        meta.textContent = `${c.count} focus session${c.count === 1 ? "" : "s"} done`;
        tick();
      });
    },
  }),
  define({
    type: "plot",
    props: { exprs: arr(), expr: str("", 200), xmin: nump(-10), xmax: nump(10), ymin: any(), ymax: any(), params: arr(), height: nump(220, 120, 500), title: str("", 160), names: arr() },
    example: { type: "plot", expr: "a * sin(x / b)", xmin: -10, xmax: 10, params: [{ id: "a", label: "Amplitude", min: 0, max: 5, value: 2, step: 0.1 }, { id: "b", label: "Wavelength", min: 0.5, max: 5, value: 1.5, step: 0.1 }] },
    render(ctx) {
      ctx.el.classList.add("gu-calc");
      const params = ctx.p<Input[]>("params").filter((p) => p && safeKey(p.id)).slice(0, 6);
      const controls = node("grid", { cols: Math.min(3, Math.max(1, params.length)), fit: "auto" }, params.map(inputNode));
      const plot = h("div", "gu-plot");
      ctx.el.append(plot);
      if (params.length) ctx.mount([controls], ctx.el);
      ctx.el.append(h("p", "gu-hint", ""));
      const tipText = ctx.el.lastElementChild as HTMLElement;
      let last: { xs: number[]; lines: number[][] } = { xs: [], lines: [] };
      const draw = () => {
        const w = Math.max(160, plot.clientWidth || 320);
        const H = ctx.p<number>("height");
        const x0 = ctx.p<number>("xmin");
        const x1 = Math.max(x0 + 0.001, ctx.p<number>("xmax"));
        const list = [ctx.p<string>("expr"), ...ctx.p<unknown[]>("exprs").map(String)].filter(Boolean).slice(0, 4);
        const N = 200;
        const xs = Array.from({ length: N + 1 }, (_, i) => x0 + ((x1 - x0) * i) / N);
        const lines = list.map((src) => xs.map((x) => {
          const v = evaluate(src, { get: (n) => (n === "x" ? x : ctx.get(n)), has: (n) => n === "x" || ctx.widget.state.has(n) });
          return typeof v === "number" && Number.isFinite(v) ? v : NaN;
        }));
        last = { xs, lines };
        const all = lines.flat().filter(Number.isFinite);
        const yLo = ctx.raw("ymin") === undefined ? Math.min(...all, 0) : num(ctx.p("ymin"));
        const yHi = ctx.raw("ymax") === undefined ? Math.max(...all, 0.001) : num(ctx.p("ymax"));
        const ticks = niceTicks(yLo, yHi, 4);
        const top = ticks[ticks.length - 1];
        const bot = ticks[0];
        const left = Math.max(...ticks.map((t) => short(t).length)) * 6.4 + 12;
        const iw = w - left - 12;
        const ih = H - 26;
        const X = (x: number) => left + ((x - x0) / (x1 - x0)) * iw;
        const Y = (y: number) => 6 + ih - ((clamp(y, bot - (top - bot), top + (top - bot)) - bot) / (top - bot || 1)) * ih;
        const svg = svgRoot(w, H, `Plot of ${list.join(", ")}`);
        const add = (tag: "line" | "text" | "path", a: Record<string, string | number | undefined>, t?: string) => {
          const n = s(tag, a);
          if (t !== undefined) n.textContent = t;
          svg.append(n);
        };
        for (const t of ticks) {
          add("line", { x1: left, x2: w - 12, y1: Y(t), y2: Y(t), class: "gu-grid" });
          add("text", { x: left - 6, y: Y(t) + 3.5, "text-anchor": "end", class: "gu-axis" }, short(t));
        }
        for (const t of niceTicks(x0, x1, 6).filter((v) => v >= x0 && v <= x1)) add("text", { x: X(t), y: H - 6, "text-anchor": "middle", class: "gu-axis" }, short(t));
        if (x0 < 0 && x1 > 0) add("line", { x1: X(0), x2: X(0), y1: 6, y2: 6 + ih, class: "gu-axis-line" });
        if (bot < 0 && top > 0) add("line", { x1: left, x2: w - 12, y1: Y(0), y2: Y(0), class: "gu-axis-line" });
        lines.forEach((ys, i) => {
          // Break the line where the value is not a number or leaps off the chart.
          let seg: [number, number][] = [];
          const flush = () => {
            if (seg.length > 1) add("path", { d: path(seg, false), class: "gu-line", stroke: `var(--gu-${(i % 8) + 1})` });
            seg = [];
          };
          ys.forEach((y, j) => (Number.isFinite(y) && Math.abs(y) < 1e9 && y >= bot - (top - bot) && y <= top + (top - bot) ? seg.push([X(xs[j]), Y(y)]) : flush()));
          flush();
        });
        plot.replaceChildren(svg);
        svg.addEventListener("pointermove", (e) => {
          const r = svg.getBoundingClientRect();
          const j = clamp(Math.round((((e.clientX - r.left) / r.width) * w - left) / iw * N), 0, N);
          tipText.textContent = `x = ${short(xs[j])}   ${lines.map((ys, k) => `${list[k]} = ${Number.isFinite(ys[j]) ? short(ys[j]) : "undefined"}`).join("   ")}`;
        });
      };
      ctx.effect(draw);
      const ro = new ResizeObserver(() => ctx.visible() && draw());
      ro.observe(plot);
      ctx.onCleanup(() => ro.disconnect());
      ctx.exporter(() => last.xs.map((x, i) => [x, ...last.lines.map((l) => l[i])]));
    },
  }),
];
