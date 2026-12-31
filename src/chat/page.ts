// Artifacts Muse creates in a reply: ```artifact, ```page, full ```html
// documents, ```svg graphics, and ```mermaid diagrams. They appear as tactile
// cards in the chat and open interactively in the split side pane beside the
// chat, with live streaming, versions, syntax-highlighted code, reset & export.
import { el } from "./markdown";

export type ArtifactKind = "html" | "svg" | "mermaid";

export type ArtifactVersion = {
  source: string;
  kind: ArtifactKind;
  complete: boolean;
};

/** One named artifact in a conversation, with all of its versions in order. */
export type Artifact = {
  title: string;
  kind: ArtifactKind;
  versions: ArtifactVersion[];
};

/** Keep backwards-compatible alias for code referring to Page. */
export type Page = Artifact;

/** An ```html block past this size that is a full document (or titled app)
    becomes an Artifact in the side pane rather than an inline mini-widget. */
const FULL_DOC_SIZE = 1600;
const TITLED_DOC_SIZE = 900;

export function artifactKind(lang: string, source: string): ArtifactKind | null {
  const l = lang.toLowerCase();
  if (l === "artifact" || l === "page") return "html";
  if (l === "svg") return "svg";
  if (l === "mermaid") return "mermaid";
  if (l === "html") {
    const head = source.slice(0, 500);
    if (/<!doctype html|<html[\s>]/i.test(head) && source.length > FULL_DOC_SIZE) return "html";
    if (/<title[^>]*>[\s\S]*?<\/title>/i.test(head) && source.length > TITLED_DOC_SIZE) return "html";
  }
  return null;
}

export function isArtifact(lang: string, source: string): boolean {
  return artifactKind(lang, source) !== null;
}

export const isPage = isArtifact;

export function artifactLabel(kind: ArtifactKind): string {
  if (kind === "svg") return "SVG Graphic";
  if (kind === "mermaid") return "Mermaid Diagram";
  return "Interactive";
}

export function artifactExt(kind: ArtifactKind): string {
  if (kind === "svg") return "svg";
  if (kind === "mermaid") return "mmd";
  return "html";
}

export function artifactCodeLang(kind: ArtifactKind): string {
  if (kind === "mermaid") return "markdown";
  return "xml";
}

