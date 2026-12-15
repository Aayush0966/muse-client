// The shared state of one widget: values, derived values, and effects that
// re-run when what they read changes. Updates are batched: a slider moving
// ten times in a frame runs each dependent effect once.
import { clean, safeKey, SECRET } from "../core/clean";
import { LIMITS, type Scope, type StoreApi } from "../core/types";
import { evaluate } from "../expressions/evaluator";

export interface Effect {
  fn: () => void;
  deps: Set<string>;
  dead: boolean;
}

export class Store implements StoreApi {
  private data: Record<string, unknown> = Object.create(null);
  private initial: Record<string, unknown> = Object.create(null);
  private subs = new Map<string, Set<Effect>>();
  private dirty = new Set<string>();
  private queued = false;
  private current: Effect | null = null;
  private derived: [string, string][] = [];
  /** Keys that are saved. Derived and `$`-keys are not. */
  private saved = new Set<string>();
  private after = new Set<() => void>();
  private ended = false;
  /** Called after each batch with the keys that changed. */
  onChange: ((keys: string[]) => void) | null = null;

  constructor(initial: Record<string, unknown>, derived: [string, string][]) {
    for (const key of Object.keys(initial)) {
      if (!safeKey(key)) continue;
      const value = clean(initial[key]);
      this.data[key] = value;
      this.initial[key] = clean(value);
      if (!SECRET.test(key)) this.saved.add(key);
    }
    this.derived = derived.slice(0, LIMITS.derived);
    this.recompute(new Set());
  }

  get(key: string): unknown {
    this.current?.deps.add(key);
    return this.data[key];
  }

  has(key: string): boolean {
    this.current?.deps.add(key);
    return key in this.data;
  }

  /** A scope over this store, with `each` variables laid over it. */
  scope(layer?: Record<string, unknown>): Scope {
    return {
      get: (name) => (layer && name in layer ? layer[name] : this.get(name)),
      has: (name) => (layer ? name in layer : false) || this.has(name),
    };
  }

  set(key: string, value: unknown) {
    const [head, ...rest] = key.split(".");
    if (!safeKey(head) || rest.some((r) => !safeKey(r)) || this.ended) return;
    let next = clean(value);
    if (rest.length) {
      const base = (this.data[head] && typeof this.data[head] === "object" ? (clean(this.data[head]) as Record<string, unknown>) : Object.create(null)) as Record<string, unknown>;
      let at: Record<string, unknown> = base;
      for (const part of rest.slice(0, -1)) {
        const child = at[part];
        at = at[part] = (child && typeof child === "object" && !Array.isArray(child) ? child : Object.create(null)) as Record<string, unknown>;
      }
      at[rest[rest.length - 1]] = next;
      next = base;
    }
    if (Object.is(this.data[head], next) || JSON.stringify(this.data[head]) === JSON.stringify(next)) return;
    this.data[head] = next;
    if (!head.startsWith("$") && !SECRET.test(head) && !this.derived.some(([d]) => d === head)) this.saved.add(head);
    this.dirty.add(head);
    this.schedule();
  }

  /** A value that is not saved: action progress, hover state and the like. */
  setEphemeral(key: string, value: unknown) {
    this.set(key, value);
    this.saved.delete(key.split(".")[0]);
  }

  /** Put every saved key back to how the block began. */
  reset(key?: string) {
    const keys = key ? [key] : [...new Set([...Object.keys(this.initial), ...this.saved])];
    for (const k of keys) {
      if (k in this.initial) this.set(k, this.initial[k]);
      else if (k in this.data) {
        delete this.data[k];
        this.dirty.add(k);
      }
    }
    this.schedule();
  }

  /** Values a control starts with when the block did not give any. */
  seed(key: string, value: unknown) {
    if (!safeKey(key) || key in this.data) return;
    const v = clean(value);
    this.data[key] = v;
    this.initial[key] = clean(v);
    if (!SECRET.test(key)) this.saved.add(key);
  }

  /** Overlay saved values over the initial ones. Unknown or secret keys are dropped. */
  restore(saved: Record<string, unknown>) {
    for (const key of Object.keys(saved)) {
      if (!safeKey(key) || SECRET.test(key) || this.derived.some(([d]) => d === key)) continue;
      this.data[key] = clean(saved[key]);
      this.saved.add(key);
    }
    this.recompute(new Set());
  }

  snapshot(): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const key of this.saved) if (key in this.data) out[key] = this.data[key];
    return out;
  }

  /** Everything, for "Inspect". Secrets are left out. */
  inspect(): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(this.data)) if (!SECRET.test(key)) out[key] = this.data[key];
    return out;
  }

  effect(fn: () => void): () => void {
    const effect: Effect = { fn, deps: new Set(), dead: false };
    this.run(effect);
    return () => {
      effect.dead = true;
      for (const key of effect.deps) this.subs.get(key)?.delete(effect);
      effect.deps.clear();
    };
  }

  /** Run `fn` after the next batch settles. */
  later(fn: () => void) {
    this.after.add(fn);
    this.schedule();
  }

  end() {
    this.ended = true;
    this.subs.clear();
    this.after.clear();
    this.onChange = null;
  }

  private run(effect: Effect) {
    if (effect.dead) return;
    for (const key of effect.deps) this.subs.get(key)?.delete(effect);
    effect.deps.clear();
    const outer = this.current;
    this.current = effect;
    try {
      effect.fn();
    } catch (e) {
      console.error("genui effect failed", e);
    } finally {
      this.current = outer;
    }
    for (const key of effect.deps) {
      let set = this.subs.get(key);
      if (!set) this.subs.set(key, (set = new Set()));
      set.add(effect);
    }
  }

  private schedule() {
    if (this.queued || this.ended) return;
    this.queued = true;
    queueMicrotask(() => this.flush());
  }

  private flush() {
    this.queued = false;
    if (this.ended) return;
    // Derived values first, so effects see them settled. Two rounds let a
    // value depend on one declared after it.
    const changed = new Set(this.dirty);
    this.dirty.clear();
    if (changed.size) this.recompute(changed);
    const run = new Set<Effect>();
    for (const key of changed) for (const effect of this.subs.get(key) ?? []) run.add(effect);
    for (const effect of run) this.run(effect);
    this.onChange?.([...changed]);
    const later = [...this.after];
    this.after.clear();
    for (const fn of later) fn();
    if (this.dirty.size) this.schedule();
  }

  private recompute(changed: Set<string>) {
    if (!this.derived.length) return;
    const scope: Scope = { get: (n) => this.data[n], has: (n) => n in this.data };
    for (let round = 0; round < 2; round++) {
      for (const [name, source] of this.derived) {
        const value = clean(evaluate(source, scope));
        if (value === undefined) {
          if (name in this.data) {
            delete this.data[name];
            changed.add(name);
          }
        } else if (JSON.stringify(this.data[name]) !== JSON.stringify(value) || !(name in this.data)) {
          this.data[name] = value;
          changed.add(name);
        }
      }
    }
    // Derived values never persist.
    for (const [name] of this.derived) this.saved.delete(name);
    for (const key of changed) this.dirty.delete(key);
  }
}
