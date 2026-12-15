// Developer views: terminal output, logs, code, diffs, file trees, JSON, HTTP,
// test results, deployments, git history, dependencies and stack traces.
// They show what Muse or a tool already produced; none of them runs a
// command, makes a request or writes a file.
import hljs from "highlight.js/lib/common";
import "../styles/base.css";
import "../styles/developer.css";
import { define } from "../core/registry";
import { any, arr, bool, en, num as nump, obj, str } from "../core/schemas";
import type { Ctx } from "../core/types";
import { button, copyText, flash, h } from "../render/dom";
import { htmlFrame } from "../render/sandbox";
import { bound, inlineMd, num } from "./shared";

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Highlighted code as DOM. hljs escapes what it colours. */
function highlighted(code: string, lang: string): DocumentFragment | null {
  if (!lang || !hljs.getLanguage(lang)) return null;
  try {
    return document.createRange().createContextualFragment(hljs.highlight(code, { language: lang }).value);
  } catch {
    return null;
  }
}

const ANSI = /\u001b\[([0-9;]*)m/g;
/** ANSI colours as classed spans; every other escape is dropped. */
function ansi(text: string, into: HTMLElement) {
  let cls = "";
  let at = 0;
  const flush = (end: number) => {
    const piece = text.slice(at, end).replace(/\u001b\[[0-9;?]*[A-Za-z]/g, "");
    if (!piece) return;
    if (cls) into.append(h("span", cls, piece));
    else into.append(piece);
  };
  for (const m of text.matchAll(ANSI)) {
    flush(m.index!);
    at = m.index! + m[0].length;
    for (const code of m[1].split(";").map(Number)) {
      if (code === 0 || Number.isNaN(code)) cls = "";
      else if (code === 1) cls = `${cls} b`.trim();
      else if ((code >= 30 && code <= 37) || (code >= 90 && code <= 97)) cls = `${cls.replace(/\bc\d+\b/g, "").trim()} c${code % 10}`.trim();
    }
  }
  flush(text.length);
}

const lineList = (v: unknown, cap = 5000): string[] => (typeof v === "string" ? v.split("\n") : Array.isArray(v) ? v.map(String) : []).slice(0, cap);

const LEVEL = /\b(error|fatal|panic|fail(?:ed)?|exception)\b|\b(warn(?:ing)?)\b|\b(debug|trace)\b/i;
const levelOf = (line: string): string => {
  const m = LEVEL.exec(line);
  return !m ? "info" : m[1] ? "error" : m[2] ? "warn" : "debug";
};

/** A vertical list that only builds the rows in view. */
function virtual(box: HTMLElement, count: () => number, row: (i: number) => HTMLElement, height: number) {
  const space = h("div", "gu-vspace");
  const view = h("div", "gu-vview");
  space.append(view);
  box.replaceChildren(space);
  let frame = 0;
  const paint = () => {
    frame = 0;
    const n = count();
    space.style.height = `${n * height}px`;
    const first = Math.max(0, Math.floor(box.scrollTop / height) - 6);
    const last = Math.min(n, first + Math.ceil(box.clientHeight / height) + 12);
    view.style.transform = `translateY(${first * height}px)`;
    const rows: HTMLElement[] = [];
    for (let i = first; i < last; i++) rows.push(row(i));
    view.replaceChildren(...rows);
  };
  const queue = () => frame || (frame = requestAnimationFrame(paint));
  box.addEventListener("scroll", queue, { passive: true });
  return { paint: queue, stop: () => cancelAnimationFrame(frame) };
}

type Row = { name: string; note?: string; children?: Row[]; status?: string; path: string };

/** Nested rows from nested objects or a flat list of slash paths. */
function rowsOf(value: unknown, paths: unknown[], status: Record<string, unknown>): Row[] {
  const out: Row[] = [];
  const walk = (list: unknown[], into: Row[], prefix: string, depth: number) => {
    for (const raw of list.slice(0, 400)) {
      const o = isObj(raw) ? raw : { name: String(raw) };
      const name = String(o.name ?? o.label ?? "").slice(0, 120);
      const path = `${prefix}${name}`;
      const row: Row = { name, path, note: o.note === undefined && o.version === undefined ? undefined : String(o.note ?? o.version), status: o.status === undefined ? (status[path] as string | undefined) : String(o.status) };
      if (Array.isArray(o.children) && depth < 10) {
        row.children = [];
        walk(o.children, row.children, `${path}/`, depth + 1);
      }
      into.push(row);
    }
  };
  if (Array.isArray(value)) walk(value, out, "", 0);
  else if (isObj(value)) walk([value], out, "", 0);
  for (const p of paths.slice(0, 600)) {
    const parts = String(p).split("/").filter(Boolean);
    let level = out;
    parts.forEach((part, i) => {
      const path = parts.slice(0, i + 1).join("/");
      let row = level.find((r) => r.name === part);
      if (!row) {
        row = { name: part, path, status: i === parts.length - 1 ? (status[path] as string | undefined) : undefined };
        level.push(row);
      }
      if (i < parts.length - 1) level = row.children ??= [];
    });
  }
  const order = (rows: Row[]) => {
    rows.sort((a, b) => Number(!!b.children) - Number(!!a.children) || a.name.localeCompare(b.name));
    for (const r of rows) if (r.children) order(r.children);
  };
  if (paths.length) order(out);
  return out;
}

function treeView(ctx: Ctx, rows: Row[], selected: () => unknown, onPick: (r: Row) => void, openAll: boolean): HTMLElement {
  const root = h("ul", "gu-tree", undefined, { role: "tree" });
  const draw = (list: Row[], into: HTMLElement, depth: number) => {
    for (const r of list) {
      const li = h("li", "", undefined, { role: "treeitem" });
      const line = button("", "gu-tree-row", undefined, { "aria-selected": String(selected() === r.path) });
      line.style.paddingLeft = `${depth * 14 + 6}px`;
      line.append(h("span", "gu-twist", r.children ? "▸" : ""), h("span", r.children ? "gu-folder" : "gu-file", r.name));
      if (r.status) line.append(h("span", `gu-st gu-st-${r.status}`, r.status.slice(0, 1).toUpperCase()));
      if (r.note) line.append(h("span", "gu-tree-note", r.note));
      li.append(line);
      if (r.children) {
        const sub = h("ul", "", undefined, { role: "group" });
        sub.hidden = !(openAll || depth < 1);
        li.setAttribute("aria-expanded", String(!sub.hidden));
        line.querySelector(".gu-twist")!.textContent = sub.hidden ? "▸" : "▾";
        draw(r.children, sub, depth + 1);
        li.append(sub);
        line.addEventListener("click", () => {
          sub.hidden = !sub.hidden;
          li.setAttribute("aria-expanded", String(!sub.hidden));
          line.querySelector(".gu-twist")!.textContent = sub.hidden ? "▸" : "▾";
          ctx.widget.resized();
        });
      } else line.addEventListener("click", () => onPick(r));
      into.append(li);
    }
  };
  draw(rows, root, 0);
  return root;
}

/** Lines changed between two texts: a plain LCS, bounded. */
function diffLines(a: string[], b: string[]): { t: " " | "+" | "-"; text: string; a?: number; b?: number }[] {
  const n = Math.min(a.length, 1200);
  const m = Math.min(b.length, 1200);
  const dp = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
  const out: { t: " " | "+" | "-"; text: string; a?: number; b?: number }[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) out.push({ t: " ", text: a[i], a: ++i, b: ++j });
    else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ t: "-", text: a[i], a: ++i });
    else out.push({ t: "+", text: b[j], b: ++j });
  }
  while (i < n) out.push({ t: "-", text: a[i], a: ++i });
  while (j < m) out.push({ t: "+", text: b[j], b: ++j });
  return out;
}

