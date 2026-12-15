// Visual explanations: diagrams (flowchart, decision tree, architecture, mind
// map, network, process, database relationships, sequence), timelines, a
// step-by-step viewer, algorithm animations and a safe SVG drawing. Diagrams
// pan, zoom, fit, go full screen, select nodes and show their details.
import "../styles/base.css";
import "../styles/diagrams.css";
import { define } from "../core/registry";
import { any, arr, bool, en, num as nump, str } from "../core/schemas";
import type { Ctx } from "../core/types";
import { button, clamp, h, s } from "../render/dom";
import { bound, num } from "./shared";
import { layered, MOST_NODES, radial, size, springs, wrap, type GEdge, type GNode } from "./layout-graph";

const KINDS = ["flow", "process", "arch", "tree", "mindmap", "network", "er", "sequence"] as const;
const SHAPES = ["box", "round", "diamond", "db", "circle"];
const put = <K extends keyof SVGElementTagNameMap>(p: Element, tag: K, a: Record<string, string | number | undefined> = {}) => {
  const n = s(tag, a);
  p.append(n);
  return n;
};
const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Nodes and edges from the several ways Muse may write them. */
function graph(ctx: Ctx, kind: string): { nodes: GNode[]; edges: GEdge[]; root?: string } {
  const nodes: GNode[] = [];
  const edges: GEdge[] = [];
  const ids = new Map<string, GNode>();
  const add = (raw: unknown): GNode | null => {
    if (nodes.length >= MOST_NODES) return null;
    const o = isObj(raw) ? raw : { label: String(raw) };
    const label = String(o.label ?? o.id ?? "").slice(0, 120);
    const id = String(o.id ?? label).slice(0, 60);
    if (!id) return null;
    const have = ids.get(id);
    if (have) return have;
    const shape = SHAPES.includes(String(o.shape)) ? String(o.shape) : kind === "flow" && /\?$/.test(label) ? "diamond" : kind === "er" ? "box" : "round";
    const n: GNode = { id, label: label || id, detail: o.detail === undefined ? undefined : String(o.detail).slice(0, 800), shape, group: String(o.group ?? ""), fields: Array.isArray(o.fields) ? o.fields.slice(0, 14).map(String) : undefined, w: 0, h: 0, x: 0, y: 0 };
    size(n);
    nodes.push(n);
    ids.set(id, n);
    return n;
  };
  const chain = ctx.p<unknown[]>("chain");
  if (chain.length) {
    let prev: GNode | null = null;
    for (const c of chain.slice(0, 40)) {
      const n = add(c);
      if (prev && n) edges.push({ from: prev.id, to: n.id });
      prev = n;
    }
  }
  let root: string | undefined;
  const tree = ctx.p<unknown>("root");
  if (isObj(tree)) {
    const walk = (t: Record<string, unknown>, parent: string | null, depth: number) => {
      const n = add({ ...t, children: undefined });
      if (!n) return;
      if (parent) edges.push({ from: parent, to: n.id });
      else root = n.id;
      if (depth < 6 && Array.isArray(t.children)) for (const c of t.children.slice(0, 20)) if (isObj(c)) walk(c, n.id, depth + 1);
    };
    walk(tree, null, 0);
  }
  for (const raw of ctx.p<unknown[]>("nodes")) add(raw);
  for (const raw of ctx.p<unknown[]>("edges").slice(0, 300)) {
    const e = Array.isArray(raw) ? { from: raw[0], to: raw[1], label: raw[2] } : isObj(raw) ? raw : null;
    if (!e) continue;
    const a = add(String(e.from));
    const b = add(String(e.to));
    if (a && b) edges.push({ from: a.id, to: b.id, label: e.label === undefined || e.label === null ? undefined : String(e.label).slice(0, 40), dashed: isObj(raw) && raw.dashed === true });
  }
  return { nodes, edges, root: root ?? nodes[0]?.id };
}

const groupColor = (groups: string[], g: string) => (g ? `var(--gu-${(groups.indexOf(g) % 8) + 1})` : "");

