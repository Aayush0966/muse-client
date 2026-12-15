// System monitor. Every number comes from the app's own Rust provider
// (src-tauri/src/genui/metrics.rs), read only while the widget is on screen
// and the window is visible. A reading that cannot be had says so; nothing
// here is estimated or invented. Stopping a process is the one action, and it
// goes through the app's approval prompt.
import "../styles/base.css";
import "../styles/charts.css";
import "../styles/system.css";
import { define } from "../core/registry";
import { arr, bool, en, num as nump, str } from "../core/schemas";
import type { Ctx, DataResult } from "../core/types";
import { bytes, button, clamp, duration, h } from "../render/dom";
import { dataNote, path, svgRoot } from "./chartkit";
import { num } from "./shared";

const VIEWS = ["overview", "cpu", "memory", "gpu", "disk", "battery", "network", "processes", "apps", "storage", "info", "services", "temps"] as const;
type Rec = Record<string, unknown>;
const isObj = (v: unknown): v is Rec => !!v && typeof v === "object" && !Array.isArray(v);
const pct = (v: unknown) => `${clamp(num(v), 0, 100).toFixed(num(v) < 10 ? 1 : 0)}%`;
const rate = (v: unknown) => `${bytes(num(v))}/s`;

/** What each view reads from the provider. */
const NEEDS: Record<string, string[]> = {
  overview: ["cpu", "memory", "disk", "battery", "network", "temps"],
  cpu: ["cpu"], memory: ["memory"], gpu: ["gpu"], disk: ["disk"], storage: ["disk"], battery: ["battery"], network: ["network"],
  processes: ["processes"], apps: ["apps"], info: ["info"], services: ["services"], temps: ["temps"],
};

function bar(value: number, tone?: string): HTMLElement {
  const b = h("div", "gu-meter", undefined, { role: "meter", "aria-valuenow": String(Math.round(value)), "aria-valuemin": "0", "aria-valuemax": "100" });
  const f = h("span");
  f.style.width = `${clamp(value, 0, 100)}%`;
  b.dataset.tone = tone ?? (value >= 90 ? "bad" : value >= 75 ? "wait" : "ok");
  b.append(f);
  return b;
}

/** A trace of recent readings, drawn once per sample. */
function trace(values: number[], max: number | null, label: string): SVGElement {
  const w = 240;
  const H = 52;
  const svg = svgRoot(w, H, label);
  svg.setAttribute("class", "gu-svg gu-trace-svg");
  svg.setAttribute("preserveAspectRatio", "none");
  if (values.length < 2) return svg;
  const top = max ?? Math.max(1, ...values) * 1.15;
  const pts = values.map((v, i): [number, number] => [(i / (values.length - 1)) * w, H - 2 - clamp(v / top, 0, 1) * (H - 4)]);
  const area = document.createElementNS("http://www.w3.org/2000/svg", "path");
  area.setAttribute("d", `${path(pts, false)}L${w},${H}L0,${H}Z`);
  area.setAttribute("class", "gu-area");
  area.setAttribute("fill", "var(--gu-1)");
  const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
  line.setAttribute("d", path(pts, false));
  line.setAttribute("class", "gu-line");
  line.setAttribute("stroke", "var(--gu-1)");
  svg.append(area, line);
  return svg;
}

function card(title: string, ...kids: (HTMLElement | SVGElement | string)[]): HTMLElement {
  const c = h("section", "gu-sys-card");
  c.append(h("h4", "gu-sys-h", title));
  for (const k of kids) c.append(typeof k === "string" ? h("p", "gu-hint", k) : k);
  return c;
}
const stat = (label: string, value: string) => {
  const d = h("div", "gu-sys-stat");
  d.append(h("span", "gu-hint", label), h("b", "", value));
  return d;
};
const none = (reason: unknown) => h("p", "gu-hint gu-unavail", typeof reason === "string" && reason ? `Not available: ${reason}` : "Not available on this system.");

