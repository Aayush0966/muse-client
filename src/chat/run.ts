// The Run button of a code block. HTML, SVG and browser JavaScript play in a
// sandboxed frame right under the block (sandbox.ts). Python, shell, Node and
// the like run on this computer through the app, isolated by bubblewrap with
// no network and no access to the user's files (src-tauri/src/run.rs).
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";
import { LiveText, liveFrame, usesNetwork } from "./sandbox";

const htmlFrame = (html: string, opts: { resized: (by: number, frame: HTMLElement) => void; label: string }) =>
  liveFrame({ ...opts, feed: new LiveText(html).feed, page: usesNetwork(html) });

const PAGE = new Set(["html", "htm", "xhtml"]);
const SVG = new Set(["svg"]);
const SCRIPT = new Set(["javascript", "js", "jsx"]);
const LOCAL = new Set(["python", "py", "python3", "bash", "shell", "sh", "zsh", "console", "node", "nodejs", "mjs", "ruby", "rb", "perl", "pl", "lua", "php"]);

const norm = (lang: string) => lang.trim().toLowerCase();

export function canRun(lang: string): boolean {
  const l = norm(lang);
  return PAGE.has(l) || SVG.has(l) || SCRIPT.has(l) || LOCAL.has(l);
}

/** A page that shows what a script logs, and its errors. */
function scriptPage(code: string): string {
  const safe = code.replace(/<\/(script)/gi, "<\\/$1");
  return `<pre id="out" style="font:13px/1.5 ui-monospace,monospace;white-space:pre-wrap;margin:0;padding:10px 12px;color:var(--hatch-widget-text)"></pre>
<script>(function(){var o=document.getElementById("out");function show(kind,args){var line=Array.prototype.map.call(args,function(x){if(typeof x==="string")return x;try{return JSON.stringify(x,null,2)}catch(e){return String(x)}}).join(" ");o.textContent+=(kind==="error"?"✖ ":kind==="warn"?"⚠ ":"")+line+"\\n"}["log","info","warn","error","debug"].forEach(function(k){console[k]=function(){show(k,arguments)}});window.addEventListener("error",function(e){show("error",[e.message])});window.addEventListener("unhandledrejection",function(e){show("error",[String(e.reason)])});setTimeout(function(){if(!o.textContent)o.textContent="(ran, printed nothing)"},400)})();</script>
<script>${safe}</script>`;
}

type Ran = { stdout: string; stderr: string; code: number | null; timed_out: boolean; ms: number };

/** Run `code` and return what shows its result. `resized` keeps the chat scrolled. */
export function run(code: string, lang: string, resized: (by: number, frame: HTMLElement) => void): HTMLElement {
  const l = norm(lang);
  if (PAGE.has(l)) return htmlFrame(code, { resized, label: "Output · runs in isolation" });
  if (SVG.has(l)) return htmlFrame(`<!doctype html><body style="margin:0">${code}</body>`, { resized, label: "Output · runs in isolation" });
  if (SCRIPT.has(l)) return htmlFrame(scriptPage(code), { resized, label: "Console · runs in isolation" });
  const out = el("div", "run-out");
  const head = el("div", "run-head", "Running in a sandbox…");
  const body = el("pre", "run-body");
  out.append(head, body);
  invoke<Ran>("code_run", { lang: l, code }).then(
    (ran) => {
      const status = ran.timed_out ? "stopped (too long)" : ran.code === 0 ? "done" : `exit ${ran.code ?? "?"}`;
      head.textContent = `Ran in a sandbox (no network, no files) · ${status} · ${(ran.ms / 1000).toFixed(1)} s`;
      body.replaceChildren();
      if (ran.stdout) body.append(el("span", "", ran.stdout));
      if (ran.stderr) body.append(el("span", "run-err", ran.stdout && !ran.stdout.endsWith("\n") ? `\n${ran.stderr}` : ran.stderr));
      if (!ran.stdout && !ran.stderr) body.append(el("span", "faint", "(printed nothing)"));
      out.classList.toggle("failed", ran.code !== 0);
      resized(0, out);
    },
    (error) => {
      head.textContent = "Could not run";
      body.textContent = String(error);
      out.classList.add("failed");
      resized(0, out);
    },
  );
  return out;
}
