// Muse's HTML widgets, and code the user runs. A widget runs in an iframe with
// scripts only: no same-origin access (so no reach into the chat, the app's
// commands, storage or cookies), no forms, popups, downloads or navigation of
// the page. A content policy inside the document blocks all network access
// and everything but inline script and style. The page listens to three
// messages from a frame: that it loaded, its height, and the state it asks to
// keep (window.hatchWidget.setState), which the chat saves on this computer
// and gives back the next time the widget is drawn. A frame can be closed,
// and it is unloaded when it has been off screen for a while.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text?: string, attrs?: Record<string, string>): HTMLElementTagNameMap[K] {
  const node = el(tag, cls, text);
  for (const [k, v] of Object.entries(attrs ?? {})) node.setAttribute(k, v);
  return node;
}
function button(label: string, cls: string, onClick: (event: MouseEvent) => void): HTMLButtonElement {
  const b = h("button", cls, label);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

/** Where a widget's state is kept. */
export type Keep = { load: () => Promise<unknown>; save: (state: unknown, submit?: boolean) => void };

/** A state that means "the user submitted this": explicit submit(), or
    sent/submitted flagged true. Plain setState (ticks, sliders) is not. */
export function isSubmit(state: unknown, flagged = false): boolean {
  if (flagged) return true;
  if (!state || typeof state !== "object") return false;
  const s = state as Record<string, unknown>;
  return s.sent === true || s.submitted === true || s.submit === true;
}

const POLICY = [
  "default-src 'none'",
  "script-src 'unsafe-inline'",
  "style-src 'unsafe-inline'",
  "img-src data: blob:",
  "font-src data:",
  "media-src data: blob:",
  "connect-src 'none'",
  "frame-src 'none'",
  "form-action 'none'",
  "base-uri 'none'",
  "object-src 'none'",
].join("; ");

/** Larger than this is not run: it is text to read, not a widget. */
export const MOST_HTML = 400_000;
/** Seconds off screen before the frame is unloaded. */
const IDLE_MS = 45_000;

/** Runs inside the frame: proves it loaded and reports its height. The parent
    listens for both; a frame that never reports never loaded. */
const REPORTER = `<script>(function(){function report(){try{var h=document.documentElement?document.documentElement.scrollHeight:0;if(h>0)parent.postMessage({height:h},"*")}catch(e){}}function ready(){try{parent.postMessage({ready:true},"*")}catch(e){}}ready();window.addEventListener("load",function(){ready();report()});if(typeof ResizeObserver!=="undefined"&&document.documentElement){try{new ResizeObserver(report).observe(document.documentElement)}catch(e){}}})();</script>`;

/** Most bytes of state one widget keeps. */
const MOST_STATE = 48_000;

/** Runs inside the frame before any widget script: the state bridge standard
    Muse widgets expect. Without it, a widget calling
    window.hatchWidget.getState() throws and its JS-rendered body never
    appears — static header, blank frame. `saved` is what the widget kept last
    time; setState sends the new state up to the chat, which keeps it. */
function bridge(saved: unknown): string {
  const json = JSON.stringify(saved ?? null).replace(/</g, "\\u003c");
  return `<script>(function(){if(window.hatchWidget)return;var state=${json};var seeded=state!==null;function copy(v){try{return JSON.parse(JSON.stringify(v))}catch(e){return v}}window.hatchWidget={getState:function(defaults){if(!seeded){state=copy(defaults===undefined?{}:defaults);seeded=true}return state},setState:function(next){state=copy(next);seeded=true;try{parent.postMessage({widgetState:state},"*")}catch(e){}try{window.dispatchEvent(new CustomEvent("hatch-widget-state",{detail:{state:state}}))}catch(e){}},submit:function(next){if(next!==undefined){state=copy(next);seeded=true}try{parent.postMessage({widgetState:state,widgetSubmit:true},"*")}catch(e){}try{window.dispatchEvent(new CustomEvent("hatch-widget-state",{detail:{state:state}}))}catch(e){}}}})();</script>`;
}

/** The document with its policy first, so no script of Muse's can run before it.
    A base style follows: no body margin and a transparent background, so the
    widget fills its frame edge to edge and the theme-matched frame colour
    shows through wherever the widget paints nothing — never a light halo
    around a dark card. The widget's own styles still win where it sets them.
    Standard widgets also read --hatch-widget-* variables and
    html[data-theme]; both are mapped from the active app theme so themed
    widgets follow it instead of falling back to light defaults. */
export function guarded(html: string, saved: unknown = null): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${POLICY}">`;
  const theme = document.documentElement.dataset.theme;
  const light = theme === "paper" || theme === "ivory";
  const cs = getComputedStyle(document.documentElement);
  const token = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  const vars = [
    `--hatch-widget-bg:${token("--canvas", light ? "#f6f6f4" : "#0e0f14")}`,
    `--hatch-widget-surface:${token("--raised", light ? "#efefec" : "#1c1e27")}`,
    `--hatch-widget-surface-muted:${token("--panel", light ? "#ffffff" : "#14151c")}`,
    `--hatch-widget-text:${token("--text", light ? "#1a1a18" : "#eeedf3")}`,
    `--hatch-widget-muted:${token("--soft", light ? "#4c4c48" : "#b7b7c8")}`,
    `--hatch-widget-border:${token("--edge", light ? "rgba(20,20,20,0.20)" : "rgba(255,255,255,0.14)")}`,
    `--hatch-widget-accent:${token("--focus", light ? "#14532d" : "#c3ceff")}`,
    `--hatch-widget-on-accent:${token("--ink-on-hue", light ? "#ffffff" : "#111218")}`,
    `--hatch-widget-focus:${token("--focus", light ? "#14532d" : "#c3ceff")}`,
    `--hatch-widget-shadow:${token("--lift", "0 18px 48px -12px rgba(0,0,0,0.65)")}`,
  ].join(";");
  const base = `<style>:root{${vars}}html,body{margin:0;padding:0;background:transparent;color-scheme:${light ? "light" : "dark"}}</style><script>document.documentElement.setAttribute("data-theme","${light ? "light" : "dark"}")</script>`;
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html.slice(0, 200));
  return doctype
    ? `${doctype[0]}${meta}${base}${bridge(saved)}${REPORTER}${html.slice(doctype[0].length)}`
    : `<!doctype html>${meta}${base}${bridge(saved)}${REPORTER}${html}`;
}

