// Layer 3: Muse's own HTML, for what the component set cannot express. It runs
// in an iframe with scripts only: no same-origin access (so no reach into the
// chat, the app's commands, storage or cookies), no forms, popups, downloads
// or navigation of the page. A content policy inside the document blocks all
// network access and everything but inline script and style; the only
// message the page will listen to is a height. It can be closed, and it is
// unloaded when it has been off screen for a while.
import { invoke } from "@tauri-apps/api/core";
import { button, h } from "./dom";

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

/** The document with its policy first, so no script of Muse's can run before it. */
export function guarded(html: string): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${POLICY}">`;
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html.slice(0, 200));
  return doctype ? `${doctype[0]}${meta}${REPORTER}${html.slice(doctype[0].length)}` : `<!doctype html>${meta}${REPORTER}${html}`;
}

const frames = new Map<Window, HTMLIFrameElement>();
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
    const data = (event.data ?? null) as { height?: unknown; ready?: unknown } | null;
    if (data?.ready === true) {
      readyFrames.add(source);
      return;
    }
    const frame = frames.get(source);
    if (!frame) return;
    const height = data?.height;
    if (typeof height !== "number" || !Number.isFinite(height)) return;
    frame.style.height = `${Math.min(900, Math.max(120, Math.round(height)))}px`;
    frame.dispatchEvent(new Event("gu-size"));
  });
}

export function htmlFrame(html: string, opts: { allowed: boolean; resized?: () => void }): HTMLElement {
  const wrap = h("div", "gu-sandbox");
  listen();
  const note = (text: string, again?: [string, () => void]) => {
    const box = h("div", "gu-hidden");
    box.append(h("span", "", text));
    if (again) box.append(button(again[0], "gu-link", (event) => event.isTrusted && again[1]()));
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
    const f = h("iframe", "", undefined, { sandbox: "allow-scripts", title: "Interactive reply from Muse", referrerpolicy: "no-referrer", allow: "" });
    let loaded = false;
    f.addEventListener("load", () => {
      loaded = true;
      if (f.contentWindow) frames.set(f.contentWindow, f);
    });
    f.addEventListener("gu-size", () => opts.resized?.());
    const bar = h("div", "gu-sandbox-bar");
    bar.append(
      h("span", "", "Custom visualisation · runs in isolation"),
      button("Close", "", (event) => {
        if (!event.isTrusted) return;
        closed = true;
        stop();
        note("Visualisation closed.", ["Open again", () => ((closed = false), start())]);
      }),
    );
    wrap.append(bar, f);
    frame = f;
    // Load the document from the app's own widget scheme when it offers
    // one. A document served from widget:// carries its own content
    // policy, so the main window's policy — which forbids inline scripts —
    // cannot silence it. A srcdoc document inherits that policy instead,
    // which is why widgets stayed blank even after the frame itself was
    // fixed in 0.2.7: the frame loaded, but none of its scripts ever ran.
    // Without the scheme (an older build), fall back to srcdoc as before.
    let served = false;
    const loadDoc = () => {
      void invoke("widget_put", { html: guarded(html) })
        .then((url) => {
          if (closed || frame !== f) return;
          served = true;
          f.src = url as string;
        })
        .catch(() => {
          if (closed || frame !== f) return;
          served = false;
          f.srcdoc = guarded(html);
        });
    };
    loadDoc();
    let tries = 0;
    const watch = () => {
      if (closed || frame !== f) return;
      // The frame is alive when its reporter answered or it reported a
      // height: its scripts ran. A frame that loaded but stayed silent
      // never started — except on the srcdoc fallback, where a widget with
      // its own strict policy can still show static content, so a loaded
      // fallback frame is left alone.
      if (f.contentWindow && readyFrames.has(f.contentWindow)) return;
      if (f.style.height !== "") return;
      if (loaded && !served) return;
      if (tries === 0) {
        tries = 1;
        loadDoc();
        watchTimer = setTimeout(watch, 2500);
      } else {
        stop();
        note("Visualisation didn't start — its scripts didn't run.", ["Try again", start]);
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

  if (html.length > MOST_HTML) note("This visualisation is too large to run here.");
  else if (!html.trim()) note("This visualisation arrived empty.");
  else if (!opts.allowed) note("Custom visualisations are turned off.", ["Run this one", start]);
  else start();
  return wrap;
}
