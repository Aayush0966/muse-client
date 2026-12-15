// Turns a Doc into DOM. Each node gets its element, a Ctx for its component
// to read props and state through, and a lifetime: when the node is hidden by
// `show`, repeated again by `each`, or the widget ends, everything it started
// (effects, timers, data subscriptions, listeners) ends with it.
import { clean, safeKey } from "../core/clean";
import { getDef } from "../core/registry";
import { coerce } from "../core/schemas";
import type { Ctx, DataResult, Host, Node, Scope } from "../core/types";
import { LIMITS } from "../core/types";
import { subscribe, type Handle } from "../data/subscriptions";
import { evaluate, fill, isTemplate, show } from "../expressions/evaluator";
import { h } from "./dom";
import type { Widget } from "./widget";

/** A set of cleanups that run together. */
export class Life {
  private fns: (() => void)[] = [];
  private ended = false;
  add(fn: () => void) {
    if (this.ended) fn();
    else this.fns.push(fn);
  }
  child(): Life {
    const life = new Life();
    this.add(() => life.end());
    return life;
  }
  end() {
    if (this.ended) return;
    this.ended = true;
    for (const fn of this.fns.splice(0).reverse()) {
      try {
        fn();
      } catch (e) {
        console.error("genui cleanup failed", e);
      }
    }
  }
}

const templated = new WeakMap<object, boolean>();

function hasTemplate(value: unknown, depth = 0): boolean {
  if (typeof value === "string") return isTemplate(value);
  if (!value || typeof value !== "object" || depth > 6) return false;
  const known = templated.get(value);
  if (known !== undefined) return known;
  let found = false;
  const items = Array.isArray(value) ? value.slice(0, 400) : Object.values(value).slice(0, 200);
  for (const item of items) {
    if (hasTemplate(item, depth + 1)) {
      found = true;
      break;
    }
  }
  templated.set(value, found);
  return found;
}

/** A prop with its `{{ }}` filled. Values with nothing to fill are returned as they are. */
export function evalProp(raw: unknown, scope: Scope, onError: (m: string) => void, depth = 0): unknown {
  if (typeof raw === "string") return fill(raw, scope, onError);
  if (!raw || typeof raw !== "object" || depth > 6 || !hasTemplate(raw)) return raw;
  if (Array.isArray(raw)) return raw.map((v) => evalProp(v, scope, onError, depth + 1));
  const out: Record<string, unknown> = Object.create(null);
  for (const key of Object.keys(raw)) out[key] = evalProp((raw as Record<string, unknown>)[key], scope, onError, depth + 1);
  return out;
}

function failed(el: HTMLElement, what: string, error: unknown) {
  el.replaceChildren(h("div", "gu-error", `${what} could not be shown: ${error instanceof Error ? error.message : String(error)}`));
  el.setAttribute("role", "note");
}

export function renderNode(w: Widget, node: Node, into: HTMLElement, scope: Scope, life: Life) {
  if (node.each) return repeat(w, node, into, scope, life);
  one(w, node, into, scope, life);
}

/** `each`: one copy per item, redrawn when the list changes. */
function repeat(w: Widget, node: Node, into: HTMLElement, scope: Scope, life: Life) {
  const holder = h("div", "gu-each");
  into.append(holder);
  const { source, as } = node.each!;
  let inner = life.child();
  let last = "";
  const stop = w.store.effect(() => {
    const raw = typeof source === "string" ? evaluate(source, scope, (m) => w.note(`${node.path}.each: ${m}`)) : evalProp(source, scope, (m) => w.note(`${node.path}.each: ${m}`));
    const list = (Array.isArray(raw) ? raw : typeof raw === "number" ? Array.from({ length: Math.max(0, Math.min(raw, LIMITS.each)) }, (_, i) => i) : []).slice(0, LIMITS.each);
    const key = JSON.stringify(list);
    if (key === last) return;
    last = key;
    inner.end();
    inner = life.child();
    holder.replaceChildren();
    list.forEach((item, i) => {
      const layer: Record<string, unknown> = { [as]: clean(item), i, index: i, count: list.length };
      const local: Scope = { get: (n) => (n in layer ? layer[n] : scope.get(n)), has: (n) => n in layer || scope.has(n) };
      one(w, { ...node, each: undefined, id: `${node.id}_${i}` }, holder, local, inner);
    });
    w.resized();
  });
  life.add(stop);
  life.add(() => inner.end());
}

