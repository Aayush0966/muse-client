// One interactive block in a message (or the workspace, or the playground):
// its state, its element, and everything it started. Widgets are created once
// per block and kept while the message is on screen, so redrawing a message
// while Muse is still typing never resets a slider.
import { clean } from "../core/clean";
import type { Doc, Host, Node, WidgetApi } from "../core/types";
import * as persistence from "../state/persistence";
import { Store } from "../state/store";
import { prefsFor, type Prefs } from "../preferences/prefs";
import { run as dispatch } from "../actions/dispatcher";
import { bar } from "./chrome";
import { h } from "./dom";
import { Life, renderNode } from "./renderer";

export class Widget implements WidgetApi {
  readonly store: Store;
  readonly root = h("section", "gu");
  readonly body = h("div", "gu-body");
  readonly ids: Set<string>;
  private readonly note_ = new Set<string>();
  private life = new Life();
  private shown = true;
  private onScreen = true;
  private listeners = new Set<() => void>();
  private exporters = new Set<() => unknown>();
  private refreshers = new Set<() => void>();
  private observer?: IntersectionObserver;
  private panelEl = h("div", "gu-panel");
  private dead = false;
  private saveTimer?: ReturnType<typeof setTimeout>;
  private unsub?: () => void;
  /** Called after the first build and whenever the content changes size. */
  onSize?: () => void;

  constructor(
    readonly doc: Doc,
    readonly host: Host,
    readonly meta: { source: string; index: number; key: string },
  ) {
    this.store = new Store(doc.state, doc.derive);
    this.ids = new Set();
    this.root.dataset.guKey = meta.key;
    this.panelEl.hidden = true;
    this.panelEl.setAttribute("role", "region");
    this.panelEl.setAttribute("aria-label", "Widget action");
    this.root.append(bar(this), this.body, this.panelEl);
    this.applyPrefs();
  }

  get state() {
    return this.store;
  }

  prefs = (): Prefs => prefsFor(this.host.account, this.host.session);

  applyPrefs() {
    const p = this.prefs();
    this.root.dataset.motion = p.animation;
    this.root.dataset.density = p.density;
  }

  /** Read saved values, then draw. */
  async start() {
    const p = this.prefs();
    const saves = p.persist && this.doc.persist && this.host.mode !== "playground";
    this.root.classList.add("gu-loading");
    if (saves) {
      const saved = await persistence.read(this.host, this.meta.key);
      if (this.dead) return;
      if (saved) this.store.restore(saved);
      else if (this.host.seed) this.store.restore(this.host.seed);
    } else if (this.host.seed) this.store.restore(this.host.seed);
    this.root.classList.remove("gu-loading");
    if (saves) {
      this.store.onChange = (keys) => {
        if (keys.every((k) => k.startsWith("$"))) return;
        clearTimeout(this.saveTimer);
        this.saveTimer = setTimeout(() => {
          if (!this.dead) persistence.write(this.host, this.meta.key, this.store.snapshot());
        }, 300);
      };
    }
    const collapsed = this.store.get("gu_collapsed") === true;
    this.body.hidden = collapsed;
    this.root.classList.toggle("gu-collapsed", collapsed);
    renderNode(this, this.doc.root, this.body, this.store.scope(), this.life);
    this.watchScreen();
    this.resized();
  }

  private watchScreen() {
    if (typeof IntersectionObserver === "undefined") return;
    this.observer = new IntersectionObserver(
      (entries) => {
        const on = entries.some((e) => e.isIntersecting);
        if (on === this.onScreen) return;
        this.onScreen = on;
        this.root.classList.toggle("gu-offscreen", !on);
        // Told on every change, so a video can pause as well as a timer resume.
        for (const fn of this.listeners) fn();
      },
      { rootMargin: "120px" },
    );
    this.observer.observe(this.root);
    const page = () => {
      for (const fn of this.listeners) fn();
    };
    document.addEventListener("visibilitychange", page);
    this.life.add(() => document.removeEventListener("visibilitychange", page));
  }

  /** On screen, expanded, in a page that is showing. */
  visible(): boolean {
    return !this.dead && this.shown && this.onScreen && !document.hidden;
  }

  /** The body is folded or open. */
  setShown(open: boolean) {
    this.shown = open;
    this.body.hidden = !open;
    this.root.classList.toggle("gu-collapsed", !open);
    this.store.setEphemeral("$open", open);
    for (const fn of this.listeners) fn();
    this.resized();
  }

  onVisible(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }
  addExporter(fn: () => unknown): () => void {
    this.exporters.add(fn);
    return () => this.exporters.delete(fn);
  }
  addRefresher(fn: () => void): () => void {
    this.refreshers.add(fn);
    return () => this.refreshers.delete(fn);
  }

  hasExport = () => this.exporters.size > 0;
  hasRefresh = () => this.refreshers.size > 0;
  /** What "Copy data" gives: each component's rows or series. */
  exported(): unknown[] {
    return [...this.exporters].map((fn) => {
      try {
        return clean(fn());
      } catch {
        return null;
      }
    });
  }

  refresh() {
    for (const fn of this.refreshers) fn();
  }

  /** Put every saved value back to how the block began, and forget the saved copy. */
  reset() {
    this.store.reset();
    this.store.set("gu_collapsed", false);
    persistence.remove(this.host, this.meta.key);
  }

  run(actions: Parameters<typeof dispatch>[1], scope: Parameters<typeof dispatch>[2], from: Node, extra?: Record<string, unknown>) {
    dispatch(this, actions, scope, from, extra);
  }

  note(message: string) {
    if (this.note_.size < 30) this.note_.add(message.slice(0, 200));
  }
  /** Problems found while reading and running this block. */
  problems = (): string[] => [...this.doc.issues, ...this.note_];

  resized = () => {
    this.onSize?.();
    this.host.resized?.();
  };

  panel = () => this.panelEl;
  openPanel() {
    this.panelEl.hidden = false;
    this.resized();
  }
  closePanel() {
    this.panelEl.hidden = true;
    this.panelEl.replaceChildren();
    this.resized();
  }

  dispose() {
    if (this.dead) return;
    this.dead = true;
    clearTimeout(this.saveTimer);
    this.unsub?.();
    this.observer?.disconnect();
    this.life.end();
    this.store.end();
    this.listeners.clear();
    this.exporters.clear();
    this.refreshers.clear();
    this.root.remove();
  }
}