function parsePatch(text: string) {
  const out: { t: " " | "+" | "-" | "@"; text: string; a?: number; b?: number }[] = [];
  let a = 0;
  let b = 0;
  for (const line of lineList(text, 4000)) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line);
    if (hunk) {
      a = Number(hunk[1]);
      b = Number(hunk[2]);
      out.push({ t: "@", text: line });
    } else if (/^(diff |index |--- |\+\+\+ )/.test(line)) out.push({ t: "@", text: line });
    else if (line.startsWith("+")) out.push({ t: "+", text: line.slice(1), b: b++ });
    else if (line.startsWith("-")) out.push({ t: "-", text: line.slice(1), a: a++ });
    else out.push({ t: " ", text: line.slice(1), a: a++, b: b++ });
  }
  return out;
}

export const defs = [
  define({
    type: "terminal",
    props: { text: str("", 100000), lines: arr(), command: str("", 400), exit: any(), title: str("", 120), height: nump(260, 80, 700), cwd: str("", 200) },
    example: { type: "terminal", command: "npm test", text: "PASS  src/a.test.ts\nPASS  src/b.test.ts\n\nTests: 2 passed", exit: 0 },
    render(ctx) {
      ctx.el.classList.add("gu-term");
      const bar = h("div", "gu-term-bar");
      const body = h("pre", "gu-term-body");
      ctx.el.append(bar, body);
      ctx.effect(() => {
        const text = ctx.p<string>("text") || lineList(ctx.p("lines")).join("\n");
        const cmd = ctx.p<string>("command");
        const code = ctx.p("exit");
        bar.replaceChildren(h("span", "gu-term-cmd", cmd ? `$ ${cmd}` : ctx.p<string>("title") || "Terminal"));
        if (typeof code === "number") bar.append(h("span", `gu-exit ${code === 0 ? "gu-ok" : "gu-bad"}`, code === 0 ? "exit 0" : `exit ${code}`));
        const c = button("Copy", "gu-tool", () => void copyText(text).then((ok) => flash(c, ok ? "Copied" : "Failed")));
        bar.append(c);
        body.style.maxHeight = `${ctx.p<number>("height")}px`;
        body.replaceChildren();
        ansi(text.slice(0, 100000), body);
      });
      ctx.exporter(() => ctx.p<string>("text"));
    },
  }),
  define({
    type: "logs",
    data: ["inline", "ref"],
    props: { lines: any(), source: any(), height: nump(280, 100, 700), follow: bool(false), title: str("", 120) },
    example: { type: "logs", lines: ["12:00:01 INFO server started", "12:00:03 WARN slow query 812ms", "12:00:04 ERROR connection refused", "12:00:05 DEBUG retrying"] },
    render(ctx) {
      ctx.el.classList.add("gu-logs");
      const levels = ["error", "warn", "info", "debug"];
      ctx.widget.state.seed(`${ctx.key}_lv`, levels);
      ctx.widget.state.seed(`${ctx.key}_q`, "");
      const bar = h("div", "gu-logs-bar");
      const q = h("input", "gu-input", undefined, { type: "search", placeholder: "Search logs", "aria-label": "Search logs" });
      const chips = h("div", "gu-chips");
      bar.append(q, chips);
      const box = h("div", "gu-logs-box", undefined, { tabindex: 0, role: "log", "aria-label": "Log lines" });
      const foot = h("div", "gu-table-foot");
      ctx.el.append(bar, box, foot);
      let all: { text: string; level: string }[] = [];
      let view: typeof all = [];
      let remote: unknown;
      const list = virtual(box, () => view.length, (i) => {
        const l = view[i];
        const r = h("div", `gu-log gu-lv-${l.level}`);
        r.append(h("span", "gu-ln", String(all.indexOf(l) + 1)), h("span", "", l.text));
        return r;
      }, 20);
      q.addEventListener("input", () => ctx.set(`${ctx.key}_q`, q.value));
      ctx.onCleanup(list.stop);
      const refilter = () => {
        const on = new Set((ctx.get(`${ctx.key}_lv`) as string[]) ?? levels);
        const needle = String(ctx.get(`${ctx.key}_q`) ?? "").toLowerCase();
        const src = ctx.raw("source") !== undefined && ctx.raw("lines") === undefined ? remote : ctx.p("lines");
        all = lineList(isObj(src) && src.text ? src.text : src).map((text) => ({ text, level: levelOf(text) }));
        view = all.filter((l) => on.has(l.level) && (!needle || l.text.toLowerCase().includes(needle)));
        box.style.height = `${Math.min(ctx.p<number>("height"), Math.max(60, view.length * 20 + 4))}px`;
        foot.textContent = `${view.length} of ${all.length} lines`;
        chips.replaceChildren(...levels.map((lv) => button(`${lv} ${all.filter((l) => l.level === lv).length}`, "gu-chip", () => {
          const next = new Set(on);
          if (next.has(lv)) next.delete(lv);
          else next.add(lv);
          ctx.set(`${ctx.key}_lv`, [...next]);
        }, { "aria-pressed": String(on.has(lv)) })));
        list.paint();
        if (ctx.p<boolean>("follow")) box.scrollTop = box.scrollHeight;
      };
      ctx.effect(refilter);
      if (ctx.raw("source") !== undefined) ctx.data(ctx.raw("source"), undefined, 0, (r) => ((remote = r.value), refilter()));
      ctx.exporter(() => view.map((l) => l.text));
    },
  }),
  define({
    type: "code",
    binds: true,
    props: { code: str("", 60000), lang: str("", 30), title: str("", 160), editable: bool(false), preview: en(["none", "html", "markdown"]), lines: bool(true), height: nump(360, 80, 900) },
    example: { type: "code", lang: "ts", title: "sum.ts", code: "export const sum = (a: number, b: number) => a + b;" },
    render(ctx) {
      ctx.el.classList.add("gu-code");
      const value = bound<string>(ctx, ctx.p<string>("code"));
      const top = h("div", "gu-dev-head");
      const name = h("span");
      const tabs = h("span", "gu-code-tabs");
      top.append(name, tabs);
      const view = h("div", "gu-code-view");
      ctx.el.append(top, view);
      let mode: "code" | "preview" = "code";
      const copy = button("Copy", "gu-tool", () => void copyText(String(value() ?? "")).then((ok) => flash(copy, ok ? "Copied" : "Failed")));
      const paint = () => {
        const text = String(value() ?? "");
        view.style.maxHeight = `${ctx.p<number>("height")}px`;
        view.replaceChildren();
        const prev = ctx.p<string>("preview");
        tabs.replaceChildren();
        if (prev !== "none") {
          for (const m of ["code", "preview"] as const) tabs.append(button(m === "code" ? "Code" : "Preview", "gu-tool", () => ((mode = m), paint()), { "aria-pressed": String(mode === m) }));
        }
        tabs.append(copy);
        if (mode === "preview" && prev !== "none") {
          if (prev === "html") view.append(htmlFrame(text, { allowed: ctx.widget.prefs().html, resized: () => ctx.widget.resized() }));
          else {
            const md = h("div", "gu-md");
            md.append(inlineMd(text, (u) => ctx.host.open(u)));
            view.append(md);
          }
          return;
        }
        if (ctx.p<boolean>("editable")) {
          const area = h("textarea", "gu-textarea gu-edit", undefined, { spellcheck: false, "aria-label": "Code" });
          area.value = text;
          area.rows = Math.min(24, Math.max(4, text.split("\n").length));
          area.addEventListener("input", () => ctx.set(ctx.key, area.value.slice(0, 60000)));
          view.append(area);
          return;
        }
        const pre = h("pre", "gu-pre");
        const code = h("code");
        const frag = highlighted(text, ctx.p<string>("lang"));
        if (frag) code.append(frag);
        else code.textContent = text;
        pre.append(code);
        if (ctx.p<boolean>("lines") && text.split("\n").length > 1) {
          const nums = h("div", "gu-gutter", text.split("\n").map((_, i) => i + 1).join("\n"));
          const row = h("div", "gu-code-row");
          row.append(nums, pre);
          view.append(row);
        } else view.append(pre);
      };
      ctx.effect(() => {
        name.textContent = ctx.p<string>("title") || ctx.p<string>("lang") || "Code";
        void value();
        if (!ctx.p<boolean>("editable") || mode === "preview") paint();
        else if (!view.querySelector("textarea")) paint();
      });
      ctx.exporter(() => value());
    },
  }),
  define({
    type: "diff",
    props: { old: str("", 60000), new: str("", 60000), patch: str("", 100000), title: str("", 160), split: bool(false), context: nump(3, 0, 20) },
    example: { type: "diff", title: "greet.ts", old: "const hi = 'hello';\nconsole.log(hi);", new: "const hi = 'hello, world';\nconsole.log(hi);\nexport {};" },
    render(ctx) {
      ctx.el.classList.add("gu-diff");
      const top = h("div", "gu-dev-head");
      const body = h("div", "gu-diff-body");
      ctx.el.append(top, body);
      let split = ctx.p<boolean>("split");
      ctx.effect(() => {
        const patch = ctx.p<string>("patch");
        const rows = patch ? parsePatch(patch) : diffLines(lineList(ctx.p("old"), 1200), lineList(ctx.p("new"), 1200));
        const add = rows.filter((r) => r.t === "+").length;
        const del = rows.filter((r) => r.t === "-").length;
        top.replaceChildren(h("span", "", ctx.p<string>("title") || "Changes"), h("span", "gu-diffstat", `+${add}  −${del}`));
        const mode = button(split ? "Unified" : "Split", "gu-tool", () => ((split = !split), ctx.widget.state.set("$split", split), void 0));
        top.append(mode);
        void ctx.get("$split");
        // Unchanged stretches fold to the context around changes.
        const keep = new Array(rows.length).fill(false);
        const near = ctx.p<number>("context");
        rows.forEach((r, i) => {
          if (r.t === " ") return;
          for (let k = Math.max(0, i - near); k <= Math.min(rows.length - 1, i + near); k++) keep[k] = true;
        });
        body.replaceChildren();
        const frame = h("div", split ? "gu-diff-split" : "gu-diff-unified");
        let skipped = 0;
        const gap = () => {
          if (skipped) frame.append(h("div", "gu-diff-gap", `${skipped} unchanged line${skipped === 1 ? "" : "s"}`));
          skipped = 0;
        };
        rows.forEach((r, i) => {
          if (!keep[i] && r.t === " " && !patch) return void skipped++;
          gap();
          if (split && r.t !== "@") {
            const line = h("div", "gu-diff-pair");
            line.append(h("div", `gu-dl ${r.t === "-" ? "is-del" : ""}`, r.t === "+" ? "" : r.text), h("div", `gu-dl ${r.t === "+" ? "is-add" : ""}`, r.t === "-" ? "" : r.text));
            frame.append(line);
            return;
          }
          const line = h("div", `gu-dl ${r.t === "+" ? "is-add" : r.t === "-" ? "is-del" : r.t === "@" ? "is-hunk" : ""}`);
          line.append(h("span", "gu-ln", String(r.a ?? "")), h("span", "gu-ln", String(r.b ?? "")), h("span", "gu-sign", r.t === " " ? "" : r.t === "@" ? "" : r.t), h("span", "gu-dtext", r.text));
          frame.append(line);
        });
        gap();
        body.append(frame);
      });
      ctx.exporter(() => ({ old: ctx.p("old"), new: ctx.p("new"), patch: ctx.p("patch") }));
    },
  }),
  define({
    type: "filetree",
    binds: true,
    events: ["select"],
    props: { tree: any(), paths: arr(), status: obj(), open: bool(false), title: str("", 120) },
    example: { type: "filetree", paths: ["src/main.ts", "src/app/App.tsx", "package.json"], status: { "src/main.ts": "modified", "package.json": "added" } },
    render(ctx) {
      ctx.el.classList.add("gu-filetree");
      const sel = bound<string | null>(ctx, null);
      const box = h("div", "gu-tree-box");
      ctx.el.append(box);
      ctx.effect(() => {
        const rows = rowsOf(ctx.p("tree"), ctx.p<unknown[]>("paths"), ctx.p<Record<string, unknown>>("status"));
        box.replaceChildren(treeView(ctx, rows, sel, (r) => {
          ctx.set(ctx.key, r.path);
          ctx.emit("select", { path: r.path, name: r.name });
        }, ctx.p<boolean>("open")));
      });
    },
  }),
  define({
    type: "json",
    props: { data: any(), text: str("", 100000), open: nump(2, 0, 8), title: str("", 120) },
    example: { type: "json", data: { name: "muse", tags: ["a", "b"], nested: { ok: true, n: 3 } } },
    render(ctx) {
      ctx.el.classList.add("gu-json");
      const box = h("div", "gu-json-box");
      const err = h("p", "gu-error");
      err.hidden = true;
      ctx.el.append(err, box);
      const node = (key: string | null, value: unknown, depth: number, path: string): HTMLElement => {
        const li = h("div", "gu-j");
        const compound = value !== null && typeof value === "object";
        const rowEl = button("", "gu-j-row", undefined, { title: path || "$" });
        rowEl.append(h("span", "gu-twist", compound ? "▾" : ""));
        if (key !== null) rowEl.append(h("span", "gu-j-key", `${key}: `));
        if (!compound) {
          rowEl.append(h("span", `gu-j-${value === null ? "null" : typeof value}`, typeof value === "string" ? JSON.stringify(value.length > 300 ? `${value.slice(0, 300)}…` : value) : String(value)));
          rowEl.addEventListener("click", () => void copyText(typeof value === "string" ? value : String(value)));
          li.append(rowEl);
          return li;
        }
        const entries = Array.isArray(value) ? value.map((v, i) => [String(i), v] as const) : Object.entries(value as object);
        rowEl.append(h("span", "gu-j-meta", Array.isArray(value) ? `[${entries.length}]` : `{${entries.length}}`));
        const kids = h("div", "gu-j-kids");
        let built = false;
        const set = (open: boolean) => {
          kids.hidden = !open;
          rowEl.querySelector(".gu-twist")!.textContent = open ? "▾" : "▸";
          if (open && !built) {
            built = true;
            for (const [k, v] of entries.slice(0, 200)) kids.append(node(k, v, depth + 1, `${path}${Array.isArray(value) ? `[${k}]` : `.${k}`}`));
            if (entries.length > 200) kids.append(h("div", "gu-hint", `… ${entries.length - 200} more`));
          }
          ctx.widget.resized();
        };
        rowEl.addEventListener("click", () => set(Boolean(kids.hidden)));
        li.append(rowEl, kids);
        set(depth < ctx.p<number>("open"));
        return li;
      };
      ctx.effect(() => {
        let value = ctx.p<unknown>("data");
        err.hidden = true;
        const t = ctx.p<string>("text");
        if (value === undefined && t) {
          try {
            value = JSON.parse(t);
          } catch (e) {
            err.hidden = false;
            err.textContent = `Not valid JSON: ${(e as Error).message}`;
          }
        }
        box.replaceChildren(value === undefined ? h("span", "gu-hint", "No data.") : node(null, value, 0, "$"));
      });
      ctx.exporter(() => ctx.p("data") ?? ctx.p("text"));
    },
  }),
  define({
    type: "http",
    props: { method: str("GET", 10), url: str("", 800), headers: obj(), body: any(), response: obj(), title: str("", 120) },
    example: { type: "http", method: "POST", url: "https://api.example.com/v1/login", headers: { "Content-Type": "application/json" }, body: { user: "ada" }, response: { status: 200, ms: 84, body: { token: "…" } } },
    render(ctx) {
      ctx.el.classList.add("gu-http");
      ctx.effect(() => {
        const method = ctx.p<string>("method").toUpperCase().slice(0, 8);
        const url = ctx.p<string>("url");
        const body = ctx.p<unknown>("body");
        const res = ctx.p<Record<string, unknown>>("response");
        const heads = ctx.p<Record<string, unknown>>("headers");
        const text = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v, null, 2) ?? "");
        const block = (title: string, ...kids: (HTMLElement | string)[]) => {
          const b = h("div", "gu-http-block");
          b.append(h("div", "gu-dev-head", title), ...kids.map((k) => (typeof k === "string" ? h("pre", "gu-pre", k) : k)));
          return b;
        };
        const line = h("div", "gu-http-line");
        line.append(h("span", `gu-method gu-m-${method.toLowerCase()}`, method), h("span", "gu-http-url", url));
        const curl = button("Copy as curl", "gu-tool", () => {
          const parts = [`curl -X ${method} '${url.replace(/'/g, "%27")}'`, ...Object.entries(heads).slice(0, 20).map(([k, v]) => `-H '${k}: ${String(v).replace(/'/g, "")}'`)];
          if (body !== undefined) parts.push(`-d '${text(body).replace(/'/g, "'\\''")}'`);
          void copyText(parts.join(" \\\n  ")).then((ok) => flash(curl, ok ? "Copied" : "Failed"));
        });
        line.append(curl);
        const parts: HTMLElement[] = [line, block("Request", Object.keys(heads).length ? Object.entries(heads).map(([k, v]) => `${k}: ${v}`).join("\n") : "No headers", ...(body !== undefined ? [text(body)] : []))];
        if (Object.keys(res).length) {
          const status = num(res.status, 0);
          const head2 = h("div", "gu-http-line");
          head2.append(h("span", `gu-status ${status >= 400 ? "gu-bad" : status >= 300 ? "gu-wait" : "gu-ok"}`, `${status || "—"}`), h("span", "gu-hint", res.ms !== undefined ? `${num(res.ms)} ms` : ""));
          parts.push(head2, block("Response", ...(isObj(res.headers) ? [Object.entries(res.headers).map(([k, v]) => `${k}: ${v}`).join("\n")] : []), ...(res.body !== undefined ? [text(res.body)] : [])));
        }
        parts.push(h("p", "gu-hint", "A preview only. Nothing was sent."));
        ctx.el.replaceChildren(...parts);
      });
    },
  }),
  define({
    type: "tests",
    binds: true,
    props: { cases: arr(), passed: nump(-1), failed: nump(-1), skipped: nump(-1), title: str("", 120), duration: nump(-1) },
    example: { type: "tests", cases: [{ name: "adds numbers", status: "pass", ms: 3 }, { name: "rejects empty", status: "fail", error: "expected 400, got 200" }, { name: "legacy path", status: "skip" }] },
    render(ctx) {
      ctx.el.classList.add("gu-tests");
      const filter = bound<string>(ctx, "all");
      const sum = h("div", "gu-tests-sum");
      const bar = h("div", "gu-tests-bar");
      const tabs = h("div", "gu-chips");
      const list = h("div", "gu-tests-list");
      ctx.el.append(sum, bar, tabs, list);
      ctx.effect(() => {
        const cases = ctx.p<Record<string, unknown>[]>("cases").filter(isObj).slice(0, 500);
        const count = (s: string) => cases.filter((c) => String(c.status) === s).length;
        const p = ctx.p<number>("passed") >= 0 ? ctx.p<number>("passed") : count("pass");
        const f = ctx.p<number>("failed") >= 0 ? ctx.p<number>("failed") : count("fail");
        const k = ctx.p<number>("skipped") >= 0 ? ctx.p<number>("skipped") : count("skip");
        const total = Math.max(1, p + f + k);
        sum.replaceChildren(h("span", `gu-big ${f ? "gu-bad" : "gu-ok"}`, f ? `${f} failing` : "All passing"), h("span", "gu-hint", `${p} passed · ${f} failed · ${k} skipped${ctx.p<number>("duration") >= 0 ? ` · ${ctx.p<number>("duration")} ms` : ""}`));
        bar.replaceChildren(...[["pass", p], ["fail", f], ["skip", k]].map(([s, n]) => {
          const seg = h("span", `gu-seg-${s}`);
          seg.style.flexGrow = String(n);
          return seg;
        }));
        const cur = filter();
        tabs.replaceChildren(...["all", "pass", "fail", "skip"].map((s) => button(`${s} ${s === "all" ? cases.length : count(s)}`, "gu-chip", () => ctx.set(ctx.key, s), { "aria-pressed": String(cur === s) })));
        void total;
        list.replaceChildren(...cases.filter((c) => cur === "all" || String(c.status) === cur).map((c) => {
          const d = h("details", `gu-case gu-case-${c.status}`);
          const s = h("summary");
          s.append(h("span", "gu-mark-t", c.status === "pass" ? "✓" : c.status === "fail" ? "✕" : "–"), h("span", "", String(c.name ?? "")), h("span", "gu-hint", c.ms !== undefined ? `${num(c.ms)} ms` : ""));
          d.append(s);
          if (c.error) d.append(h("pre", "gu-pre", String(c.error).slice(0, 3000)));
          else s.style.pointerEvents = "none";
          if (c.status === "fail") d.open = true;
          return d;
        }));
      });
    },
  }),
  define({
    type: "deploy",
    events: ["open"],
    props: { stages: arr(), env: str("", 40), url: str("", 400), version: str("", 40), title: str("", 120) },
    example: { type: "deploy", env: "production", version: "v0.3.0", stages: [{ name: "Build", status: "done", ms: 41000 }, { name: "Test", status: "done" }, { name: "Deploy", status: "running" }, { name: "Verify", status: "pending" }] },
    render(ctx) {
      ctx.el.classList.add("gu-deploy");
      ctx.effect(() => {
        const stages = ctx.p<Record<string, unknown>[]>("stages").filter(isObj).slice(0, 12);
        const top = h("div", "gu-dev-head");
        top.append(h("span", "", `${ctx.p<string>("title") || "Deployment"}${ctx.p<string>("env") ? ` → ${ctx.p<string>("env")}` : ""}`), h("span", "gu-hint", ctx.p<string>("version")));
        const row = h("ol", "gu-stages");
        for (const st of stages) {
          const li = h("li", `gu-stage-item is-${String(st.status ?? "pending")}`);
          li.append(h("span", "gu-stage-dot", st.status === "done" ? "✓" : st.status === "failed" ? "✕" : ""), h("span", "gu-stage-name", String(st.name ?? "")));
          if (st.ms !== undefined) li.append(h("span", "gu-hint", `${(num(st.ms) / 1000).toFixed(1)}s`));
          if (st.detail) li.title = String(st.detail);
          row.append(li);
        }
        ctx.el.replaceChildren(top, row);
        const url = ctx.p<string>("url");
        if (url) ctx.el.append(button(url, "gu-link", (e) => e.isTrusted && ctx.host.open(url)));
        ctx.el.setAttribute("aria-live", "polite");
      });
    },
  }),
  define({
    type: "gitgraph",
    binds: true,
    events: ["select"],
    props: { commits: arr(), title: str("", 120) },
    example: { type: "gitgraph", commits: [{ id: "a1", msg: "Merge feature", branch: "main", parents: ["b2", "c3"] }, { id: "b2", msg: "Fix bug", branch: "main", parents: ["d4"] }, { id: "c3", msg: "Add widget", branch: "feature", parents: ["d4"] }, { id: "d4", msg: "Initial", branch: "main", parents: [] }] },
    render(ctx) {
      ctx.el.classList.add("gu-gitgraph");
      const sel = bound<string | null>(ctx, null);
      const box = h("div", "gu-git-box");
      ctx.el.append(box);
      ctx.effect(() => {
        const commits = ctx.p<Record<string, unknown>[]>("commits").filter(isObj).slice(0, 80);
        const lanes = [...new Set(commits.map((c) => String(c.branch ?? "main")))];
        const row = 30;
        const col = 18;
        const idx = new Map(commits.map((c, i) => [String(c.id), i]));
        const W = 14 + lanes.length * col;
        const svgBox = h("div", "gu-git-svg");
        const NS = "http://www.w3.org/2000/svg";
        const svg = document.createElementNS(NS, "svg");
        svg.setAttribute("width", String(W));
        svg.setAttribute("height", String(commits.length * row));
        svg.setAttribute("aria-hidden", "true");
        const X = (c: Record<string, unknown>) => 9 + lanes.indexOf(String(c.branch ?? "main")) * col;
        commits.forEach((c, i) => {
          for (const p of Array.isArray(c.parents) ? c.parents : []) {
            const j = idx.get(String(p));
            if (j === undefined) continue;
            const pa = commits[j];
            const line = document.createElementNS(NS, "path");
            const x1 = X(c);
            const x2 = X(pa);
            line.setAttribute("d", x1 === x2 ? `M${x1},${i * row + 15}L${x2},${j * row + 15}` : `M${x1},${i * row + 15}C${x1},${i * row + 15 + row} ${x2},${j * row + 15 - row} ${x2},${j * row + 15}`);
            line.setAttribute("class", "gu-git-line");
            line.setAttribute("stroke", `var(--gu-${(lanes.indexOf(String(pa.branch ?? "main")) % 8) + 1})`);
            svg.append(line);
          }
        });
        commits.forEach((c, i) => {
          const dot = document.createElementNS(NS, "circle");
          dot.setAttribute("cx", String(X(c)));
          dot.setAttribute("cy", String(i * row + 15));
          dot.setAttribute("r", Array.isArray(c.parents) && c.parents.length > 1 ? "5.5" : "4.5");
          dot.setAttribute("fill", `var(--gu-${(lanes.indexOf(String(c.branch ?? "main")) % 8) + 1})`);
          dot.setAttribute("class", "gu-git-dot");
          svg.append(dot);
        });
        svgBox.append(svg);
        const list = h("div", "gu-git-list");
        list.style.width = `calc(100% - ${W}px)`;
        commits.forEach((c) => {
          const r = button("", `gu-git-row${sel() === String(c.id) ? " is-selected" : ""}`, () => {
            ctx.set(ctx.key, sel() === String(c.id) ? null : String(c.id));
            ctx.emit("select", { id: c.id, message: c.msg });
          });
          r.style.height = `${row}px`;
          r.append(h("span", "gu-git-id", String(c.id).slice(0, 7)), h("span", "gu-git-msg", String(c.msg ?? "")), h("span", "gu-badge", String(c.branch ?? "main")));
          list.append(r);
        });
        box.replaceChildren(svgBox, list);
        for (const lane of lanes) void lane;
      });
    },
  }),
  define({
    type: "commits",
    binds: true,
    events: ["select"],
    props: { commits: arr(), source: any(), title: str("", 120) },
    example: { type: "commits", commits: [{ hash: "a1b2c3d", msg: "Add widget engine", author: "Ada", date: "Today", files: 12 }, { hash: "9f8e7d6", msg: "Fix scroll jump", author: "Ada", date: "Yesterday", files: 2 }] },
    render(ctx) {
      ctx.el.classList.add("gu-commits");
      const sel = bound<string | null>(ctx, null);
      ctx.effect(() => {
        ctx.el.replaceChildren(
          ...ctx.p<Record<string, unknown>[]>("commits").filter(isObj).slice(0, 100).map((c) => {
            const hash = String(c.hash ?? c.id ?? "");
            const r = button("", `gu-commit${sel() === hash ? " is-selected" : ""}`, () => {
              ctx.set(ctx.key, sel() === hash ? null : hash);
              ctx.emit("select", { hash, message: c.msg });
            });
            r.append(h("span", "gu-git-msg", String(c.msg ?? c.message ?? "")), h("span", "gu-hint", [c.author, c.date, c.files !== undefined ? `${c.files} files` : ""].filter(Boolean).join(" · ")), h("code", "gu-git-id", hash.slice(0, 7)));
            return r;
          }),
        );
      });
    },
  }),
  define({
    type: "deps",
    binds: true,
    props: { tree: any(), title: str("", 120), open: bool(false) },
    example: { type: "deps", tree: { name: "muse-client", version: "0.2.5", children: [{ name: "react", version: "19.1", children: [{ name: "scheduler", version: "0.26" }] }, { name: "marked", version: "18.4" }] } },
    render(ctx) {
      ctx.el.classList.add("gu-filetree");
      const sel = bound<string | null>(ctx, null);
      const box = h("div", "gu-tree-box");
      const foot = h("div", "gu-table-foot");
      ctx.el.append(box, foot);
      ctx.effect(() => {
        const rows = rowsOf(ctx.p("tree"), [], {});
        let n = 0;
        const count = (r: Row[]) => r.forEach((x) => (n++, x.children && count(x.children)));
        count(rows);
        foot.textContent = `${n} package${n === 1 ? "" : "s"}`;
        box.replaceChildren(treeView(ctx, rows, sel, (r) => ctx.set(ctx.key, r.path), ctx.p<boolean>("open")));
      });
    },
  }),
  define({
    type: "trace",
    binds: true,
    props: { error: str("", 200), message: str("", 1000), frames: arr(), app: str("", 200), title: str("", 120) },
    example: { type: "trace", error: "TypeError", message: "Cannot read properties of undefined (reading 'id')", frames: [{ fn: "render", file: "src/chat/main.ts", line: 436, app: true }, { fn: "emit", file: "node_modules/lib/index.js", line: 12 }] },
    render(ctx) {
      ctx.el.classList.add("gu-trace");
      const all = bound<boolean>(ctx, false);
      ctx.effect(() => {
        const frames = ctx.p<Record<string, unknown>[]>("frames").filter(isObj).slice(0, 60);
        const app = ctx.p<string>("app");
        const mine = (f: Record<string, unknown>) => f.app === true || (!!app && String(f.file ?? "").includes(app)) || (!/node_modules|\/usr\/|\bstd\b|<anonymous>/.test(String(f.file ?? "")) && f.app !== false && !app);
        const head2 = h("div", "gu-trace-head");
        head2.append(h("b", "gu-bad", ctx.p<string>("error")), h("span", "", ctx.p<string>("message")));
        const toggle = button(all() ? "Hide library frames" : "Show all frames", "gu-tool", () => ctx.set(ctx.key, !all()));
        const list = h("ol", "gu-frames");
        for (const f of frames.filter((x) => all() || mine(x))) {
          const li = h("li", `gu-frame${mine(f) ? " is-app" : ""}`);
          li.append(h("span", "gu-fn", String(f.fn ?? "(anonymous)")), h("span", "gu-hint", `${String(f.file ?? "")}${f.line !== undefined ? `:${f.line}` : ""}${f.col !== undefined ? `:${f.col}` : ""}`));
          const b = button("Copy location", "gu-tool", () => void copyText(`${f.file}:${f.line ?? ""}`).then((ok) => flash(b, ok ? "Copied" : "Failed")));
          li.append(b);
          list.append(li);
        }
        ctx.el.replaceChildren(head2, list, ...(frames.length && frames.some((f) => !mine(f)) ? [toggle] : []));
      });
    },
  }),
];