export const defs = [
  define({
    type: "system_monitor",
    data: ["app"],
    events: ["select"],
    props: { view: en(VIEWS), every: nump(2, 1, 60), count: nump(8, 3, 30), history: nump(60, 10, 240), title: str("", 160), kill: bool(true), sort: en(["cpu", "memory", "name"]), mounts: arr() },
    example: { type: "system_monitor", view: "overview", every: 2 },
    render(ctx: Ctx) {
      ctx.el.classList.add("gu-sys");
      const body = h("div", "gu-sys-body", undefined, { "aria-live": "off" });
      const note = h("div", "gu-sys-note");
      ctx.el.append(note, body);
      const hist = new Map<string, number[]>();
      const push = (k: string, v: number) => {
        const a = hist.get(k) ?? [];
        a.push(v);
        if (a.length > ctx.p<number>("history")) a.shift();
        hist.set(k, a);
      };
      let last: DataResult | null = null;
      let sortBy = ctx.p<string>("sort");
      const view = () => ctx.p<string>("view");

      const render = () => {
        const r = last;
        note.replaceChildren(dataNote(r));
        if (!r || r.state === "loading") return body.replaceChildren(h("p", "gu-hint", "Reading…"));
        if (r.state === "unavailable" || r.state === "error" || !isObj(r.value)) {
          return body.replaceChildren(none(r.reason));
        }
        const v = r.value as Rec;
        const get = (k: string): Rec | null => (isObj(v[k]) ? (v[k] as Rec) : null);
        const need = (k: string, make: (d: Rec) => HTMLElement | HTMLElement[]) => {
          const d = get(k);
          if (!d) return card(k, none("this reading was not returned"));
          if (d.status !== "ok") return card(k, none(d.reason));
          const out = make(d);
          return Array.isArray(out) ? card(k, ...out) : out;
        };
        const parts: HTMLElement[] = [];
        const kind = view();
        const cpu = () => need("cpu", (d) => {
          const c = card("Processor");
          const total = num(d.percent);
          c.append(stat("Usage", pct(total)), bar(total), trace(hist.get("cpu") ?? [], 100, "Processor usage over time"));
          const cores = Array.isArray(d.cores) ? (d.cores as unknown[]).map((x) => num(x)) : [];
          if (cores.length && kind === "cpu") {
            const g = h("div", "gu-cores");
            cores.slice(0, 64).forEach((x, i) => {
              const cell = h("div", "gu-core", undefined, { title: `Core ${i + 1}: ${pct(x)}` });
              const f = h("span");
              f.style.height = `${clamp(x, 0, 100)}%`;
              cell.append(f);
              g.append(cell);
            });
            c.append(g);
          }
          const load = Array.isArray(d.load) ? (d.load as unknown[]).map((x) => num(x).toFixed(2)).join("  ") : "";
          if (kind === "cpu") c.append(h("p", "gu-hint", [d.model, d.threads ? `${d.threads} threads` : "", load ? `load ${load}` : ""].filter(Boolean).join(" · ")));
          return c;
        });
        const mem = () => need("memory", (d) => {
          const used = num(d.used);
          const total = Math.max(1, num(d.total));
          const c = card("Memory");
          c.append(stat("In use", `${bytes(used)} of ${bytes(total)}`), bar((used / total) * 100), trace(hist.get("mem") ?? [], 100, "Memory use over time"));
          if (kind === "memory") {
            c.append(stat("Available", bytes(num(d.available))));
            if (num(d.swap_total) > 0) c.append(stat("Swap", `${bytes(num(d.swap_used))} of ${bytes(num(d.swap_total))}`), bar((num(d.swap_used) / num(d.swap_total)) * 100));
          }
          return c;
        });
        const disk = (full: boolean) => need("disk", (d) => {
          const c = card(full ? "Storage" : "Disk");
          const wanted = ctx.p<unknown[]>("mounts").map(String);
          const mounts = (Array.isArray(d.mounts) ? (d.mounts as Rec[]) : []).filter((m) => !wanted.length || wanted.includes(String(m.mount)));
          for (const m of mounts.slice(0, full ? 20 : 3)) {
            const total = Math.max(1, num(m.total));
            c.append(stat(`${m.mount}${m.fs ? ` · ${m.fs}` : ""}`, `${bytes(num(m.used))} of ${bytes(total)}`), bar((num(m.used) / total) * 100));
          }
          if (!mounts.length) c.append(none("no mounted disks were listed"));
          return c;
        });
        const bat = () => need("battery", (d) => {
          const c = card("Battery");
          c.append(stat("Charge", pct(d.percent)), bar(num(d.percent), num(d.percent) < 15 ? "bad" : "ok"));
          c.append(h("p", "gu-hint", [String(d.state ?? ""), d.watts ? `${num(d.watts).toFixed(1)} W` : "", d.minutes ? `${duration(num(d.minutes) * 60)} ${/discharg/i.test(String(d.state)) ? "left" : "to full"}` : ""].filter(Boolean).join(" · ")));
          return c;
        });
        const net = () => need("network", (d) => {
          const c = card("Network");
          const list = Array.isArray(d.interfaces) ? (d.interfaces as Rec[]) : [];
          c.append(trace(hist.get("net") ?? [], null, "Network traffic over time"));
          for (const n of list.slice(0, 6)) c.append(stat(String(n.name), `↓ ${rate(n.rx_per_s)}   ↑ ${rate(n.tx_per_s)}`));
          if (!list.length) c.append(none("no active interfaces"));
          return c;
        });
        const temps = () => need("temps", (d) => {
          const c = card("Temperatures");
          const list = Array.isArray(d.sensors) ? (d.sensors as Rec[]) : [];
          for (const s of list.slice(0, 12)) c.append(stat(String(s.name), `${num(s.celsius).toFixed(0)} °C`), bar(num(s.celsius), num(s.celsius) >= 85 ? "bad" : num(s.celsius) >= 70 ? "wait" : "ok"));
          if (!list.length) c.append(none("no sensors reported"));
          return c;
        });
        const procs = (apps: boolean) => need(apps ? "apps" : "processes", (d) => {
          const c = card(apps ? "Apps" : "Processes");
          const list = (Array.isArray(d.list) ? (d.list as Rec[]) : []).slice();
          list.sort((a, b) => (sortBy === "name" ? String(a.name).localeCompare(String(b.name)) : sortBy === "memory" ? num(b.rss) - num(a.rss) : num(b.cpu) - num(a.cpu)));
          const bar2 = h("div", "gu-chips");
          for (const s of ["cpu", "memory", "name"]) bar2.append(button(s === "cpu" ? "Processor" : s === "memory" ? "Memory" : "Name", "gu-chip", () => ((sortBy = s), render()), { "aria-pressed": String(sortBy === s) }));
          c.append(bar2);
          const table = h("div", "gu-proc");
          for (const p of list.slice(0, ctx.p<number>("count") * (kind === "overview" ? 1 : 2))) {
            const row = h("div", "gu-proc-row");
            row.append(h("span", "gu-proc-n", `${String(p.name)}${apps && num(p.count) > 1 ? ` ×${p.count}` : ""}`), h("span", "gu-proc-v", pct(p.cpu)), h("span", "gu-proc-v", bytes(num(p.rss))));
            if (!apps && ctx.p<boolean>("kill") && ctx.host.canAct && num(p.pid) > 1) {
              row.append(button("Stop", "gu-tool", () => {
                ctx.widget.run([{ kind: "app", app: "kill_process", pid: num(p.pid), name: String(p.name).slice(0, 60) }], ctx.scope, ctx.node);
              }, { "aria-label": `Stop ${p.name}, process ${p.pid}`, title: `Stop ${p.name} (asks first)` }));
            } else row.append(h("span"));
            table.append(row);
          }
          c.append(table);
          return c;
        });
        const svc = () => need("services", (d) => {
          const failed = Array.isArray(d.failed) ? (d.failed as Rec[]) : [];
          const c = card("Services");
          if (!failed.length) c.append(h("p", "gu-ok", "No failed services."));
          for (const s of failed.slice(0, 20)) c.append(stat(String(s.name), String(s.description ?? "failed")));
          return c;
        });
        const info = () => need("info", (d) => {
          const c = card("System");
          for (const [k, label] of [["os", "System"], ["kernel", "Kernel"], ["host", "Host"], ["cpu", "Processor"], ["threads", "Threads"]] as const) if (d[k] !== undefined) c.append(stat(label, String(d[k])));
          if (d.uptime_s !== undefined) c.append(stat("Up for", duration(num(d.uptime_s))));
          return c;
        });
        const gpu = () => need("gpu", (d) => {
          const c = card(String(d.name ?? "Graphics"));
          if (d.percent !== undefined) c.append(stat("Usage", pct(d.percent)), bar(num(d.percent)));
          if (d.vram_total) c.append(stat("Video memory", `${bytes(num(d.vram_used))} of ${bytes(num(d.vram_total))}`), bar((num(d.vram_used) / Math.max(1, num(d.vram_total))) * 100));
          if (d.celsius !== undefined) c.append(stat("Temperature", `${num(d.celsius).toFixed(0)} °C`));
          return c;
        });
        const table: Record<string, () => HTMLElement> = { cpu, memory: mem, gpu, disk: () => disk(false), storage: () => disk(true), battery: bat, network: net, processes: () => procs(false), apps: () => procs(true), info, services: svc, temps };
        if (kind === "overview") {
          for (const k of ["cpu", "memory", "disk", "battery", "network", "temps"]) {
            // A part this machine lacks (no battery on a desktop) is left out of the overview.
            const d = get(k);
            if (d && d.status !== "ok" && (k === "battery" || k === "temps")) continue;
            parts.push(table[k === "memory" ? "memory" : k]());
          }
        } else parts.push((table[kind] ?? table.cpu)());
        body.replaceChildren(...parts);
        body.classList.toggle("is-grid", kind === "overview");
      };

      const sample = (r: DataResult) => {
        if (isObj(r.value)) {
          const v = r.value as Rec;
          const cpu = v.cpu;
          if (isObj(cpu) && cpu.status === "ok") push("cpu", num(cpu.percent));
          const m = v.memory;
          if (isObj(m) && m.status === "ok") push("mem", (num(m.used) / Math.max(1, num(m.total))) * 100);
          const n = v.network;
          if (isObj(n) && n.status === "ok" && Array.isArray(n.interfaces)) push("net", (n.interfaces as Rec[]).reduce((s, i) => s + num(i.rx_per_s) + num(i.tx_per_s), 0));
        }
      };
      const kinds = NEEDS[view()] ?? NEEDS.overview;
      ctx.data("system", kinds.join(","), ctx.p<number>("every") * 1000, (r) => {
        last = r;
        if (r.state === "live" || r.state === "simulated") sample(r);
        render();
      });
      ctx.effect(() => {
        void ctx.p("view");
        void ctx.p("count");
        sortBy = ctx.p<string>("sort");
        render();
      });
      ctx.exporter(() => (last && isObj(last.value) ? last.value : null));
    },
  }),
];
