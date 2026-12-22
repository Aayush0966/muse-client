// Live frames: Muse's HTML, and code the user runs, drawn right in the chat.
// Each runs in an iframe with scripts only: no same-origin access (so no
// reach into the chat, the app's commands, storage or cookies), no forms,
// popups, downloads or navigation. A content policy blocks the network for
// widgets, and allows only https for pages.
//
// The frame loads a small loader from the app's widget:// scheme, and the
// document is then fed to it in pieces (Feed), so it draws from the top while
// the rest arrives: from a file of any size, or from a reply Muse is still
// writing. The size of a piece follows how long the last one took, so a big
// page never holds up the chat.
//
// A frame may tell the chat: that it is ready for a piece, its height, and the
// state it asks to keep (window.hatchWidget.setState), which is saved on this
// computer and given back the next time it is drawn.
import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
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

/** Frames running at once. Past this, the ones longest off screen stop, and
    start again as they come near. */
const MOST_LIVE = 10;
/** The tallest an inline frame grows; past it the frame scrolls. */
const TALLEST = 900;

/** Runs inside the frame: reports the height its content needs. The root is
    always at least as tall as the frame, so a page that fits is measured by
    its body, which is what lets a frame shrink again. Measuring lays out the
    whole page, so one already past the tallest frame is left alone until it
    has loaded. */
const REPORTER = `<script>(function(){var last=0,due=false;function measure(){due=false;try{var r=document.documentElement,b=document.body;if(!r)return;var h=r.scrollHeight;if(h<=innerHeight+1&&b){var c=getComputedStyle(b);h=Math.ceil(b.getBoundingClientRect().bottom+scrollY+(parseFloat(c.marginBottom)||0));if(b.scrollHeight>b.clientHeight+1)h=Math.max(h,b.scrollHeight)}if(h>0&&Math.abs(h-last)>1){last=h;parent.postMessage({height:h},"*")}}catch(e){}}function soon(){if(!due&&!(last>=${TALLEST}&&document.readyState==="loading")){due=true;requestAnimationFrame(measure)}}addEventListener("load",soon);addEventListener("resize",soon);var watched=null;function watch(){if(document.body&&watched!==document.body&&typeof ResizeObserver!=="undefined"){watched=document.body;new ResizeObserver(soon).observe(watched);seen.disconnect()}soon()}var seen=new MutationObserver(watch);seen.observe(document,{childList:true,subtree:true})})();</script>`;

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

/** What goes in before the document: its policy first, so no script of Muse's
    can run ahead of it, then the state bridge and a base style. The style
    removes the body margin of a widget and leaves the background clear, so it
    fills its frame with no light halo; it also maps the app's theme to the
    --hatch-widget-* variables and html[data-theme]. The document's own styles
    still win. */
