// Interactive controls. Each keeps its value in the widget's shared state
// under its bind key (its id by default), so anything else in the block can
// read it as `{{ name }}` and nothing needs to ask Muse again.
import "../styles/base.css";
import { define, getDef } from "../core/registry";
import { any, arr, bool, en, num as nump, str } from "../core/schemas";
import type { Ctx, Node } from "../core/types";
import { button, clamp, h, uid } from "../render/dom";
import { bound, field, num } from "./shared";

type Opt = { label: string; value: unknown };
function options(raw: unknown[]): Opt[] {
  return raw.slice(0, 60).map((o) => {
    if (o && typeof o === "object") {
      const x = o as Record<string, unknown>;
      return { label: String(x.label ?? x.value ?? ""), value: x.value ?? x.label };
    }
    return { label: String(o), value: o };
  });
}
const same = (a: unknown, b: unknown) => a === b || String(a) === String(b);

const kinds = ["default", "primary", "quiet", "danger"] as const;

/** Keys of every control inside a node tree. */
function keysIn(node: Node, into: string[]) {
  const def = getDef(node.type);
  if (def?.binds && node.type !== "tabs" && node.type !== "carousel" && node.type !== "expand" && node.type !== "table" && node.type !== "chart") {
    into.push(typeof node.props.bind === "string" ? node.props.bind : node.id);
  }
  for (const c of node.children) keysIn(c, into);
  for (const v of Object.values(node.props)) {
    if (!Array.isArray(v)) continue;
    for (const pane of v) {
      const kids = pane && typeof pane === "object" ? (pane as { children?: unknown }).children : undefined;
      if (Array.isArray(kids)) for (const k of kids) if (k && typeof k === "object" && "type" in k) keysIn(k as Node, into);
    }
  }
}

const textField = (ctx: Ctx, type: string, mode: "text" | "number" | "date" | "time" | "search") => {
  const id = uid("gu-in");
  const value = bound<unknown>(ctx, mode === "number" ? ctx.p<number>("value") : ctx.p<string>("value"));
  const input = h("input", "gu-input", undefined, { id, type });
  if (mode === "number") input.inputMode = "decimal";
  const box = field(ctx, input, id);
  ctx.el.append(box);
  input.addEventListener("input", () => {
    if (mode === "number") {
      const n = input.value.trim() === "" ? null : Number(input.value);
      input.setAttribute("aria-invalid", String(n !== null && !Number.isFinite(n)));
      if (n === null || Number.isFinite(n)) ctx.set(ctx.key, n === null ? null : clamp(n, ctx.p<number>("min"), ctx.p<number>("max")));
    } else ctx.set(ctx.key, input.value.slice(0, ctx.p<number>("max") || 500));
    ctx.emit("change", { value: ctx.get(ctx.key) });
  });
  if (mode === "number") input.addEventListener("change", () => (input.value = String(ctx.get(ctx.key) ?? "")));
  input.addEventListener("keydown", (e) => e.key === "Enter" && ctx.emit("submit", { value: ctx.get(ctx.key) }));
  ctx.effect(() => {
    const v = value();
    const shown = v === null || v === undefined ? "" : String(v);
    if (input.value !== shown && document.activeElement !== input) input.value = shown;
    input.placeholder = ctx.p<string>("placeholder");
    if (mode === "number") {
      input.min = String(ctx.p<number>("min"));
      input.max = String(ctx.p<number>("max"));
      input.step = String(ctx.p<number>("step"));
    }
    input.setAttribute("aria-label", ctx.p<string>("label") || ctx.p<string>("placeholder") || "Value");
  });
};

const base = { label: str("", 160), hint: str("", 300), disabled: bool(false) };

