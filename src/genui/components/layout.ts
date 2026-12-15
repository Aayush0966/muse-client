// Layout and presentation: text, containers, tabs, accordions, panels, and
// the small display pieces (metric, badge, callout, progress).
import "../styles/base.css";
import { define } from "../core/registry";
import { any, arr, bool, en, num as nump, str } from "../core/schemas";
import type { Ctx, Node } from "../core/types";
import { button, clamp, h } from "../render/dom";
import { bound, inlineMd, num, TONES } from "./shared";

type Pane = { label?: unknown; title?: unknown; children: Node[]; open?: unknown };
const panes = (ctx: Ctx, slot: string): Pane[] => {
  const raw = ctx.raw(slot);
  return Array.isArray(raw) ? (raw as Pane[]) : [];
};

/** Render a pane's children once, when first needed. */
function lazyPane(ctx: Ctx, pane: Pane, into: HTMLElement): () => void {
  let done = false;
  return () => {
    if (done) return;
    done = true;
    ctx.mount(pane.children ?? [], into);
  };
}

function toneOf(ctx: Ctx, el: HTMLElement) {
  const t = ctx.p<string>("tone");
  if (t && t !== "neutral") el.dataset.tone = t;
  else delete el.dataset.tone;
}

const tone = en(TONES);

