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

/** Interactive actions an artifact or widget can ask the chat to perform on a
    real user gesture (never on load). */
export type FrameActions = {
  prompt?: (text: string) => void;
  copy?: (text: string) => void;
  download?: (filename: string, content: string) => void;
  toast?: (text: string) => void;
};

/** A live frame wrapper with a clean manual reload hook for Reset buttons. */
export type LiveFrameEl = HTMLElement & { reload?: () => void };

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
    start again as they come near. Kept bounded so WebKit iframe memory stays low. */
const MOST_LIVE = 3;
/** The tallest an inline frame grows by default; `.expanded` lifts the cap. */
const TALLEST = 900;
const TALLEST_EXPANDED = 1800;

/** Runs inside the frame: reports the height its content needs. The root is
    always at least as tall as the frame, so a page that fits is measured by
    its body, which is what lets a frame shrink again. Measuring lays out the
    whole page, so one already past the tallest frame is left alone until it
    has loaded. */
const REPORTER = `<script>(function(){var last=0,due=false;function measure(){due=false;try{var r=document.documentElement,b=document.body;if(!r)return;var h=r.scrollHeight;if(h<=innerHeight+1&&b){var c=getComputedStyle(b);h=Math.ceil(b.getBoundingClientRect().bottom+scrollY+(parseFloat(c.marginBottom)||0));if(b.scrollHeight>b.clientHeight+1)h=Math.max(h,b.scrollHeight)}if(h>0&&Math.abs(h-last)>1){last=h;parent.postMessage({height:h},"*")}}catch(e){}}function soon(){if(!due&&!(last>=${TALLEST}&&document.readyState==="loading")){due=true;requestAnimationFrame(measure)}}addEventListener("load",soon);addEventListener("resize",soon);var watched=null;function watch(){if(document.body&&watched!==document.body&&typeof ResizeObserver!=="undefined"){watched=document.body;new ResizeObserver(soon).observe(watched);seen.disconnect()}soon()}var seen=new MutationObserver(watch);seen.observe(document,{childList:true,subtree:true})})();</script>`;

/** Most bytes of state one widget keeps. */
const MOST_STATE = 48_000;

type ThemeSnapshot = {
  name: string;
  canvas: string;
  panel: string;
  raised: string;
  high: string;
  line: string;
  edge: string;
  text: string;
  soft: string;
  faint: string;
  bright: string;
  hue: string;
  focus: string;
  good: string;
  wait: string;
  bad: string;
  inkOnHue: string;
  sans: string;
  mono: string;
};

function readTheme(): { cssVars: string; snapshot: ThemeSnapshot } {
  const cs = getComputedStyle(document.documentElement);
  const token = (name: string) => cs.getPropertyValue(name).trim();
  const name = document.documentElement.getAttribute("data-theme") || "tourmaline";
  const passThrough = [
    "--canvas", "--panel", "--raised", "--high",
    "--line", "--edge",
    "--text", "--soft", "--faint", "--bright",
    "--hue", "--focus", "--good", "--wait", "--bad", "--ink-on-hue",
    "--prime-1", "--prime-2", "--prime-3", "--prime",
    "--soft-fill", "--well", "--glass", "--lift",
    "--sans", "--mono", "--display", "--title",
    "--r-s", "--r", "--r-l", "--r-xl",
  ];
  const hatchVars: [string, string][] = [
    ["bg", "--canvas"],
    ["surface", "--raised"],
    ["surface-muted", "--panel"],
    ["text", "--text"],
    ["muted", "--soft"],
    ["border", "--edge"],
    ["accent", "--hue"],
    ["on-accent", "--ink-on-hue"],
    ["focus", "--focus"],
    ["shadow", "--lift"],
  ];
  const entries = [
    ...passThrough.map((k) => [k, token(k)] as const).filter(([, v]) => !!v),
    ["--accent", token("--hue") || token("--focus")],
    ...hatchVars.map(([k, from]) => [`--hatch-widget-${k}`, token(from)] as const).filter(([, v]) => !!v),
  ];
  const snapshot: ThemeSnapshot = {
    name,
    canvas: token("--canvas") || "#0b0f0e",
    panel: token("--panel") || "#121816",
    raised: token("--raised") || "#17201d",
    high: token("--high") || "#313835",
    line: token("--line") || "rgba(255,247,248,0.09)",
    edge: token("--edge") || "rgba(255,247,248,0.2)",
    text: token("--text") || "#fff7f8",
    soft: token("--soft") || "#d6d3d3",
    faint: token("--faint") || "#b3b2b1",
    bright: token("--bright") || "#ffffff",
    hue: token("--hue") || token("--focus") || "#a5ebcd",
    focus: token("--focus") || "#ffc0cf",
    good: token("--good") || "#8fe0bb",
    wait: token("--wait") || "#fff7f8",
    bad: token("--bad") || "#ff7d8c",
    inkOnHue: token("--ink-on-hue") || "#0b0f0e",
    sans: token("--sans") || "system-ui, sans-serif",
    mono: token("--mono") || "ui-monospace, monospace",
  };
  return { cssVars: entries.map(([k, v]) => `${k}:${v}`).join(";"), snapshot };
}