function one(w: Widget, node: Node, into: HTMLElement, scope: Scope, life: Life) {
  const def = getDef(node.type);
  const el = h(def?.tag ?? "div", `gu-c gu-${node.type}`);
  el.dataset.guId = node.id;
  into.append(el);
  if (!def) {
    el.className = "gu-c gu-unsupported";
    el.textContent = `Unsupported component: ${String(node.props.name ?? node.type).slice(0, 40)}`;
    el.setAttribute("role", "note");
    return;
  }
  let built = false;
  const build = () => {
    if (built) return;
    built = true;
    const mine = life.child();
    try {
      def.render(context(w, node, def, el, scope, mine));
    } catch (e) {
      console.error(`genui: ${node.type} failed`, e);
      mine.end();
      failed(el, def.title, e);
    }
    w.resized();
  };
  if (node.show === undefined) return build();
  const cond = node.show;
  const stop = w.store.effect(() => {
    const on = !!evaluate(cond, scope, (m) => w.note(`${node.path}.show: ${m}`));
    el.hidden = !on;
    if (on) build();
    w.resized();
  });
  life.add(stop);
}

function context(w: Widget, node: Node, def: import("../core/types").ComponentDef, el: HTMLElement, scope: Scope, life: Life): Ctx {
  const host: Host = w.host;
  const bind = typeof node.props.bind === "string" && safeKey(node.props.bind) ? node.props.bind : node.id;
  const note = (m: string) => w.note(`${node.path}: ${m}`);
  const ctx: Ctx = {
    node,
    def,
    el,
    host,
    widget: w,
    scope,
    key: bind,
    p<T>(name: string): T {
      const spec = def.props[name];
      if (!spec) return undefined as T;
      return coerce<T>(spec, evalProp(node.props[name], scope, note));
    },
    raw: (name) => node.props[name],
    text: (raw) => show(evalProp(raw, scope, note)),
    effect(fn) {
      life.add(w.store.effect(fn));
    },
    onCleanup: (fn) => life.add(fn),
    get: (key) => w.store.get(key),
    set: (key, value) => w.store.set(key, value),
    emit(event, extra) {
      const list = node.on[event];
      if (!list?.length) return;
      const layer = extra ?? {};
      const local: Scope = { get: (n) => (n in layer ? layer[n] : scope.get(n)), has: (n) => n in layer || scope.has(n) };
      w.run(list, local, node, extra);
    },
    mount(nodes, into, inner) {
      const child = life.child();
      for (const n of nodes) renderNode(w, n, into, inner ?? scope, child);
    },
    visible: () => w.visible(),
    onVisible(fn) {
      life.add(w.onVisible(fn));
    },
    every(ms, fn) {
      const timer = setInterval(() => {
        if (w.visible()) fn();
      }, Math.max(100, ms));
      life.add(() => clearInterval(timer));
    },
    exporter(fn) {
      life.add(w.addExporter(fn));
    },
    data(source, kind, every, cb) {
      const live = w.prefs().live;
      let handle: Handle | null = null;
      const deliver = (r: DataResult) => {
        cb(r);
        w.resized();
      };
      handle = subscribe(source, host, { kind, every: live ? every : 0, active: () => w.visible(), cb: deliver });
      if (!handle) return;
      const h2 = handle;
      life.add(() => h2.stop());
      life.add(w.onVisible(() => h2.poke()));
      life.add(w.addRefresher(() => h2.refresh()));
    },
  };
  return ctx;
}