/** Policy for an HTML *file* Muse sent (a page, not a widget): its scripts
    run and it may load https assets, but it stays in an opaque sandbox with
    no reach into the app. Served from widget:// like widgets — a srcdoc
    document inherits the window CSP (script-src 'self'), so its inline
    scripts never ran and the page sat blank white. */
const PAGE_POLICY = [
  "default-src 'none'",
  "script-src 'unsafe-inline' https:",
  "style-src 'unsafe-inline' https:",
  "img-src data: blob: https:",
  "font-src data: https:",
  "media-src data: blob: https:",
  "connect-src https:",
  "frame-src 'none'",
  "form-action 'none'",
  "base-uri 'none'",
  "object-src 'none'",
].join("; ");

/** An HTML file as a runnable document: page policy first, the widget state
    bridge (pages may use it), and a theme-matched base so a page that paints
    no background shows the app canvas, never a white sheet. The page's own
    styles still win. */
export function pageDocument(html: string, preview = false): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${PAGE_POLICY}">`;
  const theme = document.documentElement.dataset.theme;
  const light = theme === "paper" || theme === "ivory";
  const cs = getComputedStyle(document.documentElement);
  const canvas = cs.getPropertyValue("--canvas").trim() || (light ? "#f6f6f4" : "#0e0f14");
  const base = `<style>html{background:${canvas};color-scheme:${light ? "light" : "dark"}}${preview ? "html,body{overflow:hidden!important;scrollbar-width:none}::-webkit-scrollbar{display:none}" : ""}</style>`;
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html.slice(0, 200));
  return doctype
    ? `${doctype[0]}${meta}${base}${bridge(null)}${html.slice(doctype[0].length)}`
    : `<!doctype html>${meta}${base}${bridge(null)}${html}`;
}

/** Load an HTML file into a sandboxed frame via the widget:// scheme. */
export async function pageFrame(html: string, label: string, preview = false): Promise<HTMLIFrameElement> {
  const frame = h("iframe", "", undefined, {
    sandbox: "allow-scripts",
    title: label,
    referrerpolicy: "no-referrer",
    allow: "",
  });
  frame.src = (await invoke("widget_put", { html: pageDocument(html, preview), page: true })) as string;
  return frame;
}

const frames = new Map<Window, HTMLIFrameElement>();
/** Where each frame's state goes. */
const keepers = new WeakMap<HTMLIFrameElement, Keep>();
let listening = false;

/** Frames that reported back. A frame that never reports never loaded. */
const readyFrames = new Set<Window>();