/** Runs inside the frame before any widget or artifact script:
    - `window.hatchWidget`: standard Muse state + submit bridge
    - `window.muse`: interactive artifact bridge (`sendPrompt`/`ask`, `copy`,
      `download`, `toast`, `theme`, plus state helpers)
    Tracks real trusted user gestures so an onload script can never spam chat
    messages or downloads without the user clicking/interacting. */
function bridge(saved: unknown, theme: ThemeSnapshot): string {
  const json = JSON.stringify(saved ?? null).replace(/</g, "\\u003c");
  const themeJson = JSON.stringify(theme).replace(/</g, "\\u003c");
  return `<script>(function(){if(window.hatchWidget&&window.muse)return;var state=${json};var seeded=state!==null;var lastUser=0;function markUser(e){if(e&&e.isTrusted)lastUser=Date.now()}["pointerdown","mousedown","touchstart","keydown","click","change","input"].forEach(function(ev){addEventListener(ev,markUser,true)});function active(){return Date.now()-lastUser<5000}function copy(v){try{return JSON.parse(JSON.stringify(v))}catch(e){return v}}function post(msg){try{parent.postMessage(msg,"*")}catch(e){}}var api={theme:Object.freeze(${themeJson}),getState:function(defaults){if(!seeded){state=copy(defaults===undefined?{}:defaults);seeded=true}return state},setState:function(next){state=copy(next);seeded=true;post({widgetState:state});try{window.dispatchEvent(new CustomEvent("hatch-widget-state",{detail:{state:state}}))}catch(e){}},submit:function(next){if(next!==undefined){state=copy(next);seeded=true}post({widgetState:state,widgetSubmit:true,userActive:active()});try{window.dispatchEvent(new CustomEvent("hatch-widget-state",{detail:{state:state}}))}catch(e){}},sendPrompt:function(text){var s=String(text==null?"":text).trim();if(!s)return;post({museAction:"prompt",text:s,userActive:active()})},ask:function(text){api.sendPrompt(text)},copy:function(text){post({museAction:"copy",text:String(text==null?"":text),userActive:active()})},download:function(filename,content){post({museAction:"download",filename:String(filename||"artifact.txt"),content:String(content==null?"":content),userActive:active()})},toast:function(text){var s=String(text==null?"":text).trim();if(!s)return;post({museAction:"toast",text:s})}};window.hatchWidget=api;window.muse=api})();</script>`;
}

/** Policy for an HTML *file* or Artifact Muse sent (a page, not a widget):
    its scripts run and it may load https assets (Chart.js, ECharts, D3,
    Mermaid, etc.), still in an opaque sandbox with no reach into the app. */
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
    can run ahead of it, then the theme variables, dark scrollbars, clean low-
    specificity base styles, and interactive bridges. Document styles still win. */