function titleFromInfo(info: string): string {
  const quoted = /\btitle\s*=\s*(?:"([^"]{1,80})"|'([^']{1,80})')/i.exec(info);
  const raw = quoted?.[1] ?? quoted?.[2];
  if (raw?.trim()) return raw.trim();
  // Also accept bare trailing text after ```artifact My Title (if not key=val).
  const rest = info.replace(/^\S+\s*/, "").trim();
  if (rest && !/=/.test(rest)) return rest.replace(/^["']|["']$/g, "").trim().slice(0, 80);
  return "";
}

function mermaidDefaultTitle(source: string): string {
  const comment = /^\s*%%\s*title\s*:\s*(.+)$/im.exec(source)?.[1];
  if (comment?.trim()) return comment.trim().slice(0, 80);
  const yaml = /^---\s*[\r\n]+[\s\S]*?^\s*title\s*:\s*["']?([^"'\r\n]+)["']?/im.exec(source)?.[1];
  if (yaml?.trim()) return yaml.trim().slice(0, 80);
  const inline = /^\s*title\s+(.+)$/im.exec(source)?.[1];
  if (inline?.trim()) return inline.trim().slice(0, 80);
  const first = source.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  if (first === "flowchart" || first === "graph") return "Flowchart";
  if (first === "sequencediagram") return "Sequence Diagram";
  if (first === "erdiagram") return "Entity Diagram";
  if (first === "statediagram" || first === "statediagram-v2") return "State Diagram";
  if (first === "classdiagram") return "Class Diagram";
  if (first === "gantt") return "Project Timeline";
  if (first === "pie") return "Pie Chart";
  if (first === "mindmap") return "Mind Map";
  if (first === "timeline") return "Timeline";
  if (first === "xychart-beta") return "Chart";
  if (first === "gitgraph") return "Git Graph";
  return "Diagram";
}

export function artifactTitle(source: string, kind: ArtifactKind = "html", info = ""): string {
  const fromInfo = titleFromInfo(info);
  if (fromInfo) return fromInfo.slice(0, 80);
  if (kind === "mermaid") return mermaidDefaultTitle(source);
  const found =
    /<title[^>]*>([\s\S]*?)<\/title>/i.exec(source) ??
    /<h1[^>]*>([\s\S]*?)<\/h1>/i.exec(source) ??
    /<h2[^>]*>([\s\S]*?)<\/h2>/i.exec(source);
  const text = found?.[1].replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim();
  if (text) return text.slice(0, 80);
  if (kind === "svg") {
    const aria = /\baria-label\s*=\s*["']([^"']{1,80})["']/i.exec(source)?.[1]?.trim();
    return aria || "Vector Graphic";
  }
  return "Artifact";
}

export const pageTitle = (source: string) => artifactTitle(source, "html");

function escapeHtml(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function safeJson(value: unknown): string {
  return JSON.stringify(value).replace(/</g, "\\u003c");
}

/** Wrap a standalone SVG into an interactive pan/zoom/grid/export artifact. */
function wrapSvg(svg: string, title: string): string {
  const name = escapeHtml(title);
  const safeName = title.replace(/[^a-zA-Z0-9_-]+/g, "-").replace(/^-|-$/g, "") || "graphic";
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>${name}</title>
<style>
  html,body{height:100%;margin:0;overflow:hidden;background:var(--canvas);color:var(--text);font-family:var(--sans)}
  .shell{display:flex;flex-direction:column;height:100%}
  .bar{display:flex;align-items:center;gap:6px;padding:10px 14px;border-bottom:1px solid var(--line);background:color-mix(in srgb,var(--panel) 94%,var(--canvas));z-index:2}
  .bar .sp{flex:1}
  .bar button{height:30px;padding:0 10px;border-radius:8px;border:1px solid var(--line);background:var(--raised);color:var(--soft);font-size:12.5px;font-weight:500;cursor:pointer;transition:background 120ms,color 120ms,border-color 120ms}
  .bar button:hover{background:var(--high);color:var(--text);border-color:var(--edge)}
  .bar button[aria-pressed="true"]{background:color-mix(in srgb,var(--hue) 18%,var(--raised));border-color:color-mix(in srgb,var(--hue) 50%,transparent);color:var(--text)}
  .zoom-val{min-width:44px;text-align:center;font-size:12px;color:var(--faint);font-variant-numeric:tabular-nums}
  .stage{position:relative;flex:1;min-height:0;overflow:hidden;display:grid;place-items:center;cursor:grab;user-select:none}
  .stage.grid{background-image:radial-gradient(color-mix(in srgb,var(--text) 12%,transparent) 1px,transparent 1px);background-size:20px 20px}
  .stage:active{cursor:grabbing}
  .canvas{transform-origin:center center;transition:transform 60ms linear;padding:28px;display:flex;align-items:center;justify-content:center}
  .canvas svg{max-width:none;height:auto;display:block;filter:drop-shadow(0 12px 28px rgba(0,0,0,0.35))}
</style>
</head>
<body>
<div class="shell">
  <div class="bar">
    <button type="button" id="out" title="Zoom out">−</button>
    <span class="zoom-val" id="zv">100%</span>
    <button type="button" id="in" title="Zoom in">+</button>
    <button type="button" id="fit" title="Reset view">Fit</button>
    <button type="button" id="grid" aria-pressed="true" title="Toggle dot grid">Grid</button>
    <span class="sp"></span>
    <button type="button" id="copy">Copy SVG</button>
    <button type="button" id="dl">Download SVG</button>
  </div>
  <div class="stage grid" id="stage">
    <div class="canvas" id="canvas">${svg}</div>
  </div>
</div>
<script>
(function(){
  var stage=document.getElementById("stage"),canvas=document.getElementById("canvas"),zv=document.getElementById("zv");
  var scale=1,tx=0,ty=0,drag=null;
  var raw=${safeJson(svg)};
  function apply(smooth){
    canvas.style.transition=smooth?"transform 140ms ease":"none";
    canvas.style.transform="translate("+tx+"px,"+ty+"px) scale("+scale+")";
    zv.textContent=Math.round(scale*100)+"%";
  }
  function fit(){
    var svg=canvas.querySelector("svg");
    if(!svg){scale=1;tx=0;ty=0;return apply(true);}
    var sr=stage.getBoundingClientRect();
    scale=1;tx=0;ty=0;apply(false);
    var br=svg.getBoundingClientRect();
    if(br.width>0&&br.height>0){
      var s=Math.min((sr.width-56)/br.width,(sr.height-56)/br.height,2);
      scale=Math.max(0.2,Math.min(4,s));
    }
    apply(true);
  }
  document.getElementById("in").onclick=function(){scale=Math.min(5,scale*1.2);apply(true)};
  document.getElementById("out").onclick=function(){scale=Math.max(0.15,scale/1.2);apply(true)};
  document.getElementById("fit").onclick=fit;
  document.getElementById("grid").onclick=function(e){
    var on=stage.classList.toggle("grid");
    e.currentTarget.setAttribute("aria-pressed",String(on));
  };
  document.getElementById("copy").onclick=function(){window.muse&&window.muse.copy(raw)};
  document.getElementById("dl").onclick=function(){window.muse&&window.muse.download(${safeJson(safeName + ".svg")},raw)};
  stage.addEventListener("wheel",function(e){
    e.preventDefault();
    var factor=e.deltaY<0?1.12:1/1.12;
    scale=Math.max(0.15,Math.min(6,scale*factor));
    apply(false);
  },{passive:false});
  stage.addEventListener("pointerdown",function(e){
    drag={x:e.clientX-tx,y:e.clientY-ty};
    stage.setPointerCapture(e.pointerId);
  });
  stage.addEventListener("pointermove",function(e){
    if(!drag)return;
    tx=e.clientX-drag.x;ty=e.clientY-drag.y;apply(false);
  });
  stage.addEventListener("pointerup",function(){drag=null});
  stage.addEventListener("pointercancel",function(){drag=null});
  requestAnimationFrame(fit);
})();
</script>
</body>
</html>`;
}

/** Wrap a Mermaid block into an interactive pan/zoom/SVG-export diagram viewer
    styled with Muse's live gemstone theme tokens. */
function wrapMermaid(code: string, title: string): string {
  const name = escapeHtml(title);
  const safeName = title.replace(/[^a-zA-Z0-9_-]+/g, "-").replace(/^-|-$/g, "") || "diagram";
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>${name}</title>
<style>
  html,body{height:100%;margin:0;overflow:hidden;background:var(--canvas);color:var(--text);font-family:var(--sans)}
  .shell{display:flex;flex-direction:column;height:100%}
  .bar{display:flex;align-items:center;gap:6px;padding:10px 14px;border-bottom:1px solid var(--line);background:color-mix(in srgb,var(--panel) 94%,var(--canvas));z-index:2}
  .bar .sp{flex:1}
  .bar button{height:30px;padding:0 10px;border-radius:8px;border:1px solid var(--line);background:var(--raised);color:var(--soft);font-size:12.5px;font-weight:500;cursor:pointer;transition:background 120ms,color 120ms}
  .bar button:hover{background:var(--high);color:var(--text)}
  .zoom-val{min-width:44px;text-align:center;font-size:12px;color:var(--faint);font-variant-numeric:tabular-nums}
  .stage{position:relative;flex:1;min-height:0;overflow:hidden;display:grid;place-items:center;cursor:grab;user-select:none;background-image:radial-gradient(color-mix(in srgb,var(--text) 10%,transparent) 1px,transparent 1px);background-size:22px 22px}
  .stage:active{cursor:grabbing}
  .canvas{transform-origin:center center;padding:28px}
  .canvas svg{max-width:none;height:auto;display:block}
  .status{color:var(--soft);font-size:13.5px;padding:18px;text-align:center;max-width:560px}
  .fallback{margin:16px;padding:14px;border-radius:12px;background:var(--panel);border:1px solid var(--line);color:var(--soft);font:12.5px/1.6 var(--mono);white-space:pre-wrap;text-align:left;max-height:60vh;overflow:auto;user-select:text;cursor:text}
</style>
</head>
<body>
<div class="shell">
  <div class="bar">
    <button type="button" id="out" title="Zoom out">−</button>
    <span class="zoom-val" id="zv">100%</span>
    <button type="button" id="in" title="Zoom in">+</button>
    <button type="button" id="fit" title="Reset view">Fit</button>
    <span class="sp"></span>
    <button type="button" id="copy">Copy Mermaid</button>
    <button type="button" id="dl">Download SVG</button>
  </div>
  <div class="stage" id="stage">
    <div class="canvas" id="canvas"><div class="status">Rendering diagram…</div></div>
  </div>
</div>
<script type="module">
  const source = ${safeJson(code)};
  const stage = document.getElementById("stage");
  const canvas = document.getElementById("canvas");
  const zv = document.getElementById("zv");
  let scale = 1, tx = 0, ty = 0, drag = null, renderedSvg = "";
  function apply(smooth) {
    canvas.style.transition = smooth ? "transform 140ms ease" : "none";
    canvas.style.transform = "translate(" + tx + "px," + ty + "px) scale(" + scale + ")";
    zv.textContent = Math.round(scale * 100) + "%";
  }
  function fit() {
    const svg = canvas.querySelector("svg");
    if (!svg) return;
    const sr = stage.getBoundingClientRect();
    scale = 1; tx = 0; ty = 0; apply(false);
    const br = svg.getBoundingClientRect();
    if (br.width > 0 && br.height > 0) {
      scale = Math.max(0.2, Math.min(2.5, Math.min((sr.width - 56) / br.width, (sr.height - 56) / br.height)));
    }
    apply(true);
  }
  document.getElementById("in").onclick = () => { scale = Math.min(5, scale * 1.2); apply(true); };
  document.getElementById("out").onclick = () => { scale = Math.max(0.15, scale / 1.2); apply(true); };
  document.getElementById("fit").onclick = fit;
  document.getElementById("copy").onclick = () => window.muse?.copy(source);
  document.getElementById("dl").onclick = () => {
    if (renderedSvg) window.muse?.download(${safeJson(safeName + ".svg")}, renderedSvg);
    else window.muse?.download(${safeJson(safeName + ".mmd")}, source);
  };
  stage.addEventListener("wheel", (e) => {
    e.preventDefault();
    scale = Math.max(0.15, Math.min(6, scale * (e.deltaY < 0 ? 1.12 : 1 / 1.12)));
    apply(false);
  }, { passive: false });
  stage.addEventListener("pointerdown", (e) => {
    if (e.target.closest(".fallback")) return;
    drag = { x: e.clientX - tx, y: e.clientY - ty };
    stage.setPointerCapture(e.pointerId);
  });
  stage.addEventListener("pointermove", (e) => {
    if (!drag) return;
    tx = e.clientX - drag.x; ty = e.clientY - drag.y; apply(false);
  });
  stage.addEventListener("pointerup", () => { drag = null; });
  stage.addEventListener("pointercancel", () => { drag = null; });
  try {
    const mod = await import("https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.esm.min.mjs");
    const mermaid = mod.default;
    const t = window.muse?.theme ?? {};
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: "base",
      themeVariables: {
        darkMode: true,
        background: t.canvas || "#0b0f0e",
        primaryColor: t.raised || "#17201d",
        primaryTextColor: t.text || "#fff7f8",
        primaryBorderColor: t.hue || "#a5ebcd",
        secondaryColor: t.panel || "#121816",
        secondaryTextColor: t.soft || "#d6d3d3",
        secondaryBorderColor: t.edge || "rgba(255,247,248,0.22)",
        tertiaryColor: t.high || "#313835",
        lineColor: t.soft || "#d6d3d3",
        textColor: t.text || "#fff7f8",
        mainBkg: t.raised || "#17201d",
        nodeBorder: t.hue || "#a5ebcd",
        clusterBkg: t.panel || "#121816",
        clusterBorder: t.edge || "rgba(255,247,248,0.2)",
        edgeLabelBackground: t.panel || "#121816",
        fontFamily: t.sans || "system-ui, sans-serif",
      },
    });
    const { svg } = await mermaid.render("muse-mmd-" + Date.now(), source);
    renderedSvg = svg;
    canvas.innerHTML = svg;
    requestAnimationFrame(fit);
  } catch (err) {
    const msg = err && err.message ? err.message : String(err);
    canvas.innerHTML = "";
    const status = document.createElement("div");
    status.className = "status";
    status.textContent = "Could not render Mermaid diagram (" + msg + ")";
    const pre = document.createElement("pre");
    pre.className = "fallback";
    pre.textContent = source;
    canvas.append(status, pre);
  }
</script>
</body>
</html>`;
}

/** Convert an artifact's raw source into the runnable HTML document fed into
    the sandboxed iframe. */
export function artifactDocument(source: string, kind: ArtifactKind, title: string): string {
  if (kind === "svg") return wrapSvg(source, title);
  if (kind === "mermaid") return wrapMermaid(source, title);
  return source;
}

const FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})([^\n]*)$/gm;

