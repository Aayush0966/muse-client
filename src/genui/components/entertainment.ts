// Small games and simulations that teach: matching pairs, memory, a sliding
// puzzle, a physics-style simulation and an ordering exercise. All local.
import "../styles/base.css";
import "../styles/games.css";
import { define } from "../core/registry";
import { arr, en, num as nump, str } from "../core/schemas";
import { button, clamp, h, s } from "../render/dom";
import { bound, num } from "./shared";

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const rng = (seed: number) => {
  let x = seed >>> 0 || 1;
  return () => ((x = (x * 1664525 + 1013904223) >>> 0) / 4294967296);
};
const shuffle = <T,>(a: T[], r: () => number) => {
  const out = a.slice();
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(r() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
};

const pairs = (raw: unknown[]) => raw.slice(0, 12).map((p) => (Array.isArray(p) ? { a: String(p[0]), b: String(p[1]) } : isObj(p) ? { a: String(p.a ?? p.left ?? p.term ?? ""), b: String(p.b ?? p.right ?? p.def ?? "") } : null)).filter((p): p is { a: string; b: string } => !!p && !!p.a && !!p.b);

export const defs = [
  define({
    type: "match",
    binds: true,
    events: ["finish"],
    props: { pairs: arr(), title: str("", 160) },
    example: { type: "match", pairs: [["HTTP", "Web protocol"], ["SQL", "Query language"], ["CSS", "Styling"]] },
    render(ctx) {
      ctx.el.classList.add("gu-match");
      type S = { seed: number; pick: string | null; done: string[]; tries: number };
      const st = bound<S>(ctx, { seed: 1, pick: null, done: [], tries: 0 });
      const box = h("div", "gu-match-box");
      ctx.el.append(box);
      ctx.effect(() => {
        const list = pairs(ctx.p("pairs"));
        const sv = st();
        const left = list.map((p, i) => ({ id: `a${i}`, text: p.a, k: i }));
        const right = shuffle(list.map((p, i) => ({ id: `b${i}`, text: p.b, k: i })), rng(sv.seed));
        const colA = h("div", "gu-col");
        const colB = h("div", "gu-col");
        const draw = (items: typeof left, into: HTMLElement) => {
          for (const it of items) {
            const done = sv.done.includes(String(it.k));
            const b = button(it.text, `gu-tile${done ? " is-done" : sv.pick === it.id ? " is-on" : ""}`, () => {
              if (done) return;
              if (!sv.pick || sv.pick[0] === it.id[0]) return ctx.set(ctx.key, { ...sv, pick: sv.pick === it.id ? null : it.id });
              const other = Number(sv.pick.slice(1));
              if (other === it.k) {
                const d = [...sv.done, String(it.k)];
                ctx.set(ctx.key, { ...sv, pick: null, done: d });
                if (d.length === list.length) ctx.emit("finish", { tries: sv.tries + 1 });
              } else {
                ctx.set(ctx.key, { ...sv, pick: null, tries: sv.tries + 1 });
                b.classList.add("is-miss");
              }
            }, { "aria-pressed": String(sv.pick === it.id), disabled: done ? "" : undefined });
            into.append(b);
          }
        };
        draw(left, colA);
        draw(right, colB);
        const grid = h("div", "gu-match-grid");
        grid.append(colA, colB);
        const status = h("p", "gu-hint", sv.done.length === list.length && list.length ? `Done in ${sv.tries + 1} tries.` : `${sv.done.length} of ${list.length} matched · ${sv.tries} miss${sv.tries === 1 ? "" : "es"}`);
        box.replaceChildren(grid, status, button("Shuffle", "gu-btn", () => ctx.set(ctx.key, { seed: sv.seed + 1, pick: null, done: [], tries: 0 }), { "data-kind": "quiet" }));
      });
    },
  }),
  define({
    type: "memory",
    binds: true,
    events: ["finish"],
    props: { cards: arr(), pairs: arr(), cols: nump(4, 2, 6) },
    example: { type: "memory", cards: ["🌲", "🌊", "🔥", "⛰️", "☁️", "🌙"] },
    render(ctx) {
      ctx.el.classList.add("gu-memory");
      type S = { seed: number; open: number[]; done: number[]; moves: number };
      const st = bound<S>(ctx, { seed: 1, open: [], done: [], moves: 0 });
      const box = h("div", "gu-mem-grid");
      const info = h("p", "gu-hint", "", { "aria-live": "polite" });
      ctx.el.append(box, info, button("New game", "gu-btn", () => ctx.set(ctx.key, { seed: st().seed + 1, open: [], done: [], moves: 0 }), { "data-kind": "quiet" }));
      let timer: ReturnType<typeof setTimeout> | undefined;
      ctx.onCleanup(() => clearTimeout(timer));
      const deck = (seed: number) => shuffle([...ctx.p<unknown[]>("cards"), ...ctx.p<unknown[]>("cards")].slice(0, 24).map(String), rng(seed));
      ctx.effect(() => {
        const sv = st();
        const d = deck(sv.seed);
        box.style.setProperty("--cols", String(ctx.p<number>("cols")));
        box.replaceChildren(...d.map((face, i) => {
          const up = sv.open.includes(i) || sv.done.includes(i);
          const b = button("", `gu-mem${up ? " is-up" : ""}${sv.done.includes(i) ? " is-done" : ""}`, () => {
            const cur = st();
            if (cur.open.length >= 2 || cur.open.includes(i) || cur.done.includes(i)) return;
            const open = [...cur.open, i];
            if (open.length < 2) return ctx.set(ctx.key, { ...cur, open });
            const hit = deck(cur.seed)[open[0]] === deck(cur.seed)[open[1]];
            ctx.set(ctx.key, { ...cur, open, moves: cur.moves + 1, done: hit ? [...cur.done, ...open] : cur.done });
            clearTimeout(timer);
            timer = setTimeout(() => {
              const now = st();
              const finished = now.done.length === d.length;
              ctx.set(ctx.key, { ...now, open: [] });
              if (hit && finished) ctx.emit("finish", { moves: now.moves });
            }, hit ? 200 : 800);
          }, { "aria-label": up ? face : "Hidden card" });
          b.append(h("span", "gu-mem-face", up ? face : ""));
          return b;
        }));
        info.textContent = sv.done.length === d.length && d.length ? `Cleared in ${sv.moves} moves.` : `${sv.moves} moves`;
      });
    },
  }),
  define({
    type: "slide",
    binds: true,
    events: ["finish"],
    props: { size: nump(3, 2, 5) },
    example: { type: "slide", size: 3 },
    render(ctx) {
      ctx.el.classList.add("gu-slide");
      type S = { tiles: number[]; moves: number };
      const solved = (n: number) => Array.from({ length: n * n }, (_, i) => (i + 1) % (n * n));
      const scramble = (n: number): number[] => {
        // Random legal moves from solved, so the puzzle can always be solved.
        const r = rng(Date.now() & 0xffff);
        const t = solved(n);
        let z = t.indexOf(0);
        let prev = -1;
        for (let i = 0; i < n * n * 12; i++) {
          const c = [z % n > 0 ? z - 1 : -1, z % n < n - 1 ? z + 1 : -1, z >= n ? z - n : -1, z < n * n - n ? z + n : -1].filter((x) => x >= 0 && x !== prev);
          const m = c[Math.floor(r() * c.length)];
          [t[z], t[m]] = [t[m], t[z]];
          prev = z;
          z = m;
        }
        return t;
      };
      const st = bound<S>(ctx, { tiles: scramble(ctx.p<number>("size")), moves: 0 });
      const box = h("div", "gu-slide-grid", undefined, { role: "grid", "aria-label": "Sliding puzzle" });
      const info = h("p", "gu-hint", "", { "aria-live": "polite" });
      ctx.el.append(box, info, button("Shuffle", "gu-btn", () => ctx.set(ctx.key, { tiles: scramble(ctx.p<number>("size")), moves: 0 }), { "data-kind": "quiet" }));
      ctx.effect(() => {
        const n = ctx.p<number>("size");
        let sv = st();
        if (!Array.isArray(sv.tiles) || sv.tiles.length !== n * n) sv = { tiles: scramble(n), moves: 0 };
        box.style.setProperty("--n", String(n));
        const z = sv.tiles.indexOf(0);
        const win = sv.tiles.every((v, i) => v === (i + 1) % (n * n));
        const move = (i: number) => {
          const cur = st();
          const zi = cur.tiles.indexOf(0);
          const near = (Math.abs(zi - i) === n) || (Math.abs(zi - i) === 1 && Math.floor(zi / n) === Math.floor(i / n));
          if (!near) return;
          const t = cur.tiles.slice();
          [t[zi], t[i]] = [t[i], t[zi]];
          ctx.set(ctx.key, { tiles: t, moves: cur.moves + 1 });
          if (t.every((v, k) => v === (k + 1) % (n * n))) ctx.emit("finish", { moves: cur.moves + 1 });
        };
        box.replaceChildren(...sv.tiles.map((v, i) => {
          const b = button(v ? String(v) : "", `gu-sl${v ? "" : " is-empty"}`, () => move(i), { role: "gridcell", "aria-label": v ? `Tile ${v}` : "Empty", tabindex: v && !win ? "0" : "-1" });
          b.disabled = !v || win;
          return b;
        }));
        info.textContent = win ? `Solved in ${sv.moves} moves.` : `${sv.moves} moves`;
        void z;
      });
    },
  }),
  define({
    type: "sim",
    binds: true,
    props: { kind: en(["projectile", "pendulum", "orbit", "growth", "spring"]), params: arr(), title: str("", 160), height: nump(220, 120, 420) },
    example: { type: "sim", kind: "projectile" },
    render(ctx) {
      ctx.el.classList.add("gu-sim");
      const kind = ctx.p<string>("kind");
      const defaults: Record<string, { id: string; label: string; min: number; max: number; step: number; value: number; unit: string }[]> = {
        projectile: [{ id: "angle", label: "Angle", min: 5, max: 85, step: 1, value: 45, unit: "°" }, { id: "speed", label: "Speed", min: 5, max: 40, step: 1, value: 20, unit: " m/s" }, { id: "gravity", label: "Gravity", min: 1, max: 25, step: 0.1, value: 9.8, unit: " m/s²" }],
        pendulum: [{ id: "length", label: "Length", min: 0.2, max: 3, step: 0.1, value: 1, unit: " m" }, { id: "start", label: "Start angle", min: 5, max: 80, step: 1, value: 40, unit: "°" }],
        orbit: [{ id: "speed", label: "Orbital speed", min: 0.4, max: 1.4, step: 0.02, value: 1, unit: "×" }, { id: "ecc", label: "Eccentricity", min: 0, max: 0.8, step: 0.02, value: 0.3, unit: "" }],
        growth: [{ id: "rate", label: "Growth rate", min: 0.1, max: 4, step: 0.05, value: 2.2, unit: "" }, { id: "start", label: "Start share", min: 0.01, max: 0.9, step: 0.01, value: 0.1, unit: "" }],
        spring: [{ id: "k", label: "Stiffness", min: 1, max: 40, step: 1, value: 12, unit: "" }, { id: "damp", label: "Damping", min: 0, max: 3, step: 0.05, value: 0.3, unit: "" }],
      };
      const given = ctx.p<Record<string, unknown>[]>("params").filter(isObj);
      const params = (given.length ? given : defaults[kind] ?? []).slice(0, 5).map((p) => ({ id: String(p.id), label: String(p.label ?? p.id), min: num(p.min, 0), max: num(p.max, 100), step: num(p.step, 1), value: num(p.value, 0), unit: String(p.unit ?? "") }));
      const vals = bound<Record<string, number>>(ctx, Object.fromEntries(params.map((p) => [p.id, p.value])));
      const box = h("div", "gu-sim-controls");
      const stage = h("div", "gu-sim-stage");
      stage.style.height = `${ctx.p<number>("height")}px`;
      const read = h("p", "gu-hint", "", { "aria-live": "off" });
      ctx.el.append(stage, box, read);
      params.forEach((p) => {
        const id = `sim-${ctx.key}-${p.id}`;
        const lab = h("label", "gu-field", undefined, { for: id });
        const out = h("output");
        const input = h("input", "gu-range", undefined, { id, type: "range", min: String(p.min), max: String(p.max), step: String(p.step) });
        input.value = String(vals()[p.id] ?? p.value);
        const row = h("span", "gu-label");
        row.append(h("span", "", p.label), out);
        out.textContent = `${input.value}${p.unit}`;
        input.addEventListener("input", () => {
          out.textContent = `${input.value}${p.unit}`;
          ctx.set(ctx.key, { ...vals(), [p.id]: Number(input.value) });
        });
        lab.append(row, input);
        box.append(lab);
      });
      const svg = s("svg", { width: "100%", height: "100%", class: "gu-sim-svg", role: "img", "aria-label": `${kind} simulation` });
      stage.append(svg);
      const sh = (tag: "circle" | "line" | "path" | "rect" | "text", a: Record<string, string | number>, text?: string) => {
        const n = s(tag, a);
        if (text) n.textContent = text;
        svg.append(n);
        return n;
      };
      let raf = 0;
      let t0 = performance.now();
      let W = 300;
      let H = ctx.p<number>("height");
      const get = (id: string) => num(vals()[id], params.find((p) => p.id === id)?.value ?? 0);
      const frame = (now: number) => {
        raf = 0;
        if (!ctx.visible()) return;
        const t = (now - t0) / 1000;
        svg.replaceChildren();
        svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
        if (kind === "projectile") {
          const a = (get("angle") * Math.PI) / 180;
          const v = get("speed");
          const g = Math.max(0.1, get("gravity"));
          const flight = (2 * v * Math.sin(a)) / g;
          const range = v * Math.cos(a) * flight;
          const peak = (v * Math.sin(a)) ** 2 / (2 * g);
          const sx = (W - 40) / Math.max(range, 1);
          const sy = (H - 40) / Math.max(peak * 1.2, 1);
          const k = Math.min(sx, sy);
          const pt = (tt: number): [number, number] => [20 + v * Math.cos(a) * tt * k, H - 20 - (v * Math.sin(a) * tt - 0.5 * g * tt * tt) * k];
          sh("line", { x1: 20, x2: W - 20, y1: H - 20, y2: H - 20, class: "gu-axis-line" });
          let d = "";
          for (let i = 0; i <= 60; i++) d += `${i ? "L" : "M"}${pt((flight * i) / 60).map((n) => n.toFixed(1)).join(",")}`;
          sh("path", { d, class: "gu-line", stroke: "var(--gu-1)", fill: "none", "stroke-dasharray": "4 4", opacity: 0.6 });
          const [x, y] = pt(Math.min(t % (flight + 1), flight));
          sh("circle", { cx: x, cy: y, r: 6, fill: "var(--gu-1)" });
          read.textContent = `Range ${range.toFixed(1)} m · peak ${peak.toFixed(1)} m · flight ${flight.toFixed(2)} s`;
        } else if (kind === "pendulum") {
          const L = get("length");
          const th0 = (get("start") * Math.PI) / 180;
          const th = th0 * Math.cos(Math.sqrt(9.81 / L) * t);
          const px = W / 2;
          const len = Math.min(H - 50, 40 + L * 55);
          const x = px + Math.sin(th) * len;
          const y = 20 + Math.cos(th) * len;
          sh("line", { x1: px, y1: 20, x2: x, y2: y, class: "gu-edge" });
          sh("circle", { cx: px, cy: 20, r: 3, fill: "var(--faint)" });
          sh("circle", { cx: x, cy: y, r: 12, fill: "var(--gu-1)" });
          read.textContent = `Period ${(2 * Math.PI * Math.sqrt(L / 9.81)).toFixed(2)} s (small-angle approximation)`;
        } else if (kind === "orbit") {
          const e = get("ecc");
          const sp = get("speed");
          const a = Math.min(W / 2 - 30, (H - 30) / 1.6);
          const b = a * Math.sqrt(1 - e * e);
          const cx = W / 2;
          const cy = H / 2;
          sh("path", { d: `M${cx - a},${cy}a${a},${b} 0 1 0 ${2 * a},0a${a},${b} 0 1 0 ${-2 * a},0`, fill: "none", class: "gu-edge" });
          sh("circle", { cx: cx + a * e, cy, r: 9, fill: "var(--wait)" });
          // Kepler's equation by a few Newton steps, so the planet speeds up near the star.
          const M = t * sp * 1.1;
          let E = M;
          for (let i = 0; i < 5; i++) E -= (E - e * Math.sin(E) - M) / (1 - e * Math.cos(E));
          sh("circle", { cx: cx + a * (Math.cos(E)), cy: cy + b * Math.sin(E), r: 6, fill: "var(--gu-1)" });
          read.textContent = "Faster near the star, slower far away.";
        } else if (kind === "growth") {
          const r = get("rate");
          const p0 = get("start");
          const N = 80;
          let p = p0;
          let d = "";
          for (let i = 0; i < N; i++) {
            d += `${i ? "L" : "M"}${(20 + (i / (N - 1)) * (W - 40)).toFixed(1)},${(H - 20 - p * (H - 40)).toFixed(1)}`;
            p = clamp(p + (r / 8) * p * (1 - p), 0, 1);
          }
          sh("line", { x1: 20, x2: W - 20, y1: H - 20, y2: H - 20, class: "gu-axis-line" });
          sh("path", { d, class: "gu-line", stroke: "var(--gu-1)", fill: "none" });
          read.textContent = "Logistic growth: fast at first, then it levels off at the limit.";
        } else {
          const k = get("k");
          const c = get("damp");
          const w = Math.sqrt(k);
          const zeta = c / (2 * w);
          const y = zeta < 1 ? Math.exp(-c * (t % 8) / 2) * Math.cos(w * Math.sqrt(1 - zeta * zeta) * (t % 8)) : Math.exp(-w * (t % 8));
          const base = 28;
          const len = (H - 70) * (0.55 + 0.4 * y);
          let d = `M${W / 2},${base}`;
          for (let i = 1; i <= 14; i++) d += `L${W / 2 + (i % 2 ? 14 : -14)},${base + (len * i) / 15}`;
          d += `L${W / 2},${base + len}`;
          sh("line", { x1: W / 2 - 40, x2: W / 2 + 40, y1: base, y2: base, class: "gu-axis-line" });
          sh("path", { d, class: "gu-edge", fill: "none" });
          sh("rect", { x: W / 2 - 16, y: base + len, width: 32, height: 22, rx: 4, fill: "var(--gu-1)" });
          read.textContent = zeta < 1 ? "Underdamped: it overshoots and settles." : "Overdamped: it settles without bouncing.";
        }
        if (!still()) raf = requestAnimationFrame(frame);
      };
      const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
      // Reduced motion draws one still frame per change instead of animating.
      const run = () => {
        if (raf || !ctx.visible()) return;
        t0 = performance.now();
        raf = requestAnimationFrame(frame);
      };
      const ro = new ResizeObserver(() => {
        W = Math.max(160, stage.clientWidth);
        H = Math.max(100, stage.clientHeight);
        run();
      });
      ro.observe(stage);
      ctx.onVisible(run);
      ctx.effect(() => {
        void vals();
        run();
      });
      ctx.onCleanup(() => {
        ro.disconnect();
        cancelAnimationFrame(raf);
      });
    },
  }),
  define({
    type: "order",
    binds: true,
    events: ["finish"],
    props: { items: arr(), prompt: str("", 300), title: str("", 160) },
    example: { type: "order", prompt: "Put the request lifecycle in order", items: ["DNS lookup", "TCP connect", "TLS handshake", "HTTP request", "Response"] },
    render(ctx) {
      ctx.el.classList.add("gu-order");
      type S = { seq: number[]; checked: boolean };
      const items = () => ctx.p<unknown[]>("items").slice(0, 12).map(String);
      const st = bound<S>(ctx, { seq: [], checked: false });
      const lead = h("p", "gu-q-small");
      const list = h("ol", "gu-order-list");
      const msg = h("p", "gu-verdict", "", { "aria-live": "polite" });
      const row = h("div", "gu-panel-row");
      ctx.el.append(lead, list, msg, row);
      const current = () => {
        const n = items().length;
        const sv = st();
        return Array.isArray(sv.seq) && sv.seq.length === n ? sv.seq : shuffle(items().map((_, i) => i), rng(7)).map((v, i, a) => (n > 1 && a.every((x, k) => x === k) ? a[(i + 1) % n] : v));
      };
      const put = (seq: number[], checked = false) => ctx.set(ctx.key, { seq, checked });
      ctx.effect(() => {
        lead.textContent = ctx.p<string>("prompt") || "Put these in order.";
        const seq = current();
        const sv = st();
        const all = items();
        list.replaceChildren(...seq.map((idx, pos) => {
          const li = h("li", `gu-order-item${sv.checked ? (idx === pos ? " is-right" : " is-wrong") : ""}`);
          li.append(h("span", "gu-order-n", String(pos + 1)), h("span", "gu-order-t", all[idx] ?? ""));
          const up = button("↑", "gu-tool", () => {
            const n = seq.slice();
            [n[pos - 1], n[pos]] = [n[pos], n[pos - 1]];
            put(n);
          }, { "aria-label": `Move ${all[idx]} up`, disabled: pos === 0 ? "" : undefined });
          const down = button("↓", "gu-tool", () => {
            const n = seq.slice();
            [n[pos + 1], n[pos]] = [n[pos], n[pos + 1]];
            put(n);
          }, { "aria-label": `Move ${all[idx]} down`, disabled: pos === seq.length - 1 ? "" : undefined });
          li.append(up, down);
          return li;
        }));
        const right = seq.filter((v, i) => v === i).length;
        msg.textContent = sv.checked ? (right === seq.length ? "Correct order." : `${right} of ${seq.length} in the right place.`) : "";
        msg.className = `gu-verdict ${sv.checked ? (right === seq.length ? "gu-ok" : "gu-bad") : ""}`;
        row.replaceChildren(button("Check", "gu-btn", () => (put(seq, true), right === seq.length || ctx.emit("finish", { right })), { "data-kind": "primary" }), button("Shuffle", "gu-btn", () => put(shuffle(seq, rng(Date.now() & 0xfff))), { "data-kind": "quiet" }));
      });
    },
  }),
];