function nodeShape(g: SVGElement, n: GNode, color: string) {
  const cls = "gu-node-shape";
  const st = color ? { stroke: color } : {};
  if (n.shape === "diamond") put(g, "polygon", { points: `0,${-n.h / 2} ${n.w / 2},0 0,${n.h / 2} ${-n.w / 2},0`, class: cls, ...st });
  else if (n.shape === "circle") put(g, "circle", { r: n.w / 2, class: cls, ...st });
  else if (n.shape === "db") {
    put(g, "path", { d: `M${-n.w / 2},${-n.h / 2 + 7}a${n.w / 2},7 0 0 1 ${n.w},0v${n.h - 14}a${n.w / 2},7 0 0 1 ${-n.w},0z`, class: cls, ...st });
    put(g, "path", { d: `M${-n.w / 2},${-n.h / 2 + 7}a${n.w / 2},7 0 0 0 ${n.w},0`, class: "gu-node-line" });
  } else put(g, "rect", { x: -n.w / 2, y: -n.h / 2, width: n.w, height: n.h, rx: n.shape === "box" || n.fields ? 6 : n.h / 2.4, class: cls, ...st });
}

function drawGraph(ctx: Ctx, svg: SVGSVGElement, world: SVGGElement, kind: string, pick: (id: string | null) => void, selected: string | null) {
  const { nodes, edges, root } = graph(ctx, kind);
  world.replaceChildren();
  if (!nodes.length) return { box: { x: 0, y: 0, w: 1, h: 1 }, nodes, edges };
  const dir = ctx.p<string>("dir") === "right" ? "right" : "down";
  if (kind === "mindmap") radial(nodes, edges, root ?? nodes[0].id);
  else if (kind === "network") springs(nodes, edges);
  else layered(nodes, edges, dir);
  const groups = [...new Set(nodes.map((n) => n.group).filter(Boolean))];
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const defs = put(world, "defs");
  const marker = put(defs, "marker", { id: `ar-${ctx.node.id}`, viewBox: "0 0 10 10", refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: "auto-start-reverse" });
  put(marker, "path", { d: "M0,1L9,5L0,9z", class: "gu-arrow" });
  const links = put(world, "g");
  const marks = put(world, "g");
  const edgeLabels: [string, number, number][] = [];
  const edgeAnchor = (n: GNode, tx: number, ty: number): [number, number] => {
    const dx = tx - n.x;
    const dy = ty - n.y;
    if (n.shape === "circle") {
      const d = Math.hypot(dx, dy) || 1;
      return [n.x + (dx / d) * (n.w / 2), n.y + (dy / d) * (n.w / 2)];
    }
    const k = Math.min(dx ? n.w / 2 / Math.abs(dx) : Infinity, dy ? n.h / 2 / Math.abs(dy) : Infinity);
    return [n.x + dx * k, n.y + dy * k];
  };
  for (const e of edges) {
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) continue;
    const [x1, y1] = edgeAnchor(a, b.x, b.y);
    const [x2, y2] = edgeAnchor(b, a.x, a.y);
    const vertical = kind !== "mindmap" && kind !== "network" && dir === "down";
    const mx = (x1 + x2) / 2;
    const my = (y1 + y2) / 2;
    const curve = kind === "network" || kind === "mindmap" ? `M${x1},${y1}L${x2},${y2}` : vertical ? `M${x1},${y1}C${x1},${my} ${x2},${my} ${x2},${y2}` : `M${x1},${y1}C${mx},${y1} ${mx},${y2} ${x2},${y2}`;
    const p = put(links, "path", { d: curve, class: `gu-edge${e.dashed ? " is-dashed" : ""}`, "data-a": a.id, "data-b": b.id });
    if (kind !== "network" && kind !== "mindmap") p.setAttribute("marker-end", `url(#ar-${ctx.node.id})`);
    if (e.label) edgeLabels.push([e.label, mx, my]);
  }
  for (const n of nodes) {
    const g = put(marks, "g", { class: `gu-node${selected === n.id ? " is-selected" : ""}`, transform: `translate(${n.x.toFixed(1)},${n.y.toFixed(1)})`, tabindex: 0, role: "button", "aria-label": n.label + (n.detail ? ". Has details." : ""), "data-id": n.id });
    nodeShape(g, n, groupColor(groups, n.group));
    if (n.fields) {
      const t = put(g, "text", { x: 0, y: -n.h / 2 + 19, "text-anchor": "middle", class: "gu-node-title" });
      t.textContent = n.label;
      put(g, "line", { x1: -n.w / 2, x2: n.w / 2, y1: -n.h / 2 + 28, y2: -n.h / 2 + 28, class: "gu-node-line" });
      n.fields.forEach((f, i) => {
        const ft = put(g, "text", { x: -n.w / 2 + 12, y: -n.h / 2 + 46 + i * 18, class: "gu-node-field" });
        ft.textContent = f;
      });
    } else {
      const lines = wrap(n.label, 22);
      lines.forEach((l, i) => {
        const t = put(g, "text", { x: 0, y: (i - (lines.length - 1) / 2) * 16 + 4.5, "text-anchor": "middle", class: "gu-node-text" });
        t.textContent = l;
      });
    }
    if (n.detail) put(g, "circle", { cx: n.w / 2 - 6, cy: -n.h / 2 + 6, r: 3, class: "gu-node-dot" });
    const choose = () => pick(selected === n.id ? null : n.id);
    g.addEventListener("click", (e) => {
      e.stopPropagation();
      choose();
    });
    g.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        choose();
      }
    });
  }
  for (const [text, x, y] of edgeLabels) {
    const t = put(world, "text", { x, y: y - 4, "text-anchor": "middle", class: "gu-edge-label" });
    t.textContent = text;
  }
  const xs = nodes.flatMap((n) => [n.x - n.w / 2, n.x + n.w / 2]);
  const ys = nodes.flatMap((n) => [n.y - n.h / 2, n.y + n.h / 2]);
  const x0 = Math.min(...xs) - 16;
  const y0 = Math.min(...ys) - 16;
  void svg;
  return { box: { x: x0, y: y0, w: Math.max(...xs) + 16 - x0, h: Math.max(...ys) + 16 - y0 }, nodes, edges };
}