/** Extract all fenced blocks matching artifact languages from `text`,
    including an in-progress unclosed block when `includeOpen` is true. */
function extractArtifacts(text: string, includeOpen: boolean): { info: string; lang: string; source: string; complete: boolean }[] {
  const out: { info: string; lang: string; source: string; complete: boolean }[] = [];
  const lines = text.split("\n");
  let open: { fence: string; lang: string; info: string; body: string[] } | null = null;
  for (const line of lines) {
    const trimmed = line.trim();
    if (!open) {
      const m = /^ {0,3}(`{3,}|~{3,})([^\n]*)$/.exec(line);
      if (m) {
        const info = m[2].trim();
        const lang = info.split(/\s/)[0]?.toLowerCase() ?? "";
        open = { fence: m[1], lang, info, body: [] };
      }
      continue;
    }
    const closes =
      trimmed.length >= open.fence.length &&
      trimmed[0] === open.fence[0] &&
      trimmed.split("").every((c) => c === open!.fence[0]);
    if (closes) {
      out.push({ info: open.info, lang: open.lang, source: open.body.join("\n"), complete: true });
      open = null;
    } else {
      open.body.push(line);
    }
  }
  if (open && includeOpen) {
    out.push({ info: open.info, lang: open.lang, source: open.body.join("\n"), complete: false });
  }
  void FENCE_OPEN;
  return out;
}

type ExtractedBlock = { info: string; lang: string; source: string; complete: boolean };
// Key by immutable completed message, not its potentially very large text.
// Dropping history (e.g. closing a temporary chat) releases the cache too.
type ArtifactMessage = { role: string; done: boolean; text: string };
const extractCache = new WeakMap<ArtifactMessage, ExtractedBlock[]>();

function cachedExtractArtifacts(message: ArtifactMessage): ExtractedBlock[] {
  if (!message.done) return extractArtifacts(message.text, true);
  let blocks = extractCache.get(message);
  if (!blocks) {
    blocks = extractArtifacts(message.text, false);
    extractCache.set(message, blocks);
  }
  return blocks;
}

/** Every artifact in the conversation, by title, versions in order. Includes
    an actively streaming artifact from an unfinished assistant reply so the
    split side pane can render it live as Muse writes. */
export function collectArtifacts(messages: ArtifactMessage[]): Map<string, Artifact> {
  const artifacts = new Map<string, Artifact>();
  for (const msg of messages) {
    if (msg.role !== "assistant" || !msg.text.includes("```")) continue;
    const blocks = cachedExtractArtifacts(msg);
    for (const block of blocks) {
      const kind = artifactKind(block.lang, block.source);
      if (!kind) continue;
      // Don't create a phantom artifact until we have at least some content.
      if (!block.complete && block.source.trim().length < 24) continue;
      const title = artifactTitle(block.source, kind, block.info);
      const art = artifacts.get(title) ?? { title, kind, versions: [] };
      const last = art.versions[art.versions.length - 1];
      if (!last || last.source !== block.source || last.complete !== block.complete) {
        // Update an in-progress version in place rather than duplicating it.
        if (last && !last.complete) {
          art.versions[art.versions.length - 1] = { source: block.source, kind, complete: block.complete };
        } else {
          art.versions.push({ source: block.source, kind, complete: block.complete });
        }
      }
      art.kind = kind;
      artifacts.set(title, art);
    }
  }
  return artifacts;
}

/** Backwards-compatible wrapper for callers passing raw text arrays. */
export function collectPages(texts: string[]): Map<string, Artifact> {
  return collectArtifacts(texts.map((text) => ({ role: "assistant", done: true, text })));
}

/** While Muse is still writing an interactive block. */
export function writing(label = "Preparing a question…"): HTMLElement {
  const node = el("div", "writing question");
  node.append(el("span", "writing-bar"), el("span", "writing-text", label));
  return node;
}