export const defs = [
  define({
    type: "text",
    props: { text: str("", 8000), tone, size: en(["md", "sm"]), align: en(["start", "center", "end"]) },
    example: { type: "text", text: "Savings this month: {{ income - expenses }}" },
    render(ctx) {
      const p = h("p", "gu-text");
      ctx.el.append(p);
      ctx.effect(() => {
        p.textContent = ctx.p<string>("text");
        p.style.textAlign = ctx.p<string>("align") === "start" ? "" : ctx.p<string>("align");
        p.style.fontSize = ctx.p<string>("size") === "sm" ? "12.5px" : "";
        toneOf(ctx, p);
        p.style.color = p.dataset.tone ? `var(--${p.dataset.tone === "wait" ? "wait" : p.dataset.tone})` : "";
      });
    },
  }),
  define({
    type: "heading",
    tag: "div",
    props: { text: str("", 300), level: nump(1, 1, 2) },
    example: { type: "heading", text: "Overview" },
    render(ctx) {
      const e = h("h3", "gu-heading");
      ctx.el.append(e);
      ctx.effect(() => {
        e.textContent = ctx.p<string>("text");
        e.dataset.level = String(ctx.p<number>("level"));
      });
    },
  }),
  define({
    type: "md",
    props: { text: str("", 12000) },
    example: { type: "md", text: "**Note:** values update as you change {{ x }}." },
    render(ctx) {
      const box = h("div", "gu-md");
      ctx.el.append(box);
      ctx.effect(() => box.replaceChildren(inlineMd(ctx.p<string>("text"), (u) => ctx.host.open(u))));
    },
  }),
  define({
    type: "card",
    props: { title: str("", 200), subtitle: str("", 400) },
    example: { type: "card", title: "Plan", children: [{ type: "text", text: "Three steps." }] },
    render(ctx) {
      ctx.el.classList.add("gu-card");
      const t = h("p", "gu-card-title");
      const s = h("p", "gu-card-sub");
      ctx.el.append(t, s);
      ctx.effect(() => {
        t.textContent = ctx.p<string>("title");
        t.hidden = !t.textContent;
        s.textContent = ctx.p<string>("subtitle");
        s.hidden = !s.textContent;
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "box",
    props: {},
    example: { type: "box", children: [{ type: "text", text: "Grouped" }] },
    render: (ctx) => ctx.mount(ctx.node.children, ctx.el),
  }),
  define({
    type: "vstack",
    props: { gap: nump(-1, -1, 48) },
    example: { type: "vstack", children: [{ type: "text", text: "One" }, { type: "text", text: "Two" }] },
    render(ctx) {
      ctx.effect(() => {
        const g = ctx.p<number>("gap");
        ctx.el.style.gap = g >= 0 ? `${g}px` : "";
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "hstack",
    props: { gap: nump(-1, -1, 48), align: en(["center", "start", "end", "stretch"]), wrap: bool(true), fill: bool(false), stack: bool(false) },
    example: { type: "hstack", children: [{ type: "metric", label: "A", value: 1 }, { type: "metric", label: "B", value: 2 }] },
    render(ctx) {
      ctx.effect(() => {
        const g = ctx.p<number>("gap");
        ctx.el.style.gap = g >= 0 ? `${g}px` : "";
        const a = ctx.p<string>("align");
        ctx.el.style.setProperty("--align", a === "start" ? "flex-start" : a === "end" ? "flex-end" : a);
        ctx.el.dataset.wrap = String(ctx.p<boolean>("wrap"));
        if (ctx.p<boolean>("stack")) ctx.el.dataset.stack = "narrow";
        ctx.el.classList.toggle("gu-fill-kids", ctx.p<boolean>("fill"));
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "grid",
    props: { cols: nump(2, 1, 6), fit: en(["auto", "fixed"]) },
    example: { type: "grid", cols: 3, children: [{ type: "metric", label: "A", value: 1 }, { type: "metric", label: "B", value: 2 }, { type: "metric", label: "C", value: 3 }] },
    render(ctx) {
      ctx.effect(() => {
        ctx.el.style.setProperty("--cols", String(ctx.p<number>("cols")));
        ctx.el.dataset.fit = ctx.p<string>("fit");
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "divider",
    props: { label: str("", 120) },
    example: { type: "divider", label: "Details" },
    render(ctx) {
      ctx.effect(() => {
        const l = ctx.p<string>("label");
        ctx.el.textContent = l;
        if (l) ctx.el.dataset.label = "1";
        else delete ctx.el.dataset.label;
      });
      ctx.el.classList.add("gu-divider");
      ctx.el.setAttribute("role", "separator");
    },
  }),
  define({
    type: "section",
    props: { title: str("", 200) },
    example: { type: "section", title: "Steps", children: [{ type: "text", text: "Do the thing." }] },
    render(ctx) {
      const t = h("div", "gu-section-head");
      ctx.el.append(t);
      ctx.effect(() => {
        t.textContent = ctx.p<string>("title");
        t.hidden = !t.textContent;
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "tabs",
    binds: true,
    slots: ["tabs"],
    props: { tabs: arr(), initial: nump(0, 0, 40) },
    example: { type: "tabs", tabs: [{ label: "One", children: [{ type: "text", text: "First" }] }, { label: "Two", children: [{ type: "text", text: "Second" }] }] },
    render(ctx) {
      const list = panes(ctx, "tabs").slice(0, 12);
      const at = bound(ctx, ctx.p<number>("initial"));
      const strip = h("div", "gu-tabs-list", undefined, { role: "tablist" });
      ctx.el.append(strip);
      const tabs: HTMLButtonElement[] = [];
      const bodies: HTMLElement[] = [];
      const loaders: (() => void)[] = [];
      list.forEach((pane, i) => {
        const id = `${ctx.node.id}-t${i}`;
        const tab = button("", "gu-tab", () => ctx.set(ctx.key, i), { role: "tab", id });
        tabs.push(tab);
        const body = h("div", "gu-tab-panel", undefined, { role: "tabpanel", "aria-labelledby": id });
        bodies.push(body);
        loaders.push(lazyPane(ctx, pane, body));
        strip.append(tab);
        ctx.el.append(body);
      });
      strip.addEventListener("keydown", (e) => {
        const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
        if (!d || !list.length) return;
        e.preventDefault();
        const next = (clamp(num(at()), 0, list.length - 1) + d + list.length) % list.length;
        ctx.set(ctx.key, next);
        tabs[next].focus();
      });
      let last: number | undefined;
      ctx.effect(() => {
        const cur = clamp(Math.trunc(num(at())), 0, Math.max(0, list.length - 1));
        if (last !== undefined && last !== cur) ctx.emit("change", { value: cur });
        last = cur;
        list.forEach((pane, i) => {
          tabs[i].textContent = ctx.text(pane.label);
          tabs[i].setAttribute("aria-selected", String(i === cur));
          tabs[i].tabIndex = i === cur ? 0 : -1;
          bodies[i].hidden = i !== cur;
        });
        loaders[cur]?.();
      });
    },
    events: ["change"],
  }),
  define({
    type: "accordion",
    slots: ["items"],
    props: { items: arr(), multiple: bool(false) },
    example: { type: "accordion", items: [{ title: "What", children: [{ type: "text", text: "Details" }] }, { title: "Why", children: [{ type: "text", text: "Reasons" }] }] },
    render(ctx) {
      const list = panes(ctx, "items").slice(0, 20);
      const heads: HTMLButtonElement[] = [];
      const bodies: HTMLElement[] = [];
      const loaders: (() => void)[] = [];
      list.forEach((pane, i) => {
        const item = h("div", "gu-acc-item");
        const head = button("", "gu-acc-head", () => {
          const open = head.getAttribute("aria-expanded") !== "true";
          if (open && !ctx.p<boolean>("multiple")) heads.forEach((_o, j) => j !== i && toggle(j, false));
          toggle(i, open);
        }, { "aria-expanded": "false" });
        const body = h("div", "gu-acc-body");
        body.hidden = true;
        const load = lazyPane(ctx, pane, body);
        const toggle = (j: number, open: boolean) => {
          heads[j].setAttribute("aria-expanded", String(open));
          bodies[j].hidden = !open;
          if (open) loaders[j]();
          ctx.widget.state.set(`${ctx.key}_${j}`, open);
        };
        loaders.push(load);
        heads.push(head);
        bodies.push(body);
        item.append(head, body);
        ctx.el.append(item);
      });
      ctx.effect(() => list.forEach((pane, i) => (heads[i].textContent = ctx.text(pane.title ?? pane.label))));
      list.forEach((pane, i) => {
        if (pane.open === true) {
          heads[i].setAttribute("aria-expanded", "true");
          bodies[i].hidden = false;
        }
      });
    },
  }),
  define({
    type: "expand",
    props: { label: str("Show more", 160), open: bool(false) },
    example: { type: "expand", label: "Details", children: [{ type: "text", text: "More here." }] },
    render(ctx) {
      const open = bound(ctx, ctx.p<boolean>("open"));
      const head = button("", "gu-expand-head", () => ctx.set(ctx.key, !open()), { "aria-expanded": "false" });
      const body = h("div", "gu-expand-body");
      ctx.el.classList.add("gu-expand");
      ctx.el.append(head, body);
      let loaded = false;
      ctx.effect(() => {
        head.textContent = ctx.p<string>("label");
        const on = open() === true;
        head.setAttribute("aria-expanded", String(on));
        body.hidden = !on;
        if (on && !loaded) {
          loaded = true;
          ctx.mount(ctx.node.children, body);
        }
      });
    },
  }),
  define({
    type: "split",
    slots: ["panes"],
    props: { panes: arr(), ratio: nump(50, 15, 85) },
    example: { type: "split", panes: [{ children: [{ type: "text", text: "Left" }] }, { children: [{ type: "text", text: "Right" }] }] },
    render(ctx) {
      const list = panes(ctx, "panes").slice(0, 2);
      ctx.el.classList.add("gu-split");
      let ratio = ctx.p<number>("ratio");
      const apply = () => ctx.el.style.setProperty("--left", `${ratio}%`);
      apply();
      const a = h("div", "gu-pane");
      const grip = h("div", "gu-grip", undefined, { role: "separator", "aria-orientation": "vertical", tabindex: 0, "aria-label": "Resize panes" });
      const b = h("div", "gu-pane");
      ctx.el.append(a, grip, b);
      if (list[0]) ctx.mount(list[0].children, a);
      if (list[1]) ctx.mount(list[1].children, b);
      grip.addEventListener("pointerdown", (e) => {
        grip.setPointerCapture(e.pointerId);
        const box = ctx.el.getBoundingClientRect();
        const move = (m: PointerEvent) => {
          ratio = clamp(((m.clientX - box.left) / box.width) * 100, 15, 85);
          apply();
        };
        const up = () => {
          grip.removeEventListener("pointermove", move);
          grip.removeEventListener("pointerup", up);
        };
        grip.addEventListener("pointermove", move);
        grip.addEventListener("pointerup", up);
      });
      grip.addEventListener("keydown", (e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        ratio = clamp(ratio + (e.key === "ArrowRight" ? 5 : -5), 15, 85);
        apply();
      });
    },
  }),
  define({
    type: "carousel",
    binds: true,
    slots: ["slides"],
    props: { slides: arr(), loop: bool(true) },
    example: { type: "carousel", slides: [{ children: [{ type: "text", text: "Slide one" }] }, { children: [{ type: "text", text: "Slide two" }] }] },
    render(ctx) {
      const list = panes(ctx, "slides").slice(0, 20);
      const at = bound(ctx, 0);
      const view = h("div", "gu-carousel-view", undefined, { role: "group", "aria-roledescription": "carousel" });
      const slides = list.map((pane) => {
        const s = h("div", "gu-slide");
        view.append(s);
        return { s, load: lazyPane(ctx, pane, s) };
      });
      const prev = button("‹", "", () => go(-1), { "aria-label": "Previous slide" });
      const next = button("›", "", () => go(1), { "aria-label": "Next slide" });
      const dots = h("span", "");
      dots.style.display = "inline-flex";
      dots.style.gap = "6px";
      const pager = h("div", "gu-pager");
      pager.append(prev, dots, next);
      const go = (d: number) => {
        const n = list.length;
        const raw = clamp(num(at()), 0, n - 1) + d;
        ctx.set(ctx.key, ctx.p<boolean>("loop") ? (raw + n) % n : clamp(raw, 0, n - 1));
      };
      list.forEach((_, i) => dots.append(button("", "gu-dot", () => ctx.set(ctx.key, i), { "aria-label": `Slide ${i + 1}` })));
      ctx.el.append(view, pager);
      view.tabIndex = 0;
      view.addEventListener("keydown", (e) => {
        if (e.key === "ArrowRight") go(1);
        if (e.key === "ArrowLeft") go(-1);
      });
      ctx.effect(() => {
        const cur = clamp(Math.trunc(num(at())), 0, Math.max(0, list.length - 1));
        slides.forEach((s, i) => {
          s.s.hidden = i !== cur;
          if (i === cur) s.load();
        });
        [...dots.children].forEach((d, i) => d.setAttribute("aria-current", String(i === cur)));
        prev.disabled = !ctx.p<boolean>("loop") && cur === 0;
        next.disabled = !ctx.p<boolean>("loop") && cur >= list.length - 1;
      });
    },
  }),
  define({
    type: "tooltip",
    props: { text: str("", 300) },
    example: { type: "tooltip", text: "Resident set size", children: [{ type: "badge", text: "RSS" }] },
    render(ctx) {
      ctx.el.classList.add("gu-tip");
      const tip = h("span", "gu-tip-text", undefined, { role: "tooltip" });
      ctx.mount(ctx.node.children, ctx.el);
      ctx.el.append(tip);
      ctx.effect(() => (tip.textContent = ctx.p<string>("text")));
    },
  }),
  define({
    type: "popover",
    props: { label: str("More", 120) },
    example: { type: "popover", label: "Details", children: [{ type: "text", text: "Shown in a small panel." }] },
    render(ctx) {
      ctx.el.classList.add("gu-pop");
      const trigger = button("", "gu-btn", () => toggle(), { "aria-expanded": "false", "aria-haspopup": "dialog" });
      const panel = h("div", "gu-pop-panel", undefined, { role: "dialog" });
      panel.hidden = true;
      ctx.el.append(trigger, panel);
      let loaded = false;
      const toggle = (force?: boolean) => {
        const open = force ?? panel.hidden;
        panel.hidden = !open;
        trigger.setAttribute("aria-expanded", String(open));
        if (open && !loaded) {
          loaded = true;
          ctx.mount(ctx.node.children, panel);
        }
      };
      const away = (e: Event) => !(e.target instanceof Element && ctx.el.contains(e.target)) && toggle(false);
      document.addEventListener("pointerdown", away, true);
      ctx.onCleanup(() => document.removeEventListener("pointerdown", away, true));
      ctx.el.addEventListener("keydown", (e) => e.key === "Escape" && toggle(false));
      ctx.effect(() => (trigger.textContent = ctx.p<string>("label")));
    },
  }),
  define({
    type: "modal",
    props: { label: str("Open", 120), title: str("", 200) },
    example: { type: "modal", label: "Open", title: "Details", children: [{ type: "text", text: "In a dialog." }] },
    render(ctx) {
      const trigger = button("", "gu-btn", () => {
        if (!loaded) {
          loaded = true;
          ctx.mount(ctx.node.children, body);
        }
        dialog.showModal();
      });
      const dialog = h("dialog", "gu-dialog");
      const inner = h("div", "gu-dialog-inner");
      const head = h("div", "gu-dialog-head");
      const title = h("span");
      head.append(title, button("Close", "gu-link", () => dialog.close()));
      const body = h("div", "gu-box");
      inner.append(head, body);
      dialog.append(inner);
      dialog.addEventListener("click", (e) => e.target === dialog && dialog.close());
      let loaded = false;
      ctx.el.append(trigger, dialog);
      ctx.effect(() => {
        trigger.textContent = ctx.p<string>("label");
        title.textContent = ctx.p<string>("title");
      });
      ctx.onCleanup(() => dialog.open && dialog.close());
    },
  }),
  define({
    type: "metric",
    props: { label: str("", 120), value: any(""), unit: str("", 12), prefix: str("", 12), note: str("", 160), tone, size: en(["md", "sm"]), places: nump(-1, -1, 6) },
    example: { type: "metric", label: "Remaining", value: "{{ income - expenses }}", prefix: "NPR " },
    render(ctx) {
      const l = h("span", "gu-metric-label");
      const v = h("span", "gu-metric-value");
      const n = h("span", "gu-metric-note");
      ctx.el.classList.add("gu-metric");
      ctx.el.append(l, v, n);
      ctx.effect(() => {
        l.textContent = ctx.p<string>("label");
        l.hidden = !l.textContent;
        const raw = ctx.p<unknown>("value");
        const places = ctx.p<number>("places");
        const unit = ctx.p<string>("unit");
        const text = typeof raw === "number" && Number.isFinite(raw) ? raw.toLocaleString(undefined, places >= 0 ? { minimumFractionDigits: places, maximumFractionDigits: places } : { maximumFractionDigits: 2 }) : raw === undefined || raw === null || (typeof raw === "number" && !Number.isFinite(raw)) ? "—" : String(raw);
        v.textContent = `${ctx.p<string>("prefix")}${text}${unit ? (unit.length <= 2 ? "" : " ") + unit : ""}`;
        n.textContent = ctx.p<string>("note");
        n.hidden = !n.textContent;
        ctx.el.dataset.size = ctx.p<string>("size");
        const t = ctx.p<string>("tone");
        if (t !== "neutral") n.dataset.tone = ctx.el.dataset.tone = t;
        else {
          delete n.dataset.tone;
          delete ctx.el.dataset.tone;
        }
      });
    },
  }),
  define({
    type: "badge",
    props: { text: str("", 80), tone },
    example: { type: "badge", text: "Stable", tone: "good" },
    render(ctx) {
      ctx.el.classList.add("gu-badge");
      ctx.effect(() => {
        ctx.el.textContent = ctx.p<string>("text");
        const t = ctx.p<string>("tone");
        if (t !== "neutral") ctx.el.dataset.tone = t;
        else delete ctx.el.dataset.tone;
      });
    },
  }),
  define({
    type: "avatar",
    props: { name: str("", 80), file: str("", 600), size: nump(32, 16, 96) },
    example: { type: "avatar", name: "Ada Lovelace" },
    render(ctx) {
      ctx.el.classList.add("gu-avatar");
      ctx.effect(() => {
        const size = ctx.p<number>("size");
        ctx.el.style.setProperty("--size", `${size}px`);
        const name = ctx.p<string>("name");
        ctx.el.title = name;
        ctx.el.setAttribute("aria-label", name);
        ctx.el.replaceChildren(document.createTextNode(name.trim().split(/\s+/).slice(0, 2).map((w) => w[0]?.toUpperCase() ?? "").join("")));
        const file = ctx.p<string>("file");
        // Only a file Muse made, never an address: nothing is fetched on its own.
        if (file.startsWith("sandbox://") && ctx.host.loadFile) {
          void ctx.host.loadFile(file).then((url) => {
            const img = h("img", "", undefined, { alt: "" });
            img.src = url;
            ctx.el.replaceChildren(img);
          }, () => {});
        }
      });
    },
  }),
  define({
    type: "callout",
    props: { title: str("", 160), text: str("", 4000), tone },
    example: { type: "callout", title: "Heads up", text: "This changes files.", tone: "wait" },
    render(ctx) {
      ctx.el.classList.add("gu-callout");
      const t = h("div", "gu-callout-title");
      const b = h("div", "gu-text");
      ctx.el.append(t, b);
      ctx.effect(() => {
        t.textContent = ctx.p<string>("title");
        t.hidden = !t.textContent;
        b.textContent = ctx.p<string>("text");
        b.hidden = !b.textContent;
        const tn = ctx.p<string>("tone");
        if (tn !== "neutral") ctx.el.dataset.tone = tn;
        else delete ctx.el.dataset.tone;
      });
      ctx.mount(ctx.node.children, ctx.el);
    },
  }),
  define({
    type: "progress",
    props: { value: nump(0), max: nump(100, 0.0001), label: str("", 120), variant: en(["bar", "ring"]), tone, show: bool(true) },
    example: { type: "progress", label: "Saved", value: 62, max: 100 },
    render(ctx) {
      ctx.el.classList.add("gu-progress");
      const head = h("div", "gu-progress-head");
      const lab = h("span");
      const pct = h("span");
      head.append(lab, pct);
      const track = h("div", "gu-track", undefined, { role: "progressbar", "aria-valuemin": 0, "aria-valuemax": 100 });
      const fill = h("div", "gu-fill");
      track.append(fill);
      ctx.el.append(head, track);
      ctx.effect(() => {
        const ratio = clamp(ctx.p<number>("value") / ctx.p<number>("max"), 0, 1);
        const percent = Math.round(ratio * 100);
        fill.style.setProperty("--pct", `${percent}%`);
        track.setAttribute("aria-valuenow", String(percent));
        lab.textContent = ctx.p<string>("label");
        pct.textContent = ctx.p<boolean>("show") ? `${percent}%` : "";
        const tn = ctx.p<string>("tone");
        if (tn !== "neutral") ctx.el.dataset.tone = tn;
        else delete ctx.el.dataset.tone;
        track.setAttribute("aria-label", lab.textContent || "Progress");
      });
    },
  }),
];