function sequence(ctx: Ctx, svg: SVGSVGElement, world: SVGGElement) {
  world.replaceChildren();
  const actors = ctx.p<unknown[]>("actors").map((a) => String(isObj(a) ? a.label ?? a.id : a).slice(0, 40)).slice(0, 8);
  const msgs = ctx.p<unknown[]>("messages").slice(0, 60).map((m) => (Array.isArray(m) ? { from: String(m[0]), to: String(m[1]), text: String(m[2] ?? ""), reply: m[3] === "reply" } : isObj(m) ? { from: String(m.from), to: String(m.to), text: String(m.text ?? m.label ?? ""), reply: m.reply === true } : null)).filter((m): m is { from: string; to: string; text: string; reply: boolean } => !!m);
  for (const m of msgs) for (const a of [m.from, m.to]) if (!actors.includes(a) && actors.length < 8) actors.push(a);
  if (!actors.length) return { x: 0, y: 0, w: 1, h: 1 };
  const gap = 170;
  const top = 40;
  const step = 38;
  const height = top + msgs.length * step + 36;
  actors.forEach((a, i) => {
    const x = i * gap;
    put(world, "line", { x1: x, x2: x, y1: top, y2: height, class: "gu-lifeline" });
    const g = put(world, "g", { transform: `translate(${x},${top / 2})` });
    put(g, "rect", { x: -62, y: -15, width: 124, height: 30, rx: 6, class: "gu-node-shape" });
    const t = put(g, "text", { "text-anchor": "middle", y: 4.5, class: "gu-node-text" });
    t.textContent = a.length > 17 ? `${a.slice(0, 16)}…` : a;
  });
  const marker = put(put(world, "defs"), "marker", { id: `sq-${ctx.node.id}`, viewBox: "0 0 10 10", refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: "auto" });
  put(marker, "path", { d: "M0,1L9,5L0,9z", class: "gu-arrow" });
  msgs.forEach((m, i) => {
    const a = actors.indexOf(m.from) * gap;
    const b = actors.indexOf(m.to) * gap;
    const y = top + 24 + i * step;
    if (a === b) {
      put(world, "path", { d: `M${a},${y - 8}h26v16h-26`, class: `gu-edge${m.reply ? " is-dashed" : ""}`, "marker-end": `url(#sq-${ctx.node.id})` });
      const t = put(world, "text", { x: a + 32, y: y + 4, class: "gu-edge-label" });
      t.textContent = m.text;
      return;
    }
    put(world, "line", { x1: a, x2: b + (b > a ? -1 : 1), y1: y, y2: y, class: `gu-edge${m.reply ? " is-dashed" : ""}`, "marker-end": `url(#sq-${ctx.node.id})` });
    const t = put(world, "text", { x: (a + b) / 2, y: y - 6, "text-anchor": "middle", class: "gu-edge-label" });
    t.textContent = m.text.length > 30 ? `${m.text.slice(0, 29)}…` : m.text;
  });
  void svg;
  return { x: -80, y: -4, w: (actors.length - 1) * gap + 160, h: height + 8 };
}

