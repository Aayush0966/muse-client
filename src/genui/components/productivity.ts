// Planning tools whose state is the user's: checklists, a kanban board,
// roadmap, calendar, day schedule, habit tracker, goals, priority matrix,
// notes and milestones. Edits persist with the widget (unless persistence is
// off) and are exported with "Copy data"; nothing is sent anywhere.
import "../styles/base.css";
import "../styles/diagrams.css";
import "../styles/productivity.css";
import { define } from "../core/registry";
import { arr, bool, num as nump, str } from "../core/schemas";
import { button, clamp, h } from "../render/dom";
import { bound, num } from "./shared";

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown, n = 200) => String(v ?? "").slice(0, n);
const iso = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const uid = () => Math.random().toString(36).slice(2, 8);

/** A single-line "add" row used by several widgets. */
function adder(placeholder: string, onAdd: (v: string) => void, label = "Add"): HTMLElement {
  const row = h("form", "gu-add");
  const input = h("input", "gu-input", undefined, { type: "text", placeholder, "aria-label": placeholder, maxlength: "160" });
  const b = button(label, "gu-btn", undefined, { type: "submit", "data-kind": "quiet" });
  row.append(input, b);
  row.addEventListener("submit", (e) => {
    e.preventDefault();
    const v = input.value.trim();
    if (!v) return;
    onAdd(v.slice(0, 160));
    input.value = "";
  });
  return row;
}

type Task = { id: string; text: string; done: boolean; due?: string; note?: string };
const tasksOf = (raw: unknown[]): Task[] =>
  raw.slice(0, 200).map((t, i) => (isObj(t) ? { id: text(t.id ?? `t${i}`, 40), text: text(t.text ?? t.label ?? t.title), done: t.done === true, due: t.due ? text(t.due, 20) : undefined, note: t.note ? text(t.note, 300) : undefined } : { id: `t${i}`, text: text(t), done: false })).filter((t) => t.text);