export const defs = [
  define({
    type: "button",
    reach: "privileged",
    events: ["click"],
    props: { label: str("Button", 120), kind: en(kinds), disabled: bool(false), pressed: any() },
    example: { type: "button", label: "Reset", kind: "quiet", do: { reset: true } },
    render(ctx) {
      const b = button("", "gu-btn", (e) => {
        if (e.isTrusted) ctx.emit("click");
      });
      ctx.el.append(b);
      ctx.effect(() => {
        b.textContent = ctx.p<string>("label");
        b.dataset.kind = ctx.p<string>("kind");
        b.disabled = ctx.p<boolean>("disabled");
        const pressed = ctx.raw("pressed");
        if (pressed !== undefined) b.setAttribute("aria-pressed", String(!!ctx.p("pressed")));
      });
    },
  }),
  define({
    type: "buttons",
    events: ["click"],
    props: { items: arr(), kind: en(kinds) },
    example: { type: "buttons", items: ["Week", "Month", "Year"], on: { click: [{ set: "range", to: "{{ value }}" }] } },
    render(ctx) {
      const row = h("div", "gu-group", undefined, { role: "group" });
      ctx.el.append(row);
      ctx.effect(() => {
        row.replaceChildren(
          ...options(ctx.p("items")).map((o, index) => {
            const b = button(o.label, "gu-btn", (e) => e.isTrusted && ctx.emit("click", { value: o.value, label: o.label, index }));
            b.dataset.kind = ctx.p<string>("kind");
            return b;
          }),
        );
      });
    },
  }),
  define({
    type: "slider",
    binds: true,
    events: ["change"],
    props: { ...base, min: nump(0), max: nump(100), step: nump(1, 0.0001), value: nump(0), unit: str("", 12), prefix: str("", 12), places: nump(-1, -1, 6) },
    example: { type: "slider", id: "income", label: "Income", min: 0, max: 100000, step: 500, value: 28000, prefix: "NPR " },
    render(ctx) {
      const id = uid("gu-sl");
      const value = bound(ctx, ctx.p<number>("value"));
      const input = h("input", "gu-range", undefined, { id, type: "range" });
      const out = h("output", "", undefined, { for: id });
      const box = field(ctx, input, id, out);
      ctx.el.append(box);
      input.addEventListener("input", () => {
        ctx.set(ctx.key, Number(input.value));
        ctx.emit("change", { value: Number(input.value) });
      });
      ctx.effect(() => {
        const min = ctx.p<number>("min");
        const max = Math.max(min + 0.0001, ctx.p<number>("max"));
        input.min = String(min);
        input.max = String(max);
        input.step = String(ctx.p<number>("step"));
        input.disabled = ctx.p<boolean>("disabled");
        const v = clamp(num(value(), min), min, max);
        input.value = String(v);
        input.style.setProperty("--pct", `${((v - min) / (max - min)) * 100}%`);
        const places = ctx.p<number>("places");
        const text = places >= 0 ? v.toFixed(places) : v.toLocaleString(undefined, { maximumFractionDigits: 2 });
        const unit = ctx.p<string>("unit");
        out.textContent = `${ctx.p<string>("prefix")}${text}${unit ? (unit.length <= 2 ? "" : " ") + unit : ""}`;
        input.setAttribute("aria-valuetext", out.textContent);
      });
    },
  }),
  define({
    type: "range",
    binds: true,
    events: ["change"],
    props: { ...base, min: nump(0), max: nump(100), step: nump(1, 0.0001), low: nump(20), high: nump(80), unit: str("", 12), prefix: str("", 12) },
    example: { type: "range", id: "band", label: "Price", min: 0, max: 500, low: 100, high: 300, prefix: "$" },
    render(ctx) {
      const value = bound<number[]>(ctx, [ctx.p<number>("low"), ctx.p<number>("high")]);
      const wrap = h("div", "gu-duo");
      const track = h("div", "gu-duo-track");
      const fill = h("div", "gu-duo-fill");
      track.append(fill);
      const a = h("input", "gu-range", undefined, { type: "range", "aria-label": "Lowest" });
      const b = h("input", "gu-range", undefined, { type: "range", "aria-label": "Highest" });
      wrap.append(track, a, b);
      const out = h("output");
      const id = uid("gu-rg");
      a.id = id;
      const box = field(ctx, wrap, id, out);
      ctx.el.append(box);
      const write = () => {
        const lo = Math.min(Number(a.value), Number(b.value));
        const hi = Math.max(Number(a.value), Number(b.value));
        ctx.set(ctx.key, [lo, hi]);
        ctx.emit("change", { value: [lo, hi], low: lo, high: hi });
      };
      a.addEventListener("input", write);
      b.addEventListener("input", write);
      ctx.effect(() => {
        const min = ctx.p<number>("min");
        const max = Math.max(min + 0.0001, ctx.p<number>("max"));
        const [lo, hi] = (Array.isArray(value()) ? value() : [min, max]).map((x) => clamp(num(x), min, max));
        for (const i of [a, b]) {
          i.min = String(min);
          i.max = String(max);
          i.step = String(ctx.p<number>("step"));
          i.style.setProperty("--pct", "0%");
        }
        a.value = String(lo);
        b.value = String(hi);
        fill.style.left = `${((lo - min) / (max - min)) * 100}%`;
        fill.style.right = `${100 - ((hi - min) / (max - min)) * 100}%`;
        const pre = ctx.p<string>("prefix");
        const unit = ctx.p<string>("unit");
        out.textContent = `${pre}${lo.toLocaleString()} – ${pre}${hi.toLocaleString()}${unit}`;
      });
    },
  }),
  define({
    type: "checkbox",
    binds: true,
    events: ["change"],
    props: { ...base, value: bool(false) },
    example: { type: "checkbox", id: "tax", label: "Include tax", value: true },
    render(ctx) {
      const value = bound(ctx, ctx.p<boolean>("value"));
      const id = uid("gu-cb");
      const label = h("label", "gu-choice", undefined, { for: id });
      const input = h("input", "", undefined, { type: "checkbox", id });
      const text = h("span");
      label.append(input, text);
      ctx.el.append(label);
      input.addEventListener("change", () => {
        ctx.set(ctx.key, input.checked);
        ctx.emit("change", { value: input.checked });
      });
      ctx.effect(() => {
        input.checked = value() === true;
        input.disabled = ctx.p<boolean>("disabled");
        text.textContent = ctx.p<string>("label");
      });
    },
  }),
  define({
    type: "toggle",
    binds: true,
    events: ["change"],
    props: { ...base, value: bool(false) },
    example: { type: "toggle", id: "weekly", label: "Weekly view", value: false },
    render(ctx) {
      const value = bound(ctx, ctx.p<boolean>("value"));
      const row = h("div", "gu-choice");
      const sw = button("", "gu-switch", () => {
        ctx.set(ctx.key, !value());
        ctx.emit("change", { value: value() });
      }, { role: "switch" });
      const text = h("span");
      row.append(sw, text);
      ctx.el.append(row);
      text.addEventListener("click", () => sw.click());
      ctx.effect(() => {
        sw.setAttribute("aria-checked", String(value() === true));
        sw.disabled = ctx.p<boolean>("disabled");
        text.textContent = ctx.p<string>("label");
        sw.setAttribute("aria-label", text.textContent || "Toggle");
      });
    },
  }),
  define({
    type: "radio",
    binds: true,
    events: ["change"],
    props: { ...base, options: arr(), value: any() },
    example: { type: "radio", id: "plan", label: "Plan", options: ["Basic", "Pro", "Team"], value: "Pro" },
    render(ctx) {
      const first = options(ctx.p("options"))[0]?.value;
      const value = bound<unknown>(ctx, ctx.p("value") ?? first);
      const box = h("div", "gu-field", undefined, { role: "radiogroup" });
      const name = uid("gu-rd");
      const lab = h("span", "gu-label");
      box.append(lab);
      ctx.el.append(box);
      ctx.effect(() => {
        lab.textContent = ctx.p<string>("label");
        lab.hidden = !lab.textContent;
        box.querySelectorAll("label").forEach((n) => n.remove());
        for (const o of options(ctx.p("options"))) {
          const l = h("label", "gu-choice");
          const i = h("input", "", undefined, { type: "radio", name });
          i.checked = same(value(), o.value);
          i.disabled = ctx.p<boolean>("disabled");
          i.addEventListener("change", () => {
            ctx.set(ctx.key, o.value);
            ctx.emit("change", { value: o.value });
          });
          l.append(i, h("span", "", o.label));
          box.append(l);
        }
      });
    },
  }),
  define({
    type: "select",
    binds: true,
    events: ["change"],
    props: { ...base, options: arr(), value: any() },
    example: { type: "select", id: "unit", label: "Unit", options: ["km", "mi"], value: "km" },
    render(ctx) {
      const first = options(ctx.p("options"))[0]?.value;
      const value = bound<unknown>(ctx, ctx.p("value") ?? first);
      const id = uid("gu-se");
      const sel = h("select", "gu-select", undefined, { id });
      ctx.el.append(field(ctx, sel, id));
      sel.addEventListener("change", () => {
        const o = options(ctx.p("options"))[sel.selectedIndex];
        if (!o) return;
        ctx.set(ctx.key, o.value);
        ctx.emit("change", { value: o.value });
      });
      ctx.effect(() => {
        const list = options(ctx.p("options"));
        sel.replaceChildren(...list.map((o) => h("option", "", o.label)));
        sel.selectedIndex = Math.max(0, list.findIndex((o) => same(o.value, value())));
        sel.disabled = ctx.p<boolean>("disabled");
      });
    },
  }),
  define({
    type: "multiselect",
    binds: true,
    events: ["change"],
    props: { ...base, options: arr(), value: arr() },
    example: { type: "multiselect", id: "tags", label: "Show", options: ["CPU", "RAM", "Disk"], value: ["CPU"] },
    render(ctx) {
      const value = bound<unknown[]>(ctx, ctx.p<unknown[]>("value"));
      const box = h("div", "gu-field", undefined, { role: "group" });
      const lab = h("span", "gu-label");
      const chips = h("div", "gu-chips");
      box.append(lab, chips);
      ctx.el.append(box);
      ctx.effect(() => {
        lab.textContent = ctx.p<string>("label");
        lab.hidden = !lab.textContent;
        const cur = Array.isArray(value()) ? value() : [];
        chips.replaceChildren(
          ...options(ctx.p("options")).map((o) => {
            const on = cur.some((c) => same(c, o.value));
            return button(o.label, "gu-chip", () => {
              const now = Array.isArray(ctx.get(ctx.key)) ? (ctx.get(ctx.key) as unknown[]) : [];
              const next = on ? now.filter((c) => !same(c, o.value)) : [...now, o.value];
              ctx.set(ctx.key, next);
              ctx.emit("change", { value: next });
            }, { "aria-pressed": String(on) });
          }),
        );
      });
    },
  }),
  define({
    type: "input",
    binds: true,
    events: ["change", "submit"],
    props: { ...base, value: str("", 500), placeholder: str("", 120), max: nump(500, 1, 2000) },
    example: { type: "input", id: "name", label: "Project", placeholder: "Name" },
    render: (ctx) => textField(ctx, "text", "text"),
  }),
  define({
    type: "number",
    binds: true,
    events: ["change", "submit"],
    props: { ...base, value: nump(0), min: nump(-1e12), max: nump(1e12), step: nump(1, 0.000001), placeholder: str("", 80) },
    example: { type: "number", id: "hours", label: "Hours per week", value: 20, min: 0, max: 80 },
    render: (ctx) => textField(ctx, "number", "number"),
  }),
  define({
    type: "date",
    binds: true,
    events: ["change"],
    props: { ...base, value: str("", 10), placeholder: str("", 40) },
    example: { type: "date", id: "due", label: "Due date", value: "2026-12-31" },
    render: (ctx) => textField(ctx, "date", "date"),
  }),
  define({
    type: "time",
    binds: true,
    events: ["change"],
    props: { ...base, value: str("", 5), placeholder: str("", 40) },
    example: { type: "time", id: "at", label: "Start", value: "09:00" },
    render: (ctx) => textField(ctx, "time", "time"),
  }),
  define({
    type: "search",
    binds: true,
    events: ["change", "submit"],
    props: { ...base, value: str("", 200), placeholder: str("Search", 120), max: nump(200, 1, 500) },
    example: { type: "search", id: "q", placeholder: "Search" },
    render: (ctx) => textField(ctx, "search", "search"),
  }),
  define({
    type: "segmented",
    binds: true,
    events: ["change"],
    props: { ...base, options: arr(), value: any() },
    example: { type: "segmented", id: "view", options: ["CPU", "Memory", "Disk"], value: "CPU" },
    render(ctx) {
      const first = options(ctx.p("options"))[0]?.value;
      const value = bound<unknown>(ctx, ctx.p("value") ?? first);
      const row = h("div", "gu-seg", undefined, { role: "radiogroup" });
      ctx.el.append(row);
      row.addEventListener("keydown", (e) => {
        const list = options(ctx.p("options"));
        const at = list.findIndex((o) => same(o.value, value()));
        const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
        if (!d || !list.length) return;
        e.preventDefault();
        const next = list[(at + d + list.length) % list.length];
        ctx.set(ctx.key, next.value);
        ctx.emit("change", { value: next.value });
        queueMicrotask(() => row.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
      });
      ctx.effect(() => {
        row.replaceChildren(
          ...options(ctx.p("options")).map((o) => {
            const on = same(o.value, value());
            const b = button(o.label, "", () => {
              ctx.set(ctx.key, o.value);
              ctx.emit("change", { value: o.value });
            }, { role: "radio", "aria-checked": String(on) });
            b.tabIndex = on ? 0 : -1;
            return b;
          }),
        );
      });
    },
  }),
  define({
    type: "form",
    events: ["submit"],
    props: { submit: str("Send", 60), fields: arr(), reset: bool(false) },
    example: { type: "form", submit: "Plan it", children: [{ type: "input", id: "goal", label: "Goal" }, { type: "number", id: "weeks", label: "Weeks", value: 4 }], on: { submit: [{ ask: "Plan this for me", values: true }] } },
    render(ctx) {
      const form = h("form", "gu-form");
      const body = h("div", "gu-form");
      ctx.el.append(form);
      form.append(body);
      ctx.mount(ctx.node.children, body);
      const row = h("div", "gu-panel-row");
      const go = button("", "gu-primary");
      go.type = "submit";
      row.append(go);
      if (ctx.p<boolean>("reset")) row.append(button("Reset", "gu-btn", () => ctx.widget.reset(), { "data-kind": "quiet" }));
      form.append(row);
      ctx.effect(() => (go.textContent = ctx.p<string>("submit")));
      form.addEventListener("submit", (e) => {
        e.preventDefault();
        if (!e.isTrusted) return;
        const keys: string[] = ctx.p<unknown[]>("fields").map(String);
        if (!keys.length) for (const c of ctx.node.children) keysIn(c, keys);
        const values: Record<string, unknown> = {};
        for (const k of keys.slice(0, 30)) if (ctx.widget.state.has(k)) values[k] = ctx.get(k);
        ctx.emit("submit", { values });
      });
    },
  }),
  define({
    type: "reset",
    props: { label: str("Reset", 60) },
    example: { type: "reset", label: "Start over" },
    render(ctx) {
      const b = button("", "gu-btn", (e) => e.isTrusted && ctx.widget.reset(), { "data-kind": "quiet" });
      ctx.el.append(b);
      ctx.effect(() => (b.textContent = ctx.p<string>("label")));
    },
  }),
];