function viewer(ctx: Ctx) {
  const root = ctx.el;
  root.classList.add("gu-diagram");
  const bar = h("div", "gu-diagram-bar");
  const zoomIn = button("+", "gu-tool", undefined, { "aria-label": "Zoom in", title: "Zoom in" });
  const zoomOut = button("−", "gu-tool", undefined, { "aria-label": "Zoom out", title: "Zoom out" });
  const fit = button("Fit", "gu-tool", undefined, { title: "Fit to view" });
  const full = button("⤢", "gu-tool", undefined, { "aria-label": "Full screen", title: "Full screen" });
  bar.append(zoomIn, zoomOut, fit, full);
  const stage = h("div", "gu-stage", undefined, { tabindex: 0, role: "group", "aria-label": "Diagram. Drag to move, use plus and minus to zoom." });
  const svg = s("svg", { class: "gu-diagram-svg", width: "100%", height: "100%" });
  const world = s("g");
  svg.append(world);
  stage.append(svg, bar);
  const detail = h("div", "gu-detail");
  detail.hidden = true;
  root.append(stage, detail);
  let tx = 0;
  let ty = 0;
  let k = 1;
  let box = { x: 0, y: 0, w: 1, h: 1 };
  const apply = () => world.setAttribute("transform", `translate(${tx},${ty}) scale(${k})`);
  const fitNow = () => {
    const W = stage.clientWidth || 300;
    const H = stage.clientHeight || 300;
    k = clamp(Math.min(W / box.w, H / box.h, 1.6), 0.2, 1.6);
    tx = (W - box.w * k) / 2 - box.x * k;
    ty = (H - box.h * k) / 2 - box.y * k;
    apply();
  };
  const zoom = (f: number, cx = stage.clientWidth / 2, cy = stage.clientHeight / 2) => {
    const nk = clamp(k * f, 0.15, 4);
    tx = cx - ((cx - tx) / k) * nk;
    ty = cy - ((cy - ty) / k) * nk;
    k = nk;
    apply();
  };
  zoomIn.addEventListener("click", () => zoom(1.25));
  zoomOut.addEventListener("click", () => zoom(0.8));
  fit.addEventListener("click", fitNow);
  full.addEventListener("click", () => {
    const on = root.classList.toggle("is-full");
    full.textContent = on ? "✕" : "⤢";
    requestAnimationFrame(fitNow);
  });
  stage.addEventListener("keydown", (e) => {
    if (e.key === "+" || e.key === "=") zoom(1.25);
    else if (e.key === "-") zoom(0.8);
    else if (e.key === "0") fitNow();
    else if (e.key === "Escape" && root.classList.contains("is-full")) full.click();
    else if (e.key.startsWith("Arrow") && e.target === stage) {
      e.preventDefault();
      tx += e.key === "ArrowLeft" ? 40 : e.key === "ArrowRight" ? -40 : 0;
      ty += e.key === "ArrowUp" ? 40 : e.key === "ArrowDown" ? -40 : 0;
      apply();
    }
  });
  // The wheel only zooms with Ctrl or ⌘, so scrolling the chat past a diagram still works.
  stage.addEventListener("wheel", (e) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    const r = stage.getBoundingClientRect();
    zoom(e.deltaY < 0 ? 1.12 : 0.89, e.clientX - r.left, e.clientY - r.top);
  }, { passive: false });
  stage.addEventListener("pointerdown", (e) => {
    if ((e.target as Element).closest(".gu-node, .gu-diagram-bar")) return;
    stage.setPointerCapture(e.pointerId);
    let lx = e.clientX;
    let ly = e.clientY;
    stage.classList.add("is-drag");
    const move = (m: PointerEvent) => {
      tx += m.clientX - lx;
      ty += m.clientY - ly;
      lx = m.clientX;
      ly = m.clientY;
      apply();
    };
    const up = () => {
      stage.classList.remove("is-drag");
      stage.removeEventListener("pointermove", move);
      stage.removeEventListener("pointerup", up);
    };
    stage.addEventListener("pointermove", move);
    stage.addEventListener("pointerup", up);
  });
  const ro = new ResizeObserver(() => {
    if (!root.dataset.fitted && stage.clientWidth > 40) {
      root.dataset.fitted = "1";
      fitNow();
    }
  });
  ro.observe(stage);
  ctx.onCleanup(() => ro.disconnect());
  return { svg, world, detail, set: (b: typeof box) => ((box = b), (root.dataset.fitted = ""), fitNow()), fitNow };
}