function head(page: boolean, fill: boolean, saved: unknown, doctype: string): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${page ? PAGE_POLICY : POLICY}">`;
  const { cssVars, snapshot } = readTheme();
  const isLight = document.documentElement.dataset.mode === "light" || getComputedStyle(document.documentElement).colorScheme === "light";
  const scheme = isLight ? "light" : "dark";
  const rootBg = page && fill ? `html{background:${snapshot.canvas};min-height:100%}` : `html,body{margin:0;padding:0;background:transparent}`;
  const css = [
    `:root{${cssVars}}`,
    `html{color-scheme:${scheme}}`,
    rootBg,
    `:where(*,*::before,*::after){box-sizing:border-box}`,
    `:where(body){margin:0;color:var(--text);font:14px/1.55 var(--sans);-webkit-font-smoothing:antialiased}`,
    `:where(button,input,select,textarea){font:inherit;color:inherit}`,
    `:where(canvas,svg){max-width:100%}`,
    `input[type="checkbox"],input[type="radio"]{width:auto;height:auto;flex:none;accent-color:var(--hue);vertical-align:middle}`,
    `input[type="range"]{accent-color:var(--hue)}`,
    `::-webkit-scrollbar{width:8px;height:8px}`,
    `::-webkit-scrollbar-track{background:transparent}`,
    `::-webkit-scrollbar-thumb{background:color-mix(in srgb,var(--text) 18%,transparent);border-radius:999px;border:2px solid transparent;background-clip:padding-box}`,
    `::-webkit-scrollbar-thumb:hover{background:color-mix(in srgb,var(--text) 32%,transparent);border:2px solid transparent;background-clip:padding-box}`,
    `::-webkit-scrollbar-corner{background:transparent}`,
  ].join("");
  const themeAttr = JSON.stringify(snapshot.name).replace(/</g, "\\u003c");
  const schemeAttr = JSON.stringify(scheme);
  const base = `<style>${css}</style><script>document.documentElement.setAttribute("data-theme",${schemeAttr});document.documentElement.setAttribute("data-muse-theme",${themeAttr})</script>`;
  return `${doctype || "<!doctype html>"}${meta}${base}${bridge(saved, snapshot)}${fill ? "" : REPORTER}`;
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
    // Whitespace-only settling between live stream and stored history must
    // never reload a finished interactive widget.
    if (this.done && text.trim() === this.text.trim()) {
      this.text = text;
      return;
    }
    // What was finished stays finished: only a genuinely changed text starts over.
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
  /** A page/artifact may load https assets; an inline widget has no network. */
  page?: boolean;
  /** Fill the box it is in, instead of growing with its content. */
  fill?: boolean;
  /** Names the frame, and remembers its height for the next time. */
  id?: string;
  label: string;
  keep?: Keep;
  /** Interactive bridge actions (sendPrompt, copy, download, toast). */
  actions?: FrameActions;
  /** Buttons for the bar above it: [label, action]. */
  tools?: [string, () => void][];
  /** The frame grew or shrank by this much. */
  resized?: (by: number, frame: HTMLElement) => void;
};

type Live = {
  frame: HTMLIFrameElement;
  heard: (data: Heard) => void;
  stop: () => void;
  park: () => void;
  wrap: HTMLElement;
  near: boolean;
  pinned: boolean;
  left: number;
};
type Heard = {
  loader?: unknown;
  fed?: unknown;
  height?: unknown;
  widgetState?: unknown;
  widgetSubmit?: unknown;
  userActive?: unknown;
  museAction?: unknown;
  text?: unknown;
  filename?: unknown;
  content?: unknown;
};

const live = new Set<Live>();
const heights = new Map<string, number>();
let root: Element | null = null;
const frameWatchers = new WeakMap<Element, (near: boolean) => void>();
const sharedObservers = new Map<Element | null, IntersectionObserver>();

function observerFor(obsRoot: Element | null): IntersectionObserver {
  let obs = sharedObservers.get(obsRoot);
  if (!obs) {
    obs = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const cb = frameWatchers.get(entry.target);
          if (!cb) {
            obs!.unobserve(entry.target);
            continue;
          }
          cb(entry.isIntersecting);
        }
      },
      { root: obsRoot, rootMargin: "480px 0px" },
    );
    sharedObservers.set(obsRoot, obs);
  }
  return obs;
}

/** The scrolling element frames are in, so they start before they show. */
export function framesIn(scroller: Element) {
  root = scroller;
}

window.addEventListener("message", (event) => {
  if (!event.data || typeof event.data !== "object") return;
  for (const one of live) if (one.frame.contentWindow === event.source) return one.heard(event.data as Heard);
});

/** Make room: stop what is gone, then what has been off screen longest. */
export function tidyFrames() {
  for (const one of live) if (!one.wrap.isConnected) one.stop();
  const away = [...live].filter((one) => !one.near && !one.pinned).sort((a, b) => a.left - b.left);
  while (live.size > MOST_LIVE && away.length) away.shift()!.park();
}

/** Draws `opts.feed` in a sandboxed frame. The box keeps its height whatever
    happens inside, so nothing around it jumps. */