/** One listener for every frame: a height, or a ready signal, nothing else. */
function listen() {
  if (listening) return;
  listening = true;
  window.addEventListener("message", (event) => {
    const source = event.source as Window | null;
    if (!source) return;
    const data = (event.data ?? null) as { height?: unknown; ready?: unknown; widgetState?: unknown; widgetSubmit?: unknown } | null;
    if (data?.ready === true) {
      readyFrames.add(source);
      return;
    }
    const frame = frames.get(source);
    if (!frame) return;
    if (data && "widgetState" in data) {
      const text = JSON.stringify(data.widgetState ?? null);
      if (text.length <= MOST_STATE) keepers.get(frame)?.save(JSON.parse(text), data.widgetSubmit === true);
      return;
    }
    const height = data?.height;
    if (typeof height !== "number" || !Number.isFinite(height)) return;
    frame.style.height = `${Math.min(900, Math.max(120, Math.round(height)))}px`;
    frame.dispatchEvent(new Event("gu-size"));
  });
}

export function htmlFrame(html: string, opts: { resized?: () => void; keep?: Keep; label?: string }): HTMLElement {
  const wrap = h("div", "widget");
  listen();
  const note = (text: string, again?: [string, () => void]) => {
    const box = h("div", "widget-note");
    box.append(h("span", "", text));
    if (again) box.append(button(again[0], "widget-link", (event) => event.isTrusted && again[1]()));
    wrap.replaceChildren(box);
  };
  let frame: HTMLIFrameElement | null = null;
  let observer: IntersectionObserver | undefined;
  let idle: ReturnType<typeof setTimeout> | undefined;
  let watchTimer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

  const stop = () => {
    clearTimeout(idle);
    clearTimeout(watchTimer);
    observer?.disconnect();
    if (frame?.contentWindow) {
      frames.delete(frame.contentWindow);
      readyFrames.delete(frame.contentWindow);
    }
    frame = null;
  };

  const start = () => {
    if (closed) return;
    wrap.replaceChildren();
    const f = h("iframe", "", undefined, { sandbox: "allow-scripts", title: opts.label ?? "Interactive reply from Muse", referrerpolicy: "no-referrer", allow: "" });
    if (opts.keep) keepers.set(f, opts.keep);
    f.addEventListener("load", () => {
      if (f.contentWindow) frames.set(f.contentWindow, f);
    });
    f.addEventListener("gu-size", () => opts.resized?.());
    const bar = h("div", "widget-bar");
    bar.append(
      h("span", "", opts.label ?? "Interactive · runs in isolation"),
      button("Close", "", (event) => {
        if (!event.isTrusted) return;
        closed = true;
        stop();
        note("Widget closed.", ["Open again", () => ((closed = false), start())]);
      }),
    );
    wrap.append(bar, f);
    frame = f;
    // The document comes from the app's widget:// scheme, which carries its
    // own content policy. No srcdoc fallback: it would inherit the window's
    // policy, run no scripts and sit there as a blank white box.
    const loadDoc = () => {
      void (opts.keep ? opts.keep.load().catch(() => null) : Promise.resolve(null))
        .then((saved) => invoke("widget_put", { html: guarded(html, saved) }))
        .then((url) => {
          if (!closed && frame === f) f.src = url as string;
        })
        .catch((error) => {
          if (closed || frame !== f) return;
          stop();
          note(`Widget couldn't load: ${error}`, ["Try again", start]);
        });
    };
    loadDoc();
    let tries = 0;
    const watch = () => {
      if (closed || frame !== f) return;
      // The frame is alive when its reporter answered or it reported a
      // height: its scripts ran.
      if (f.contentWindow && readyFrames.has(f.contentWindow)) return;
      if (f.style.height !== "") return;
      if (tries === 0) {
        tries = 1;
        loadDoc();
        watchTimer = setTimeout(watch, 2500);
      } else {
        stop();
        note("Widget didn't start — its scripts didn't run.", ["Try again", start]);
      }
    };
    watchTimer = setTimeout(watch, 2500);
    if (typeof IntersectionObserver !== "undefined") {
      observer = new IntersectionObserver((entries) => {
        const on = entries.some((e) => e.isIntersecting);
        clearTimeout(idle);
        if (on || closed) return;
        idle = setTimeout(() => {
          stop();
          note("Paused while off screen.", ["Resume", start]);
        }, IDLE_MS);
      });
      observer.observe(wrap);
    }
  };

  if (html.length > MOST_HTML) note("This widget is too large to run here.");
  else if (!html.trim()) note("This widget arrived empty.");
  else start();
  return wrap;
}