export const defs = [
  define({
    type: "checklist",
    binds: true,
    events: ["change"],
    props: { items: arr(), title: str("", 160), editable: bool(true), progress: bool(true) },
    example: { type: "checklist", items: ["Pick a name", { text: "Draft the plan", done: true }, "Share it"] },
    render(ctx) {
      ctx.el.classList.add("gu-checklist");
      const state = bound<Task[]>(ctx, tasksOf(ctx.p("items")));
      const bar = h("div", "gu-pbar");
      const fill = h("span");
      bar.append(fill);
      const list = h("ul", "gu-tasks");
      const foot = h("div", "gu-hint");
      ctx.el.append(bar, list, foot);
      const put = (t: Task[]) => {
        ctx.set(ctx.key, t.slice(0, 200));
        ctx.emit("change", { done: t.filter((x) => x.done).length, total: t.length });
      };
      if (ctx.p<boolean>("editable")) ctx.el.append(adder("Add a task", (v) => put([...state(), { id: uid(), text: v, done: false }])));
      ctx.effect(() => {
        const t = state();
        const done = t.filter((x) => x.done).length;
        bar.hidden = !ctx.p<boolean>("progress");
        fill.style.width = `${t.length ? (done / t.length) * 100 : 0}%`;
        foot.textContent = `${done} of ${t.length} done`;
        list.replaceChildren(...t.map((x, i) => {
          const li = h("li", `gu-task${x.done ? " is-done" : ""}`);
          const box = h("input", "", undefined, { type: "checkbox", "aria-label": x.text });
          box.checked = x.done;
          box.addEventListener("change", () => put(t.map((y, k) => (k === i ? { ...y, done: box.checked } : y))));
          li.append(box, h("span", "gu-task-t", x.text));
          if (x.due) li.append(h("span", "gu-hint", x.due));
          if (ctx.p<boolean>("editable")) li.append(button("✕", "gu-tool", () => put(t.filter((_, k) => k !== i)), { "aria-label": `Remove ${x.text}` }));
          return li;
        }));
      });
      ctx.exporter(() => state());
    },
  }),
  define({
    type: "kanban",
    binds: true,
    events: ["move"],
    props: { columns: arr(), title: str("", 160), editable: bool(true) },
    example: { type: "kanban", columns: [{ name: "To do", cards: ["Design", "Research"] }, { name: "Doing", cards: ["Build"] }, { name: "Done", cards: [] }] },
    render(ctx) {
      type Col = { name: string; cards: { id: string; text: string }[] };
      const seed = (): Col[] => ctx.p<unknown[]>("columns").filter(isObj).slice(0, 6).map((c) => ({ name: text(c.name ?? c.title, 40), cards: (Array.isArray(c.cards) ? c.cards : []).slice(0, 60).map((x, i) => ({ id: isObj(x) ? text(x.id ?? `c${i}${uid()}`, 20) : `c${i}${uid()}`, text: text(isObj(x) ? (x.text ?? x.title) : x) })) }));
      const state = bound<Col[]>(ctx, seed());
      ctx.el.classList.add("gu-kanban");
      const board = h("div", "gu-board");
      ctx.el.append(board);
      const put = (c: Col[]) => ctx.set(ctx.key, c);
      // Cards move by drag and drop, and by the arrows for keyboards and touch.
      const move = (from: number, idx: number, to: number) => {
        const c = state().map((x) => ({ ...x, cards: x.cards.slice() }));
        if (!c[to] || !c[from]) return;
        const [card] = c[from].cards.splice(idx, 1);
        c[to].cards.push(card);
        put(c);
        ctx.emit("move", { card: card.text, from: c[from].name, to: c[to].name });
      };
      ctx.effect(() => {
        const cols = state();
        const edit = ctx.p<boolean>("editable");
        board.replaceChildren(...cols.map((col, ci) => {
          const el = h("section", "gu-col-k", undefined, { "aria-label": col.name });
          el.append(h("h4", "gu-col-h", `${col.name} `), h("span", "gu-hint", String(col.cards.length)));
          const list = h("div", "gu-cards-k");
          col.cards.forEach((card, k) => {
            const c = h("div", "gu-kcard", undefined, { draggable: edit ? "true" : "false" });
            c.append(h("span", "", card.text));
            if (edit) {
              const tools = h("span", "gu-ktools");
              if (ci > 0) tools.append(button("←", "gu-tool", () => move(ci, k, ci - 1), { "aria-label": `Move ${card.text} to ${cols[ci - 1].name}` }));
              if (ci < cols.length - 1) tools.append(button("→", "gu-tool", () => move(ci, k, ci + 1), { "aria-label": `Move ${card.text} to ${cols[ci + 1].name}` }));
              tools.append(button("✕", "gu-tool", () => put(cols.map((x, i) => (i === ci ? { ...x, cards: x.cards.filter((_, n) => n !== k) } : x))), { "aria-label": `Remove ${card.text}` }));
              c.append(tools);
              c.addEventListener("dragstart", (e) => e.dataTransfer?.setData("text/plain", `${ci}:${k}`));
            }
            list.append(c);
          });
          if (edit) {
            el.addEventListener("dragover", (e) => e.preventDefault());
            el.addEventListener("drop", (e) => {
              e.preventDefault();
              const [f, i] = (e.dataTransfer?.getData("text/plain") ?? "").split(":").map(Number);
              if (Number.isInteger(f) && Number.isInteger(i) && f !== ci) move(f, i, ci);
            });
          }
          el.append(list);
          if (edit) el.append(adder("Add card", (v) => put(cols.map((x, i) => (i === ci ? { ...x, cards: [...x.cards, { id: uid(), text: v }].slice(0, 60) } : x)))));
          return el;
        }));
      });
      ctx.exporter(() => state());
    },
  }),
  define({
    type: "roadmap",
    props: { phases: arr(), title: str("", 160) },
    example: { type: "roadmap", phases: [{ name: "Now", items: ["Auth", "Billing"] }, { name: "Next", items: ["Teams"] }, { name: "Later", items: ["API"] }] },
    render(ctx) {
      ctx.el.classList.add("gu-roadmap");
      ctx.effect(() => {
        ctx.el.replaceChildren(...ctx.p<unknown[]>("phases").filter(isObj).slice(0, 8).map((p, i) => {
          const col = h("section", "gu-phase");
          col.append(h("h4", "gu-col-h", text(p.name ?? p.title, 40)), h("span", "gu-phase-n", String(i + 1)));
          if (p.when) col.append(h("span", "gu-hint", text(p.when, 40)));
          const ul = h("ul", "gu-phase-list");
          for (const it of (Array.isArray(p.items) ? p.items : []).slice(0, 12)) {
            const o: Record<string, unknown> = isObj(it) ? it : { text: it };
            ul.append(h("li", `gu-phase-item${o.done === true ? " is-done" : ""}`, text(o.text ?? o.name, 120)));
          }
          col.append(ul);
          return col;
        }));
      });
    },
  }),
  define({
    type: "calendar",
    binds: true,
    events: ["select"],
    props: { month: str("", 7), events: arr(), weekStart: nump(1, 0, 1), title: str("", 160) },
    example: { type: "calendar", month: "2026-12", events: [{ date: "2026-12-18", label: "Launch" }] },
    render(ctx) {
      ctx.el.classList.add("gu-calendar");
      const now = new Date();
      type S = { y: number; m: number; pick: string | null };
      const given = /^(\d{4})-(\d{2})$/.exec(ctx.p<string>("month"));
      const st = bound<S>(ctx, { y: given ? Number(given[1]) : now.getFullYear(), m: given ? clamp(Number(given[2]) - 1, 0, 11) : now.getMonth(), pick: null });
      const bar = h("div", "gu-cal-bar");
      const grid = h("div", "gu-cal-grid", undefined, { role: "grid" });
      const day = h("div", "gu-detail");
      ctx.el.append(bar, grid, day);
      ctx.effect(() => {
        const s = st();
        const first = new Date(s.y, s.m, 1);
        const ws = ctx.p<number>("weekStart");
        const lead = (first.getDay() - ws + 7) % 7;
        const total = new Date(s.y, s.m + 1, 0).getDate();
        const events = ctx.p<unknown[]>("events").filter(isObj).slice(0, 300);
        const nav = (d: number) => {
          const t = new Date(s.y, s.m + d, 1);
          ctx.set(ctx.key, { y: t.getFullYear(), m: t.getMonth(), pick: null });
        };
        bar.replaceChildren(button("‹", "gu-tool", () => nav(-1), { "aria-label": "Previous month" }), h("b", "gu-cal-title", first.toLocaleDateString(undefined, { month: "long", year: "numeric" })), button("›", "gu-tool", () => nav(1), { "aria-label": "Next month" }), button("Today", "gu-tool", () => ctx.set(ctx.key, { y: now.getFullYear(), m: now.getMonth(), pick: iso(now) })));
        const names = Array.from({ length: 7 }, (_, i) => new Date(2023, 0, 1 + ((i + ws) % 7)).toLocaleDateString(undefined, { weekday: "short" }).slice(0, 2));
        const cells: HTMLElement[] = names.map((n) => h("div", "gu-cal-dow", n));
        for (let i = 0; i < lead; i++) cells.push(h("div"));
        for (let d = 1; d <= total; d++) {
          const key = iso(new Date(s.y, s.m, d));
          const ev = events.filter((e) => text(e.date, 10) === key);
          const b = button("", `gu-cal-day${key === iso(now) ? " is-today" : ""}${s.pick === key ? " is-on" : ""}`, () => {
            ctx.set(ctx.key, { ...s, pick: s.pick === key ? null : key });
            ctx.emit("select", { date: key });
          }, { role: "gridcell", "aria-label": `${key}${ev.length ? `, ${ev.length} event${ev.length > 1 ? "s" : ""}` : ""}` });
          b.append(h("span", "", String(d)));
          if (ev.length) b.append(h("span", "gu-dot"));
          cells.push(b);
        }
        grid.replaceChildren(...cells);
        const evs = events.filter((e) => text(e.date, 10) === s.pick);
        day.hidden = !s.pick;
        day.replaceChildren(...(s.pick ? [h("b", "", s.pick), ...(evs.length ? evs.map((e) => h("p", "", text(e.label ?? e.title))) : [h("p", "gu-hint", "Nothing planned.")])] : []));
      });
    },
  }),
  define({
    type: "schedule",
    props: { items: arr(), start: nump(8, 0, 23), end: nump(18, 1, 24), title: str("", 160) },
    example: { type: "schedule", items: [{ time: "09:00", until: "10:30", label: "Deep work" }, { time: "12:30", until: "13:15", label: "Lunch" }] },
    render(ctx) {
      ctx.el.classList.add("gu-schedule");
      const min = (t: unknown) => {
        const m = /^(\d{1,2}):(\d{2})$/.exec(text(t, 6));
        return m ? Number(m[1]) * 60 + Number(m[2]) : NaN;
      };
      ctx.effect(() => {
        const a = ctx.p<number>("start") * 60;
        const z = Math.max(a + 60, ctx.p<number>("end") * 60);
        const grid = h("div", "gu-sched-grid");
        const px = 44;
        grid.style.height = `${((z - a) / 60) * px}px`;
        for (let t = a; t < z; t += 60) {
          const line = h("div", "gu-sched-hour", `${String(t / 60).padStart(2, "0")}:00`);
          line.style.top = `${((t - a) / 60) * px}px`;
          grid.append(line);
        }
        for (const it of ctx.p<unknown[]>("items").filter(isObj).slice(0, 60)) {
          const s = min(it.time ?? it.start);
          const e = Number.isNaN(min(it.until ?? it.end)) ? s + num(it.minutes, 60) : min(it.until ?? it.end);
          if (Number.isNaN(s) || e <= s) continue;
          const b = h("div", "gu-sched-item", text(it.label ?? it.title, 80));
          b.style.top = `${(clamp(s, a, z) - a) / 60 * px + 1}px`;
          b.style.height = `${Math.max(18, ((clamp(e, a, z) - clamp(s, a, z)) / 60) * px - 2)}px`;
          b.title = `${text(it.time ?? it.start, 6)}–${text(it.until ?? it.end, 6)}`;
          grid.append(b);
        }
        ctx.el.replaceChildren(grid);
      });
    },
  }),
  define({
    type: "habits",
    binds: true,
    props: { habits: arr(), days: nump(7, 3, 31), title: str("", 160) },
    example: { type: "habits", habits: ["Read", "Walk", "Water"], days: 7 },
    render(ctx) {
      ctx.el.classList.add("gu-habits");
      const names = () => ctx.p<unknown[]>("habits").slice(0, 12).map((x) => text(isObj(x) ? x.name : x, 40));
      const state = bound<Record<string, string[]>>(ctx, {});
      ctx.effect(() => {
        const days = ctx.p<number>("days");
        const done = state();
        const today = new Date();
        const dates = Array.from({ length: days }, (_, i) => {
          const d = new Date(today);
          d.setDate(today.getDate() - (days - 1 - i));
          return d;
        });
        const table = h("div", "gu-hab-grid");
        table.style.setProperty("--days", String(days));
        table.append(h("span"), ...dates.map((d) => h("span", "gu-hab-d", d.toLocaleDateString(undefined, { weekday: "narrow" }))), h("span", "gu-hab-d", "🔥"));
        for (const n of names()) {
          const set = new Set(done[n] ?? []);
          table.append(h("span", "gu-hab-n", n));
          for (const d of dates) {
            const k = iso(d);
            const on = set.has(k);
            table.append(button("", `gu-hab${on ? " is-on" : ""}`, () => {
              const next = new Set(done[n] ?? []);
              if (next.has(k)) next.delete(k);
              else next.add(k);
              ctx.set(ctx.key, { ...done, [n]: [...next].sort().slice(-120) });
            }, { "aria-pressed": String(on), "aria-label": `${n}, ${k}` }));
          }
          let streak = 0;
          for (let i = dates.length - 1; i >= 0 && set.has(iso(dates[i])); i--) streak++;
          table.append(h("span", "gu-hab-s", String(streak)));
        }
        ctx.el.replaceChildren(table);
      });
      ctx.exporter(() => state());
    },
  }),
  define({
    type: "goals",
    binds: true,
    props: { goals: arr(), title: str("", 160) },
    example: { type: "goals", goals: [{ name: "Read 12 books", target: 12, value: 4 }, { name: "Run 200 km", target: 200, value: 80, unit: "km" }] },
    render(ctx) {
      ctx.el.classList.add("gu-goals");
      type G = { name: string; target: number; value: number; unit: string };
      const seed = (): G[] => ctx.p<unknown[]>("goals").filter(isObj).slice(0, 10).map((g) => ({ name: text(g.name ?? g.label, 80), target: Math.max(1, num(g.target, 100)), value: num(g.value, 0), unit: text(g.unit, 10) }));
      const state = bound<G[]>(ctx, seed());
      ctx.effect(() => {
        const list = state();
        ctx.el.replaceChildren(...list.map((g, i) => {
          const pct = clamp((g.value / g.target) * 100, 0, 100);
          const row = h("div", "gu-goal");
          const set = (v: number) => ctx.set(ctx.key, list.map((x, k) => (k === i ? { ...x, value: clamp(v, 0, x.target * 5) } : x)));
          const step = Math.max(1, Math.round(g.target / 20));
          const bar = h("div", "gu-pbar", undefined, { role: "progressbar", "aria-valuenow": String(Math.round(pct)), "aria-valuemin": "0", "aria-valuemax": "100", "aria-label": g.name });
          const f = h("span");
          f.style.width = `${pct}%`;
          bar.append(f);
          row.append(h("div", "gu-goal-h"), bar);
          row.firstElementChild!.append(h("b", "", g.name), h("span", "gu-hint", `${g.value} / ${g.target}${g.unit ? ` ${g.unit}` : ""} · ${Math.round(pct)}%`), button("−", "gu-tool", () => set(g.value - step), { "aria-label": `Decrease ${g.name}` }), button("+", "gu-tool", () => set(g.value + step), { "aria-label": `Increase ${g.name}` }));
          return row;
        }));
      });
      ctx.exporter(() => state());
    },
  }),
  define({
    type: "matrix",
    binds: true,
    props: { items: arr(), axes: arr(["Urgent", "Important"]), title: str("", 160), editable: bool(true) },
    example: { type: "matrix", items: [{ text: "Fix outage", q: 1 }, { text: "Plan quarter", q: 2 }, { text: "Reply to email", q: 3 }, { text: "Scroll feed", q: 4 }] },
    render(ctx) {
      ctx.el.classList.add("gu-matrix");
      type It = { id: string; text: string; q: number };
      const seed = (): It[] => ctx.p<unknown[]>("items").filter(isObj).slice(0, 40).map((x, i) => ({ id: `m${i}`, text: text(x.text ?? x.label, 80), q: clamp(Math.trunc(num(x.q ?? x.quadrant, 2)), 1, 4) }));
      const state = bound<It[]>(ctx, seed());
      const names = ["Do first", "Schedule", "Delegate", "Drop"];
      const grid = h("div", "gu-mx");
      ctx.el.append(grid);
      ctx.effect(() => {
        const [a, b] = ctx.p<unknown[]>("axes").map((x) => text(x, 20));
        const list = state();
        grid.replaceChildren(...[1, 2, 3, 4].map((q) => {
          const cell = h("section", `gu-mx-cell gu-mx-${q}`);
          cell.append(h("h4", "gu-col-h", names[q - 1]), h("span", "gu-hint", `${q <= 2 ? b || "Important" : `Not ${(b || "important").toLowerCase()}`}${q % 2 ? ` · ${a || "Urgent"}` : ` · Not ${(a || "urgent").toLowerCase()}`}`));
          for (const it of list.filter((x) => x.q === q)) {
            const c = h("div", "gu-kcard");
            c.append(h("span", "", it.text));
            if (ctx.p<boolean>("editable")) {
              const sel = h("select", "gu-select gu-mini", undefined, { "aria-label": `Move ${it.text}` });
              names.forEach((n, i) => sel.append(h("option", "", n, { value: String(i + 1) })));
              sel.value = String(q);
              sel.addEventListener("change", () => ctx.set(ctx.key, list.map((x) => (x.id === it.id ? { ...x, q: Number(sel.value) } : x))));
              c.append(sel);
            }
            cell.append(c);
          }
          return cell;
        }));
      });
      ctx.exporter(() => state());
    },
  }),
  define({
    type: "notes",
    binds: true,
    props: { text: str("", 20000), placeholder: str("Write here", 80), title: str("", 160), preview: bool(false) },
    example: { type: "notes", placeholder: "Meeting notes" },
    render(ctx) {
      ctx.el.classList.add("gu-notes");
      const value = bound<string>(ctx, ctx.p<string>("text"));
      const area = h("textarea", "gu-textarea", undefined, { rows: "6", "aria-label": ctx.p<string>("title") || "Notes", spellcheck: "true" });
      const foot = h("div", "gu-hint");
      ctx.el.append(area, foot);
      area.addEventListener("input", () => ctx.set(ctx.key, area.value.slice(0, 20000)));
      ctx.effect(() => {
        const v = String(value() ?? "");
        area.placeholder = ctx.p<string>("placeholder");
        if (document.activeElement !== area && area.value !== v) area.value = v;
        foot.textContent = `${v.trim() ? v.trim().split(/\s+/).length : 0} words · saved on this device`;
      });
      ctx.exporter(() => value());
    },
  }),
  define({
    type: "milestones",
    binds: true,
    events: ["change"],
    props: { items: arr(), title: str("", 160), editable: bool(true) },
    example: { type: "milestones", items: [{ name: "Prototype", date: "2026-01-10", done: true }, { name: "Beta", date: "2026-03-01" }, { name: "Launch", date: "2026-05-15" }] },
    render(ctx) {
      ctx.el.classList.add("gu-milestones");
      type M = { name: string; date: string; done: boolean };
      const state = bound<M[]>(ctx, ctx.p<unknown[]>("items").filter(isObj).slice(0, 30).map((x) => ({ name: text(x.name ?? x.label, 80), date: text(x.date, 20), done: x.done === true })));
      const bar = h("div", "gu-pbar");
      const fill = h("span");
      bar.append(fill);
      const list = h("ol", "gu-tl");
      ctx.el.append(bar, list);
      ctx.effect(() => {
        const ms = state();
        const done = ms.filter((x) => x.done).length;
        fill.style.width = `${ms.length ? (done / ms.length) * 100 : 0}%`;
        const today = iso(new Date());
        list.replaceChildren(...ms.map((m, i) => {
          const late = !m.done && /^\d{4}-\d{2}-\d{2}$/.test(m.date) && m.date < today;
          const li = h("li", `gu-tl-item${m.done ? "" : ""}`);
          li.dataset.status = m.done ? "done" : late ? "late" : "";
          const head = ctx.p<boolean>("editable") ? button("", "gu-tl-head", () => {
            ctx.set(ctx.key, ms.map((x, k) => (k === i ? { ...x, done: !x.done } : x)));
            ctx.emit("change", { name: m.name, done: !m.done });
          }, { "aria-pressed": String(m.done) }) : h("div", "gu-tl-head");
          head.append(h("span", "gu-tl-date", m.date), h("span", "gu-tl-label", `${m.done ? "✓ " : ""}${m.name}`), ...(late ? [h("span", "gu-bad", "late")] : []));
          li.append(head);
          return li;
        }));
      });
      ctx.exporter(() => state());
    },
  }),
];