export function liveFrame(opts: FrameOptions): LiveFrameEl {
  const wrap = h("div", `widget${opts.page ? " is-page" : ""}${opts.fill ? " fill" : ""}`) as LiveFrameEl;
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
  let lastPromptAt = 0;
  let lastToastAt = 0;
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
    let started = false;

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
      started = true;
      quit();
      const now = ++run;
      queue = [];
      ended = closed = busy = false;
      fed = held = 0;
      let opened = false;
      let startText = "";
      void (opts.keep ? opts.keep.load().catch(() => null) : Promise.resolve(null)).then((saved) => {
        if (now !== run || one !== me) return;
        const mine = (act: () => void) => () => now === run && one === me && act();
        const open = () => {
          if (opened) return;
          opened = true;
          const doctype = /^\s*<!doctype[^>]*>/i.exec(startText)?.[0] ?? "";
          queue.push(head(!!opts.page, !!opts.fill, saved, doctype), startText.slice(doctype.length));
        };
        quit = opts.feed({
          write: (text) =>
            mine(() => {
              held += text.length;
              if (opened) queue.push(text);
              else if ((startText += text).length > 200) open();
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
      started = false;
      clearTimeout(watch);
      tries = 0;
      watch = setTimeout(silent, 5000);
      frame.src = frame.src;
    };

    let lastReported = 0;
    const resize = (to: number) => {
      lastReported = to;
      const cap = wrap.classList.contains("expanded") ? TALLEST_EXPANDED : TALLEST;
      const next = Math.min(cap, Math.max(40, Math.round(to)));
      const by = next - (height || box.offsetHeight);
      if (opts.fill || frozen || Math.abs(by) < 2) return;
      // Still arriving: only ever grow, so half a page does not bounce.
      if (by < 0 && !closed && height) return;
      // A page sized to its own frame grows each time the frame does. Stop
      // it where it is after a few equal steps in a row.
      pushes = by > 0 ? [...pushes.slice(-3), by] : [];
      if (closed && pushes.length === 4 && pushes.every((p) => p === pushes[0])) frozen = true;
      height = next;
      if (opts.id) {
        heights.set(opts.id, next);
        if (heights.size > 200) heights.delete(heights.keys().next().value!);
      }
      box.style.height = `${next}px`;
      wrap.classList.add("drawn");
      opts.resized?.(by, wrap);
    };
    wrap.dataset.refit = "1";
    const refit = () => {
      if (lastReported > 0) {
        frozen = false;
        resize(lastReported);
      }
    };
    wrap.addEventListener("muse:refit", refit);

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
        if (text.length <= MOST_STATE) {
          const flagged = data.widgetSubmit === true && data.userActive !== false;
          opts.keep?.save(JSON.parse(text), flagged);
        }
        return;
      }
      if (typeof data.museAction === "string") {
        const now = Date.now();
        if (data.museAction === "prompt" && typeof data.text === "string") {
          const prompt = data.text.trim().slice(0, 4000);
          if (prompt && data.userActive === true && now - lastPromptAt >= 1500) {
            lastPromptAt = now;
            opts.actions?.prompt?.(prompt);
          }
        } else if (data.museAction === "copy" && typeof data.text === "string") {
          if (data.userActive === true && data.text.length <= 2_000_000) {
            opts.actions?.copy?.(data.text);
          }
        } else if (data.museAction === "download" && typeof data.filename === "string" && typeof data.content === "string") {
          if (data.userActive === true && data.content.length <= 4_000_000) {
            opts.actions?.download?.(data.filename.slice(0, 120), data.content);
          }
        } else if (data.museAction === "toast" && typeof data.text === "string") {
          const msg = data.text.trim().slice(0, 240);
          if (msg && now - lastToastAt >= 400) {
            lastToastAt = now;
            opts.actions?.toast?.(msg);
          }
        }
        return;
      }
      if (typeof data.height === "number" && Number.isFinite(data.height)) resize(data.height);
    };

    const stop = () => {
      wrap.removeEventListener("muse:refit", refit);
      clearTimeout(watch);
      quit();
      run++;
      live.delete(me);
      if (one === me) one = null;
      frame.remove();
      if (!wrap.isConnected) {
        frameWatchers.delete(wrap);
        obs.unobserve(wrap);
      }
    };
    const me: Live = { frame, heard, stop, park: stop, wrap, near: true, pinned: !!opts.fill, left: 0 };
    // A loader that never answers did not load: once more, then say so.
    const silent = () => {
      if (one !== me || started) return;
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
    tidyFrames();
  };

  wrap.reload = () => start();

  // Started a little before it comes into view, so it is there by then.
  const obs = observerFor(opts.fill ? null : root);
  frameWatchers.set(wrap, (near) => {
    if (!wrap.isConnected) {
      frameWatchers.delete(wrap);
      obs.unobserve(wrap);
      one?.stop();
      return;
    }
    if (one) {
      one.near = near;
      one.left = near ? 0 : Date.now();
      if (!near) tidyFrames();
    } else if (near && !box.querySelector(".widget-note")) start();
  });
  obs.observe(wrap);
  return wrap;
}

/** Does this HTML need the network? Then it runs as a page, not a widget. */
export const usesNetwork = (html: string) => /(?:src|href|action)\s*=\s*["']?https:\/\/|url\(\s*["']?https:\/\/|(?:from|import|fetch|import\()\s*\(?\s*["'`]https:\/\//i.test(html);