function head(page: boolean, saved: unknown, doctype: string): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${page ? PAGE_POLICY : POLICY}">`;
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
  const base = `<style>:root{${vars}}${page ? `html{background:${token("--canvas", "#0e0f14")}` : `html,body{margin:0;padding:0;background:transparent`};color-scheme:${light ? "light" : "dark"}}</style><script>document.documentElement.setAttribute("data-theme","${light ? "light" : "dark"}")</script>`;
  return `${doctype || "<!doctype html>"}${meta}${base}${bridge(saved)}${REPORTER}`;
}

/** Hands a document over in pieces. Called again each time the frame starts
    over, so it must be able to begin from the top; returns how to stop. */
export type Sink = { write: (text: string) => void; end: () => void; restart: () => void; fail: (why: unknown) => void };
export type Feed = (to: Sink) => () => void;

/** A document held as text, which may still be growing. */
export class LiveText {
  private sink: Sink | null = null;
  private sent = "";
  constructor(
    public text: string,
    public done = true,
  ) {}

  /** While it is being written the last line stays back: it may turn out to
      be the end of the block and not part of the document. */
  private ready = () => (this.done ? this.text : this.text.slice(0, this.text.lastIndexOf("\n") + 1));

  feed: Feed = (to) => {
    this.sink = to;
    this.sent = "";
    this.push();
    return () => {
      if (this.sink === to) this.sink = null;
    };
  };

  private push() {
    if (!this.sink) return;
    const text = this.ready();
    if (!text.startsWith(this.sent)) return this.sink.restart();
    if (text.length > this.sent.length) this.sink.write(text.slice(this.sent.length));
    this.sent = text;
    if (this.done) this.sink.end();
  }

  update(text: string, done: boolean) {
    if (text === this.text && done === this.done) return;
    // What was finished stays finished: only a changed text starts over.
    const over = this.done;
    this.text = text;
    this.done = done;
    if (over) this.sink?.restart();
    else this.push();
  }
}

/** A file on Muse's computer, drawn as it downloads. */
export const fileFeed =
  (path: string): Feed =>
  (to) => {
    let stopped = false;
    let got = 0;
    let total: number | null = null;
    const decoder = new TextDecoder();
    const finish = () => {
      if (stopped || got !== total) return;
      to.write(decoder.decode());
      to.end();
    };
    const pieces = new Channel<ArrayBuffer>();
    pieces.onmessage = (bytes) => {
      got++;
      if (stopped) return;
      to.write(decoder.decode(bytes, { stream: true }));
      finish();
    };
    invoke<number>("chat_file_stream", { path, onPiece: pieces }).then(
      (count) => {
        total = count;
        finish();
      },
      (why) => !stopped && to.fail(why),
    );
    return () => (stopped = true);
  };

export type FrameOptions = {
  feed: Feed;
  /** A page may load https assets; a widget has no network. */
  page?: boolean;
  /** Fill the box it is in, instead of growing with its content. */
  fill?: boolean;
  /** Names the frame, and remembers its height for the next time. */
  id?: string;
  label: string;
  keep?: Keep;
  /** Buttons for the bar above it: [label, action]. */
  tools?: [string, () => void][];
  /** The frame grew or shrank by this much. */
  resized?: (by: number, frame: HTMLElement) => void;
};

type Live = { frame: HTMLIFrameElement; heard: (data: Heard) => void; stop: () => void; park: () => void; wrap: HTMLElement; near: boolean; left: number };
type Heard = { loader?: unknown; fed?: unknown; height?: unknown; widgetState?: unknown; widgetSubmit?: unknown };

const live = new Set<Live>();
const heights = new Map<string, number>();
let root: Element | null = null;
/** The scrolling element frames are in, so they start before they show. */
export function framesIn(scroller: Element) {
  root = scroller;
}

window.addEventListener("message", (event) => {
  if (!event.data || typeof event.data !== "object") return;
  for (const one of live) if (one.frame.contentWindow === event.source) return one.heard(event.data as Heard);
});

/** Make room: stop what is gone, then what has been off screen longest. */
function tidy() {
  for (const one of live) if (!one.wrap.isConnected) one.stop();
  const away = [...live].filter((one) => !one.near).sort((a, b) => a.left - b.left);
  while (live.size > MOST_LIVE && away.length) away.shift()!.park();
}

/** Draws `opts.feed` in a sandboxed frame. The box keeps its height whatever
    happens inside, so nothing around it jumps. */
export function liveFrame(opts: FrameOptions): HTMLElement {
  const wrap = h("div", `widget${opts.page ? " is-page" : ""}${opts.fill ? " fill" : ""}`);
  const box = h("div", "widget-view");
  let height = (opts.id && heights.get(opts.id)) || 0;
  if (!opts.fill) box.style.height = `${height || 160}px`;
  if (opts.tools?.length) {
    const bar = h("div", "widget-bar");
    bar.append(h("span", "", opts.label), ...opts.tools.map(([label, act]) => button(label, "", (e) => e.isTrusted && act())));
    wrap.append(bar);
  }
  wrap.append(box);

  let one: Live | null = null;
  const note = (text: string) => {
    one?.stop();
    const line = h("div", "widget-note");
    line.append(h("span", "", text), button("Try again", "widget-link", (e) => e.isTrusted && start()));
    box.replaceChildren(line);
  };

  const start = () => {
    one?.stop();
    const frame = h("iframe", "", undefined, { sandbox: "allow-scripts", title: opts.label, referrerpolicy: "no-referrer", allow: "" });
    let queue: string[] = [];
    let ended = false;
    let closed = false;
    let busy = false;
    let piece = 32_768;
    let fed = 0;
    let held = 0;
    let tries = 0;
    let quit = () => {};
    let run = 0;
    let pushes: number[] = [];
    let frozen = false;

    /** Hand over the next piece, at most one a frame. */
    const pump = () => {
      if (busy || closed || !(queue.length || ended)) return;
      // Each piece makes the frame lay out all it has so far. The first
      // screens go in at once; after that, wait until there is as much again.
      if (!ended && fed > 500_000 && held < fed) return;
      busy = true;
      const now = run;
      const go = () => {
        if (now !== run || one !== me) return;
        let text = "";
        while (queue.length && text.length < piece) {
          const next = queue.shift()!;
          let cut = Math.min(next.length, piece - text.length);
          // Never in the middle of a character.
          const code = next.charCodeAt(cut - 1);
          if (cut < next.length && code >= 0xd800 && code < 0xdc00) cut = cut > 1 ? cut - 1 : cut + 1;
          text += next.slice(0, cut);
          if (cut < next.length) queue.unshift(next.slice(cut));
        }
        closed = ended && !queue.length;
        fed += text.length;
        held -= text.length;
        frame.contentWindow?.postMessage({ feed: text, end: closed }, "*");
      };
      if (document.hidden) setTimeout(go, 16);
      else requestAnimationFrame(go);
    };

    /** The loader is there: begin from the top. Also after the frame was moved
        in the page, which reloads it. */
    const begin = () => {
      clearTimeout(watch);
      quit();
      const now = ++run;
      queue = [];
      ended = closed = busy = false;
      fed = held = 0;
      let opened = false;
      let start = "";
      void (opts.keep ? opts.keep.load().catch(() => null) : Promise.resolve(null)).then((saved) => {
        if (now !== run || one !== me) return;
        const mine = (act: () => void) => () => now === run && one === me && act();
        const open = () => {
          if (opened) return;
          opened = true;
          const doctype = /^\s*<!doctype[^>]*>/i.exec(start)?.[0] ?? "";
          queue.push(head(!!opts.page, saved, doctype), start.slice(doctype.length));
        };
        quit = opts.feed({
          write: (text) =>
            mine(() => {
              held += text.length;
              if (opened) queue.push(text);
              else if ((start += text).length > 200) open();
              if (opened) pump();
            })(),
          end: mine(() => {
            open();
            ended = true;
            wrap.classList.add("done");
            pump();
          }),
          restart: mine(start_over),
          fail: (why) => mine(() => note(`Could not load this: ${why}`))(),
        });
      });
    };
    const start_over = () => {
      wrap.classList.remove("done");
      frame.src = frame.src;
    };

    const resize = (to: number) => {
      const next = Math.min(TALLEST, Math.max(40, Math.round(to)));
      const by = next - (height || box.offsetHeight);
      if (opts.fill || frozen || Math.abs(by) < 2) return;
      // Still arriving: only ever grow, so half a page does not bounce.
      if (by < 0 && !closed && height) return;
      // A page sized to its own frame grows each time the frame does. Stop
      // it where it is after a few equal steps in a row.
      pushes = by > 0 ? [...pushes.slice(-3), by] : [];
      if (closed && pushes.length === 4 && pushes.every((p) => p === pushes[0])) frozen = true;
      height = next;
      if (opts.id) heights.set(opts.id, next);
      box.style.height = `${next}px`;
      wrap.classList.add("drawn");
      opts.resized?.(by, wrap);
    };

    const heard = (data: Heard) => {
      if (data.loader === true) return begin();
      if (typeof data.fed === "number") {
        busy = false;
        if (data.fed < 6) piece = Math.min(piece * 2, 1_048_576);
        else if (data.fed > 24) piece = Math.max(piece / 2, 8_192);
        piece = Math.min(Math.max(piece, fed), 16_777_216);
        return pump();
      }
      if ("widgetState" in data) {
        const text = JSON.stringify(data.widgetState ?? null);
        if (text.length <= MOST_STATE) opts.keep?.save(JSON.parse(text), data.widgetSubmit === true);
        return;
      }
      if (typeof data.height === "number" && Number.isFinite(data.height)) resize(data.height);
    };

    const stop = () => {
      clearTimeout(watch);
      quit();
      run++;
      live.delete(me);
      if (one === me) one = null;
      frame.remove();
    };
    const me: Live = { frame, heard, stop, park: stop, wrap, near: true, left: 0 };
    // A loader that never answers did not load: once more, then say so.
    const silent = () => {
      if (tries++) return note("This did not start.");
      frame.src = frame.src;
      watch = setTimeout(silent, 5000);
    };
    let watch = setTimeout(silent, 5000);
    one = me;
    live.add(me);
    wrap.classList.remove("done");
    box.replaceChildren(frame);
    frame.src = convertFileSrc(opts.page ? "page" : "widget", "widget");
    tidy();
  };

  // Started a little before it comes into view, so it is there by then.
  const watcher = new IntersectionObserver(
    (entries) => {
      const near = entries[entries.length - 1].isIntersecting;
      if (one) {
        one.near = near;
        one.left = near ? 0 : Date.now();
      } else if (near && !box.querySelector(".widget-note")) start();
    },
    { root: opts.fill ? null : root, rootMargin: "900px 0px" },
  );
  watcher.observe(wrap);
  return wrap;
}

/** Does this HTML need the network? Then it runs as a page, not a widget. */
export const usesNetwork = (html: string) => /(?:src|href|action)\s*=\s*["']?https:\/\/|url\(\s*["']?https:\/\/|(?:from|import|fetch|import\()\s*\(?\s*["'`]https:\/\//i.test(html);