export const defs = [
  define({
    type: "diagram",
    binds: true,
    events: ["select"],
    props: { kind: en(KINDS), nodes: arr(), edges: arr(), chain: arr(), root: any(), actors: arr(), messages: arr(), dir: en(["down", "right"]), height: nump(320, 160, 700), title: str("", 160) },
    example: { type: "diagram", kind: "flow", nodes: [{ id: "c", label: "Client" }, { id: "a", label: "Auth server", detail: "Checks the password and issues a token." }, { id: "api", label: "API" }], edges: [["c", "a", "login"], ["a", "c", "token"], ["c", "api", "request + token"]] },
    render(ctx) {
      const v = viewer(ctx);
      const pickKey = bound<string | null>(ctx, null);
      ctx.el.style.setProperty("--stage-h", `${ctx.p<number>("height")}px`);
      const info = (id: string | null, nodes: GNode[], edges: GEdge[]) => {
        v.detail.hidden = !id;
        v.detail.replaceChildren();
        const n = nodes.find((x) => x.id === id);
        if (!n) return;
        const near = edges.filter((e) => e.from === n.id || e.to === n.id).map((e) => (e.from === n.id ? `→ ${nodes.find((x) => x.id === e.to)?.label ?? e.to}` : `← ${nodes.find((x) => x.id === e.from)?.label ?? e.from}`));
        v.detail.append(h("b", "", n.label));
        if (n.detail) v.detail.append(h("p", "", n.detail));
        if (near.length) v.detail.append(h("p", "gu-hint", near.slice(0, 8).join("   ")));
        ctx.widget.resized();
      };
      ctx.effect(() => {
        const kind = ctx.p<string>("kind");
        ctx.el.style.setProperty("--stage-h", `${ctx.p<number>("height")}px`);
        const picked = pickKey();
        if (kind === "sequence") {
          v.set(sequence(ctx, v.svg, v.world));
          info(null, [], []);
          return;
        }
        const out = drawGraph(ctx, v.svg, v.world, kind, (id) => {
          ctx.set(ctx.key, id);
          ctx.emit("select", { id, label: id });
        }, picked);
        v.set(out.box);
        info(picked, out.nodes, out.edges);
      });
      ctx.exporter(() => graph(ctx, ctx.p<string>("kind")).edges.map((e) => [e.from, e.to, e.label ?? ""]));
    },
  }),
  define({
    type: "timeline",
    binds: true,
    props: { events: arr(), title: str("", 160) },
    example: { type: "timeline", events: [{ date: "Mon", label: "Design", detail: "Sketch the screens." }, { date: "Wed", label: "Build", status: "doing" }, { date: "Fri", label: "Ship", status: "todo" }] },
    render(ctx) {
      ctx.el.classList.add("gu-timeline");
      const open = bound<number | null>(ctx, null);
      const list = h("ol", "gu-tl");
      ctx.el.append(list);
      ctx.effect(() => {
        const at = open();
        list.replaceChildren(
          ...ctx.p<Record<string, unknown>[]>("events").slice(0, 60).map((e, i) => {
            const li = h("li", `gu-tl-item${at === i ? " is-open" : ""}`);
            li.dataset.status = String(e.status ?? "");
            const head = e.detail ? button("", "gu-tl-head", () => ctx.set(ctx.key, at === i ? null : i), { "aria-expanded": String(at === i) }) : h("div", "gu-tl-head");
            head.append(h("span", "gu-tl-date", String(e.date ?? "")), h("span", "gu-tl-label", String(e.label ?? e.title ?? "")));
            li.append(head);
            if (e.detail && at === i) li.append(h("p", "gu-tl-detail", String(e.detail)));
            return li;
          }),
        );
      });
    },
  }),
  define({
    type: "steps",
    binds: true,
    props: { steps: arr(), autoplay: bool(false), every: nump(2.5, 0.5, 20) },
    example: { type: "steps", steps: [{ title: "Request", text: "The browser asks for a page." }, { title: "Redirect", text: "The server sends the user to log in." }, { title: "Token", text: "The login returns a signed token." }] },
    render(ctx) {
      const at = bound(ctx, 0);
      const box = h("div", "gu-steps");
      const dots = h("div", "gu-step-dots");
      const body = h("div", "gu-step-body", undefined, { "aria-live": "polite" });
      const row = h("div", "gu-panel-row");
      const prev = button("Back", "gu-btn", () => go(-1), { "data-kind": "quiet" });
      const next = button("Next", "gu-btn", () => go(1), { "data-kind": "primary" });
      const play = button("Play", "gu-btn", () => (timer ? stop() : start()), { "data-kind": "quiet" });
      row.append(prev, next, play);
      box.append(dots, body, row);
      ctx.el.append(box);
      let timer: ReturnType<typeof setInterval> | undefined;
      const list = () => ctx.p<Record<string, unknown>[]>("steps").slice(0, 40);
      const go = (d: number) => ctx.set(ctx.key, clamp(Math.trunc(num(at())) + d, 0, Math.max(0, list().length - 1)));
      const stop = () => {
        clearInterval(timer);
        timer = undefined;
        play.textContent = "Play";
      };
      const start = () => {
        if (num(at()) >= list().length - 1) ctx.set(ctx.key, 0);
        play.textContent = "Pause";
        timer = setInterval(() => {
          if (!ctx.visible()) return;
          if (num(at()) >= list().length - 1) return stop();
          go(1);
        }, ctx.p<number>("every") * 1000);
      };
      ctx.onCleanup(stop);
      ctx.effect(() => {
        const steps = list();
        const cur = clamp(Math.trunc(num(at())), 0, Math.max(0, steps.length - 1));
        dots.replaceChildren(...steps.map((_, i) => button(String(i + 1), `gu-step-dot${i === cur ? " is-on" : i < cur ? " is-done" : ""}`, () => ctx.set(ctx.key, i), { "aria-label": `Step ${i + 1}`, "aria-current": String(i === cur) })));
        const st = steps[cur];
        body.replaceChildren();
        if (st) {
          body.append(h("b", "gu-step-title", String(st.title ?? `Step ${cur + 1}`)));
          if (st.text) body.append(h("p", "gu-step-text", String(st.text)));
          if (st.code) body.append(h("pre", "gu-panel-pre", String(st.code).slice(0, 2000)));
        }
        prev.disabled = cur === 0;
        next.disabled = cur >= steps.length - 1;
        play.hidden = steps.length < 3;
      });
      if (ctx.p<boolean>("autoplay")) ctx.onVisible(() => ctx.visible() && !timer && start());
    },
  }),
  define({
    type: "algo",
    props: { algorithm: en(["bubble", "insertion", "selection", "quick", "merge", "binary"]), data: arr([5, 3, 8, 1, 9, 2, 7]), target: nump(7), speed: nump(500, 60, 1500) },
    example: { type: "algo", algorithm: "bubble", data: [5, 3, 8, 1, 9, 2, 7] },
    render(ctx) {
      ctx.el.classList.add("gu-algo");
      const plot = h("div", "gu-algo-plot");
      const info = h("div", "gu-algo-info", undefined, { "aria-live": "polite" });
      const row = h("div", "gu-panel-row");
      const back = button("Back", "gu-btn", () => seek(frame - 1), { "data-kind": "quiet" });
      const play = button("Play", "gu-btn", () => (timer ? stop() : start()), { "data-kind": "primary" });
      const fwd = button("Step", "gu-btn", () => seek(frame + 1), { "data-kind": "quiet" });
      const redo = button("Restart", "gu-btn", () => seek(0), { "data-kind": "quiet" });
      row.append(back, play, fwd, redo);
      ctx.el.append(plot, info, row);
      type Frame = { a: number[]; hi: number[]; done: number[]; note: string };
      let frames: Frame[] = [];
      let frame = 0;
      let timer: ReturnType<typeof setInterval> | undefined;
      const sim = (kind: string, input: number[], target: number): Frame[] => {
        const a = input.slice();
        const out: Frame[] = [];
        const snap = (hi: number[], note: string, done: number[] = []) => out.length < 600 && out.push({ a: a.slice(), hi, done, note });
        snap([], "Start");
        if (kind === "bubble") {
          for (let i = 0; i < a.length; i++) {
            for (let j = 0; j < a.length - 1 - i; j++) {
              snap([j, j + 1], `Compare ${a[j]} and ${a[j + 1]}`);
              if (a[j] > a[j + 1]) {
                [a[j], a[j + 1]] = [a[j + 1], a[j]];
                snap([j, j + 1], `Swap: ${a[j + 1]} moves right`);
              }
            }
          }
        } else if (kind === "insertion") {
          for (let i = 1; i < a.length; i++) {
            let j = i;
            while (j > 0 && a[j - 1] > a[j]) {
              snap([j - 1, j], `${a[j]} is smaller than ${a[j - 1]}`);
              [a[j - 1], a[j]] = [a[j], a[j - 1]];
              snap([j - 1, j], "Swap");
              j--;
            }
          }
        } else if (kind === "selection") {
          for (let i = 0; i < a.length - 1; i++) {
            let m = i;
            for (let j = i + 1; j < a.length; j++) {
              snap([m, j], `Look for the smallest from position ${i + 1}`);
              if (a[j] < a[m]) m = j;
            }
            if (m !== i) {
              [a[i], a[m]] = [a[m], a[i]];
              snap([i, m], `Put ${a[i]} in place`);
            }
          }
        } else if (kind === "quick") {
          const q = (lo: number, hi: number) => {
            if (lo >= hi) return;
            const p = a[hi];
            let i = lo;
            for (let j = lo; j < hi; j++) {
              snap([j, hi], `Compare ${a[j]} with pivot ${p}`);
              if (a[j] < p) {
                [a[i], a[j]] = [a[j], a[i]];
                i++;
              }
            }
            [a[i], a[hi]] = [a[hi], a[i]];
            snap([i], `Pivot ${p} lands at ${i + 1}`);
            q(lo, i - 1);
            q(i + 1, hi);
          };
          q(0, a.length - 1);
        } else if (kind === "merge") {
          const m = (lo: number, hi: number) => {
            if (hi - lo < 1) return;
            const mid = (lo + hi) >> 1;
            m(lo, mid);
            m(mid + 1, hi);
            const left = a.slice(lo, mid + 1);
            const right = a.slice(mid + 1, hi + 1);
            let l = 0;
            let r = 0;
            let k2 = lo;
            while (l < left.length && r < right.length) a[k2++] = left[l] <= right[r] ? left[l++] : right[r++];
            while (l < left.length) a[k2++] = left[l++];
            while (r < right.length) a[k2++] = right[r++];
            snap(Array.from({ length: hi - lo + 1 }, (_, i) => lo + i), `Merge positions ${lo + 1}–${hi + 1}`);
          };
          m(0, a.length - 1);
        } else {
          a.sort((x, y) => x - y);
          snap([], "Binary search needs sorted data: sorted first");
          let lo = 0;
          let hi = a.length - 1;
          while (lo <= hi && out.length < 200) {
            const mid = (lo + hi) >> 1;
            snap([mid], `Look at the middle: ${a[mid]}${a[mid] === target ? " — found it" : a[mid] < target ? " is too small, go right" : " is too big, go left"}`);
            if (a[mid] === target) {
              snap([], `Found ${target} at position ${mid + 1}`, [mid]);
              break;
            }
            if (a[mid] < target) lo = mid + 1;
            else hi = mid - 1;
          }
          if (lo > hi) snap([], `${target} is not in the list`);
          return out;
        }
        snap([], "Sorted", a.map((_, i) => i));
        return out;
      };
      const draw = () => {
        const f = frames[frame];
        if (!f) return;
        const max = Math.max(...f.a, 1);
        plot.replaceChildren(
          ...f.a.map((v, i) => {
            const bar = h("div", `gu-algo-bar${f.hi.includes(i) ? " is-hi" : ""}${f.done.includes(i) ? " is-done" : ""}`, String(v));
            bar.style.height = `${12 + (v / max) * 88}%`;
            return bar;
          }),
        );
        info.textContent = `Step ${frame + 1} of ${frames.length}: ${f.note}`;
        back.disabled = frame === 0;
        fwd.disabled = frame >= frames.length - 1;
      };
      const seek = (n: number) => {
        frame = clamp(n, 0, frames.length - 1);
        draw();
      };
      const stop = () => {
        clearInterval(timer);
        timer = undefined;
        play.textContent = "Play";
      };
      const start = () => {
        if (frame >= frames.length - 1) frame = 0;
        play.textContent = "Pause";
        timer = setInterval(() => {
          if (!ctx.visible()) return;
          if (frame >= frames.length - 1) return stop();
          seek(frame + 1);
        }, ctx.p<number>("speed"));
      };
      ctx.onCleanup(stop);
      ctx.effect(() => {
        stop();
        frames = sim(ctx.p<string>("algorithm"), ctx.p<unknown[]>("data").map((x) => num(x, 0)).slice(0, 24), ctx.p<number>("target"));
        frame = 0;
        draw();
      });
    },
  }),
  define({
    type: "svg",
    props: { width: nump(320, 40, 900), height: nump(180, 40, 700), shapes: arr(), title: str("", 160), background: bool(true) },
    example: { type: "svg", width: 240, height: 120, shapes: [{ shape: "circle", cx: 60, cy: 60, r: "{{ radius }}", fill: "accent" }, { shape: "text", x: 140, y: 64, text: "Hello" }] },
    render(ctx) {
      ctx.el.classList.add("gu-svgbox");
      const FILL: Record<string, string> = { accent: "var(--gu-1)", good: "var(--good)", bad: "var(--bad)", wait: "var(--wait)", soft: "var(--soft)", faint: "var(--faint)", line: "var(--edge)", none: "none", text: "var(--text)", c1: "var(--gu-1)", c2: "var(--gu-2)", c3: "var(--gu-3)", c4: "var(--gu-4)", c5: "var(--gu-5)", c6: "var(--gu-6)" };
      const color = (v: unknown, fallback: string) => (typeof v === "string" ? (FILL[v] ?? (/^#[0-9a-f]{3,8}$/i.test(v) ? v : fallback)) : fallback);
      const n = (v: unknown, d = 0) => num(v, d);
      ctx.effect(() => {
        const W = ctx.p<number>("width");
        const H = ctx.p<number>("height");
        const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, width: "100%", class: "gu-svgdraw", role: "img", "aria-label": ctx.p<string>("title") || "Drawing" });
        svg.style.maxWidth = `${W}px`;
        // The shape list is evaluated here, so {{ }} in numbers follows the sliders.
        const shapes = ctx.p<Record<string, unknown>[]>("shapes");
        for (const sh of shapes.slice(0, 200)) {
          if (!isObj(sh)) continue;
          const common = { fill: color(sh.fill, "none"), stroke: color(sh.stroke, "none"), "stroke-width": clamp(n(sh.sw, 1), 0, 20), opacity: clamp(n(sh.opacity, 1), 0, 1) };
          switch (sh.shape) {
            case "rect": put(svg, "rect", { x: n(sh.x), y: n(sh.y), width: clamp(n(sh.w, 10), 0, 2000), height: clamp(n(sh.h, 10), 0, 2000), rx: clamp(n(sh.r, 0), 0, 200), ...common }); break;
            case "circle": put(svg, "circle", { cx: n(sh.cx), cy: n(sh.cy), r: clamp(n(sh.r, 5), 0, 1000), ...common }); break;
            case "ellipse": put(svg, "ellipse", { cx: n(sh.cx), cy: n(sh.cy), rx: clamp(n(sh.rx, 5), 0, 1000), ry: clamp(n(sh.ry, 5), 0, 1000), ...common }); break;
            case "line": put(svg, "line", { x1: n(sh.x1), y1: n(sh.y1), x2: n(sh.x2), y2: n(sh.y2), ...common, stroke: color(sh.stroke, "var(--edge)") }); break;
            case "polyline":
            case "polygon": {
              const pts = Array.isArray(sh.points) ? sh.points.slice(0, 200).map((p) => (Array.isArray(p) ? `${n(p[0])},${n(p[1])}` : "")).filter(Boolean).join(" ") : "";
              put(svg, sh.shape as "polyline" | "polygon", { points: pts, ...common });
              break;
            }
            case "path": {
              const d = typeof sh.d === "string" && /^[MmLlHhVvCcSsQqTtAaZz0-9eE.,\s+-]+$/.test(sh.d) && sh.d.length < 2000 ? sh.d : "";
              if (d) put(svg, "path", { d, ...common });
              break;
            }
            case "text": {
              const t = put(svg, "text", { x: n(sh.x), y: n(sh.y), "font-size": clamp(n(sh.size, 13), 6, 60), "text-anchor": ["start", "middle", "end"].includes(String(sh.anchor)) ? String(sh.anchor) : "start", fill: color(sh.fill, "var(--text)") });
              t.textContent = String(sh.text ?? "").slice(0, 200);
              break;
            }
            default: break;
          }
        }
        ctx.el.replaceChildren(svg);
      });
    },
  }),
];
