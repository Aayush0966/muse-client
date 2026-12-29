// Looking at a file or Artifact Muse made, without leaving the chat.
// Interactive artifacts stream live into the split side pane beside the chat,
// with Preview / syntax-highlighted Code tabs, versions, Reset, Copy, Save,
// Full width and drag-to-resize.
import { invoke } from "@tauri-apps/api/core";
import { copyText, el, highlight, markdown } from "./markdown";
import {
  artifactCodeLang,
  artifactDocument,
  artifactExt,
  artifactLabel,
  type Artifact,
  type ArtifactKind,
  type Page,
} from "./page";
import type { Pdf } from "./pdf";
import { fileFeed, type FrameActions, type LiveFrameEl, LiveText, liveFrame, tidyFrames } from "./sandbox";

export type { Artifact, Page };
export type MuseFile = { path: string; kind: "image" | "audio" | "video" | "file"; name: string; bytes: number | null };

const TEXT = new Set(
  "txt log json yaml yml toml xml ini cfg conf env py js mjs ts tsx jsx rs sh bash zsh fish css scss c h cpp hpp java kt go rb php sql swift lua r pl diff patch tex srt vtt".split(" "),
);
const OUTSIDE = new Set("rtf epub doc docx xls xlsx ppt pptx odt ods odp".split(" "));
const IMAGE = new Set("png jpg jpeg gif webp bmp svg avif".split(" "));
const AUDIO = new Set("mp3 wav ogg flac m4a opus".split(" "));
const VIDEO = new Set("mp4 webm mov mkv".split(" "));
/** Text is put on the page this much at a time, as you scroll to it, so a
    huge file cannot freeze the page. */
const TEXT_STEP = 100_000;
/** Markdown longer than this is shown as the text it is. */
const MOST_MARKDOWN = 1_000_000;
const MOST_HIGHLIGHT = 150_000;
const MOST_ROWS = 500;

export const extension = (name: string) => {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
};

type How = "pdf" | "image" | "audio" | "video" | "page" | "markdown" | "table" | "text" | "outside" | null;

/** How a file can be looked at, or null when it can only be saved. */
export function how(file: MuseFile): How {
  const ext = extension(file.name);
  if (ext === "pdf") return "pdf";
  if (OUTSIDE.has(ext)) return "outside";
  if (file.kind === "image" || IMAGE.has(ext)) return "image";
  if (file.kind === "audio" || AUDIO.has(ext)) return "audio";
  if (file.kind === "video" || VIDEO.has(ext)) return "video";
  if (ext === "md" || ext === "markdown") return "markdown";
  if (ext === "csv" || ext === "tsv") return "table";
  if (ext === "html" || ext === "htm") return "page";
  return TEXT.has(ext) ? "text" : null;
}

/** Rows of a comma or tab separated file, quotes and all. */
export function rows(text: string, separator: string): string[][] {
  const all: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < text.length && all.length < MOST_ROWS; i++) {
    const c = text[i];
    if (quoted) {
      if (c !== '"') cell += c;
      else if (text[i + 1] === '"') cell += text[++i];
      else quoted = false;
    } else if (c === '"' && cell === "") quoted = true;
    else if (c === separator) {
      row.push(cell);
      cell = "";
    } else if (c === "\n") {
      row.push(cell);
      all.push(row);
      row = [];
      cell = "";
    } else if (c !== "\r") cell += c;
  }
  if ((cell !== "" || row.length) && all.length < MOST_ROWS) all.push([...row, cell]);
  return all;
}

const $ = (id: string) => document.getElementById(id)!;
let showing: string | null = null;
let url: string | null = null;
let before: Element | null = null;
let pdf: Pdf | null = null;
let textObserver: IntersectionObserver | null = null;
let onChange: ((shownTitle: string | null, dismissedTitle?: string | null) => void) | null = null;

function releaseViewerUrl() {
  if (url) {
    URL.revokeObjectURL(url);
    url = null;
  }
}

function clearTextObserver() {
  textObserver?.disconnect();
  textObserver = null;
}

/** Subscribe to viewer open / switch / close events (for active card state). */
export function onViewerChange(fn: (shownTitle: string | null, dismissedTitle?: string | null) => void) {
  onChange = fn;
}

/** The buttons only a PDF has. */
function pdfTools(on: boolean) {
  for (const id of ["view-page", "view-out", "view-in"]) $(id).hidden = !on;
  $("view-page").textContent = "";
}

export function closeViewer(byUser = false) {
  if ($("viewer").hidden) return;
  const was = shownArtifact?.artifact.title ?? null;
  $("viewer").hidden = true;
  document.body.classList.remove("viewer-open", "viewer-full");
  pageTools(false);
  shownArtifact = null;
  clearTextObserver();
  $("view-body").replaceChildren();
  tidyFrames();
  releaseViewerUrl();
  showing = null;
  pdf?.close();
  pdf = null;
  onChange?.(null, byUser ? was : null);
  if (before instanceof HTMLElement) before.focus();
}

/** Text of any length: more of it is added as the end comes near. */
function longText(text: string): HTMLElement {
  clearTextObserver();
  const node = el("pre");
  let at = 0;
  const more = () => {
    let end = Math.min(text.length, at + TEXT_STEP);
    if (end < text.length) end = Math.max(at + 1, text.lastIndexOf("\n", end) + 1 || end);
    if (end <= at) end = Math.min(text.length, at + TEXT_STEP);
    node.append(el("span", "text-step", text.slice(at, end)));
    at = end;
    if (at >= text.length) return;
    const mark = el("span", "text-more");
    node.append(mark);
    const seen = new IntersectionObserver(
      (entries) => {
        if (!mark.isConnected) {
          seen.disconnect();
          if (textObserver === seen) textObserver = null;
          return;
        }
        if (!entries.some((e) => e.isIntersecting)) return;
        seen.disconnect();
        if (textObserver === seen) textObserver = null;
        mark.remove();
        more();
      },
      { root: $("view-body"), rootMargin: "1200px" },
    );
    textObserver = seen;
    seen.observe(mark);
  };
  more();
  return node;
}

function codeView(source: string, kind: ArtifactKind): HTMLElement {
  if (source.length > MOST_HIGHLIGHT) return longText(source);
  const lit = highlight(source, artifactCodeLang(kind));
  const pre = el("pre", "view-code");
  pre.append(lit?.node ?? el("code", "", source));
  return pre;
}

async function draw(file: MuseFile, as: Exclude<How, "outside" | null>, actions?: FrameActions): Promise<Node> {
  if (as === "page") return liveFrame({ feed: fileFeed(file.path), page: true, fill: true, label: file.name, actions });
  if (as === "image" && (file.path.startsWith("https://") || file.path.startsWith("http://") || file.path.startsWith("data:image/"))) {
    const img = el("img");
    img.alt = file.name;
    img.src = file.path;
    return img;
  }
  const bytes = await invoke<ArrayBuffer>("chat_file", { path: file.path });
  if (showing !== file.path) return document.createDocumentFragment();
  if (as === "pdf") {
    const { openPdf } = await import("./pdf");
    let total = 0;
    const opened = await openPdf(bytes, $("view-body"), (page) => ($("view-page").textContent = `${page} / ${total}`));
    // Closed, or another file opened, while this one loaded.
    if (showing !== file.path) {
      opened.close();
      return document.createDocumentFragment();
    }
    pdf = opened;
    total = opened.pages;
    pdfTools(true);
    $("view-page").textContent = `1 / ${total}`;
    return opened.node;
  }
  if (as === "image" || as === "audio" || as === "video") {
    const type = extension(file.name) === "svg" ? "image/svg+xml" : "";
    releaseViewerUrl();
    url = URL.createObjectURL(new Blob([bytes], { type }));
    if (as === "image") {
      const img = el("img");
      img.alt = file.name;
      img.src = url;
      return img;
    }
    const media = el(as);
    media.controls = true;
    media.src = url;
    return media;
  }
  const text = new TextDecoder().decode(bytes);
  if (as === "markdown" && text.length <= MOST_MARKDOWN) {
    const node = el("div", "body");
    node.append(markdown(text, (link) => void invoke("chat_open", { url: link }).catch(() => {})));
    return node;
  }
  if (as === "table") {
    const node = el("div", "table");
    const table = el("table");
    const all = rows(text, extension(file.name) === "tsv" ? "\t" : ",");
    for (const [i, row] of all.entries()) {
      const tr = el("tr");
      tr.append(...row.map((value) => el(i === 0 ? "th" : "td", "", value)));
      table.append(tr);
    }
    if (all.length >= MOST_ROWS) node.append(el("p", "note", `The first ${MOST_ROWS} rows. Save the file to see all of them.`));
    node.append(table);
    return node;
  }
  return longText(text);
}

/** Files larger than this get no preview; they still open in the panel. */
const MOST_PREVIEW = 15 * 1024 * 1024;
const PREVIEW_LINES = 14;

async function drawPreview(file: MuseFile, as: How, box: HTMLElement) {
  const bytes = await invoke<ArrayBuffer>("chat_file", { path: file.path });
  if (!box.isConnected) return;
  if (as === "pdf") {
    const { firstPage } = await import("./pdf");
    const { canvas, pages } = await firstPage(bytes, 300);
    box.replaceChildren(canvas, el("span", "preview-more", `${pages} ${pages === 1 ? "page" : "pages"}`));
    return;
  }
  const text = new TextDecoder().decode(bytes.slice(0, 60_000));
  if (as === "markdown") {
    const body = el("div", "body");
    body.append(markdown(text.slice(0, 2_500), () => {}));
    box.replaceChildren(body);
  } else if (as === "table") {
    const table = el("table");
    for (const [i, row] of rows(text, extension(file.name) === "tsv" ? "\t" : ",").slice(0, 7).entries()) {
      const tr = el("tr");
      tr.append(...row.slice(0, 6).map((value) => el(i === 0 ? "th" : "td", "", value)));
      table.append(tr);
    }
    box.replaceChildren(table);
  } else {
    box.replaceChildren(el("pre", "", text.split("\n").slice(0, PREVIEW_LINES).join("\n")));
  }
}

const previews = new IntersectionObserver(
  (entries) => {
    for (const entry of entries) {
      if (!entry.target.isConnected) {
        previews.unobserve(entry.target);
        continue;
      }
      if (!entry.isIntersecting) continue;
      previews.unobserve(entry.target);
      const box = entry.target as HTMLElement & { draw?: () => Promise<void> };
      box.draw?.().catch(() => box.remove());
    }
  },
  { rootMargin: "300px" },
);

export function clearPreviews() {
  previews.disconnect();
}

/** A small look at a document Muse sent, drawn when it scrolls near, or null
    when there is nothing to show (pictures and media show themselves). */
export function preview(file: MuseFile): HTMLElement | null {
  const as = how(file);
  if (!as || as === "outside" || as === "image" || as === "audio" || as === "video") return null;
  if (file.bytes !== null && file.bytes > MOST_PREVIEW) return null;
  const box = el("div", `preview ${as}`) as HTMLElement & { draw?: () => Promise<void> };
  box.append(el("span", "preview-more", "Loading preview…"));
  box.draw = () => drawPreview(file, as, box);
  previews.observe(box);
  return box;
}

type ShownArtifact = {
  artifact: Artifact;
  index: number;
  mode: "preview" | "code";
  liveText: LiveText | null;
  frameEl: LiveFrameEl | null;
  problem: (e: unknown) => void;
  actions?: FrameActions;
};

let shownArtifact: ShownArtifact | null = null;

/** The buttons only an Artifact has. */
function pageTools(on: boolean) {
  for (const id of ["view-mode", "view-copy", "view-full", "view-reload", "view-kind"]) $(id).hidden = !on;
  if (!on) $("view-version").hidden = true;
}

function openPanel() {
  $("viewer").hidden = false;
  document.body.classList.add("viewer-open");
}

function syncVersionSelect(artifact: Artifact, index: number) {
  const versions = $("view-version") as HTMLSelectElement;
  versions.hidden = artifact.versions.length < 2;
  versions.replaceChildren(
    ...artifact.versions.map((_, i) => {
      const option = el("option", "", `v${i + 1}${i === artifact.versions.length - 1 ? " (latest)" : ""}`);
      option.value = String(i);
      option.selected = i === index;
      return option;
    }),
  );
}

function buildingNode(title: string, kind: ArtifactKind): HTMLElement {
  const wrap = el("div", "artifact-building");
  wrap.append(
    el("div", "writing-bar"),
    el("strong", "", title),
    el("span", "faint", `Building ${artifactLabel(kind).toLowerCase()}…`),
  );
  return wrap;
}

function wireArtifactButtons(artifact: Artifact, index: number, problem: (e: unknown) => void) {
  const version = artifact.versions[index];
  const raw = version?.source ?? "";
  const kind = version?.kind ?? artifact.kind;
  const save = $("view-save") as HTMLButtonElement;
  save.hidden = false;
  save.textContent = "Save";
  save.onclick = () =>
    invoke("chat_save_page", { name: artifact.title, html: raw, ext: artifactExt(kind) }).then(
      () => (save.textContent = "Saved to Downloads"),
      problem,
    );
  const copy = $("view-copy") as HTMLButtonElement;
  copy.textContent = "Copy";
  copy.onclick = () =>
    void copyText(raw).then((ok) => {
      copy.textContent = ok ? "Copied" : "Copy failed";
      setTimeout(() => (copy.textContent = "Copy"), 1400);
    }, problem);
}

/** Show an artifact in the split panel beside the chat: live preview or
    syntax-highlighted code, any version, with interactive actions wired. */
export async function viewPage(
  artifact: Artifact,
  index: number,
  problem: (e: unknown) => void,
  mode: "preview" | "code" = "preview",
  actions?: FrameActions,
) {
  before = $("viewer").hidden ? document.activeElement : before;
  clearTextObserver();
  releaseViewerUrl();
  pdf?.close();
  pdf = null;
  pdfTools(false);
  pageTools(true);
  const safeIndex = Math.max(0, Math.min(index, artifact.versions.length - 1));
  const version = artifact.versions[safeIndex];
  const raw = version?.source ?? "";
  const kind = version?.kind ?? artifact.kind;
  const complete = version?.complete ?? true;
  const key = `artifact:${artifact.title}:${safeIndex}:${mode}`;
  showing = key;
  $("view-name").textContent = artifact.title;
  const kindBadge = $("view-kind");
  kindBadge.textContent = complete ? artifactLabel(kind) : "Building…";
  kindBadge.classList.toggle("streaming", !complete);
  kindBadge.hidden = false;
  syncVersionSelect(artifact, safeIndex);
  for (const tab of $("view-mode").querySelectorAll<HTMLButtonElement>("[data-mode]")) {
    tab.setAttribute("aria-selected", String(tab.dataset.mode === mode));
  }
  $("view-open").hidden = true;
  $("view-reload").hidden = mode !== "preview";
  wireArtifactButtons(artifact, safeIndex, problem);
  $("view-body").className = mode === "code" ? "text code" : "page";
  openPanel();

  if (mode === "code") {
    shownArtifact = { artifact, index: safeIndex, mode, liveText: null, frameEl: null, problem, actions };
    $("view-body").replaceChildren(codeView(raw, kind));
    onChange?.(artifact.title);
    return;
  }

  // Wrapped SVG / Mermaid artifacts wait until closed so they render cleanly once.
  if (!complete && kind !== "html") {
    shownArtifact = { artifact, index: safeIndex, mode, liveText: null, frameEl: null, problem, actions };
    $("view-body").replaceChildren(buildingNode(artifact.title, kind));
    onChange?.(artifact.title);
    return;
  }

  const doc = artifactDocument(raw, kind, artifact.title);
  const liveText = new LiveText(doc, complete);
  const frameEl = liveFrame({
    feed: liveText.feed,
    page: true,
    fill: true,
    label: artifact.title,
    actions,
  });
  shownArtifact = { artifact, index: safeIndex, mode, liveText, frameEl, problem, actions };
  $("view-body").replaceChildren(frameEl);
  onChange?.(artifact.title);
}

/** An artifact on screen received more streamed text or a brand new version:
    stream smoothly into the existing iframe when possible without reloading. */
export function pageUpdated(artifact: Artifact, problem: (e: unknown) => void, actions?: FrameActions) {
  if (!shownArtifact || shownArtifact.artifact.title !== artifact.title) return;
  const prevLen = shownArtifact.artifact.versions.length;
  const nextLen = artifact.versions.length;
  const onLatest = shownArtifact.index === prevLen - 1;
  shownArtifact.artifact = artifact;
  shownArtifact.problem = problem;
  if (actions) shownArtifact.actions = actions;

  // A brand new version arrived while watching latest: switch to it.
  if (nextLen > prevLen && onLatest) {
    void viewPage(artifact, nextLen - 1, problem, shownArtifact.mode, shownArtifact.actions);
    return;
  }

  syncVersionSelect(artifact, shownArtifact.index);
  const version = artifact.versions[shownArtifact.index];
  if (!version) return;

  const kindBadge = $("view-kind");
  kindBadge.textContent = version.complete ? artifactLabel(version.kind) : "Building…";
  kindBadge.classList.toggle("streaming", !version.complete);
  wireArtifactButtons(artifact, shownArtifact.index, problem);

  if (shownArtifact.mode === "code") {
    $("view-body").replaceChildren(codeView(version.source, version.kind));
    return;
  }

  // Stream HTML smoothly into the already-running iframe with ZERO reload.
  if (shownArtifact.liveText && version.kind === "html") {
    shownArtifact.liveText.update(artifactDocument(version.source, version.kind, artifact.title), version.complete);
    return;
  }

  // An SVG or Mermaid artifact just finished streaming: mount its viewer now.
  if (!shownArtifact.liveText && version.complete) {
    const doc = artifactDocument(version.source, version.kind, artifact.title);
    const liveText = new LiveText(doc, true);
    const frameEl = liveFrame({
      feed: liveText.feed,
      page: true,
      fill: true,
      label: artifact.title,
      actions: shownArtifact.actions,
    });
    shownArtifact.liveText = liveText;
    shownArtifact.frameEl = frameEl;
    $("view-body").replaceChildren(frameEl);
  }
}

export const pageShown = () => shownArtifact?.artifact.title ?? null;

$("view-version").addEventListener("change", () => {
  if (shownArtifact) {
    void viewPage(
      shownArtifact.artifact,
      Number(($("view-version") as HTMLSelectElement).value),
      shownArtifact.problem,
      shownArtifact.mode,
      shownArtifact.actions,
    );
  }
});
for (const tab of $("view-mode").querySelectorAll<HTMLButtonElement>("[data-mode]")) {
  tab.addEventListener("click", () => {
    if (shownArtifact) {
      void viewPage(
        shownArtifact.artifact,
        shownArtifact.index,
        shownArtifact.problem,
        tab.dataset.mode as "preview" | "code",
        shownArtifact.actions,
      );
    }
  });
}
$("view-reload").addEventListener("click", (event) => {
  if (!event.isTrusted || !shownArtifact) return;
  if (shownArtifact.frameEl?.reload) shownArtifact.frameEl.reload();
  else void viewPage(shownArtifact.artifact, shownArtifact.index, shownArtifact.problem, "preview", shownArtifact.actions);
});
$("view-full").addEventListener("click", () => document.body.classList.toggle("viewer-full"));

export async function view(file: MuseFile, problem: (e: unknown) => void, actions?: FrameActions) {
  const as = how(file);
  if (as === null) return problem("This kind of file can only be saved.");
  if (as === "outside") return invoke("chat_open_file", { path: file.path }).catch(problem);
  before = $("viewer").hidden ? document.activeElement : before;
  clearTextObserver();
  releaseViewerUrl();
  pageTools(false);
  shownArtifact = null;
  onChange?.(null);
  pdf?.close();
  pdf = null;
  pdfTools(false);
  showing = file.path;
  $("view-name").textContent = file.name;
  const save = $("view-save") as HTMLButtonElement;
  const isDirectUrl = file.path.startsWith("https://") || file.path.startsWith("http://") || file.path.startsWith("data:");
  save.hidden = isDirectUrl && !file.path.startsWith("data:");
  save.textContent = "Save";
  save.onclick = () => {
    if (file.path.startsWith("data:")) {
      const a = document.createElement("a");
      a.href = file.path;
      a.download = file.name || "image.png";
      a.click();
      save.textContent = "Saved";
      return;
    }
    invoke("chat_save", { path: file.path }).then(() => (save.textContent = "Saved to Downloads"), problem);
  };
  // Another program, for printing or for what this page cannot show.
  const outside = $("view-open") as HTMLButtonElement;
  outside.hidden = as !== "pdf";
  outside.onclick = (event) => {
    if (event.isTrusted) invoke("chat_open_file", { path: file.path }).catch(problem);
  };
  $("view-body").className = as;
  $("view-body").replaceChildren(el("p", "note", "Opening…"));
  openPanel();
  $("view-body").focus();
  try {
    const node = await draw(file, as, actions);
    if (showing === file.path) $("view-body").replaceChildren(node);
  } catch (e) {
    if (showing === file.path) $("view-body").replaceChildren(el("p", "note", `Could not open this file: ${e}`));
  }
}

$("view-close").addEventListener("click", () => closeViewer(true));
$("view-in").addEventListener("click", () => pdf?.zoom(1.2));
$("view-out").addEventListener("click", () => pdf?.zoom(1 / 1.2));
window.addEventListener("keydown", (event) => {
  if (event.key === "Escape") closeViewer(true);
});

// The wheel must scroll this panel even over a PDF page, whose text layer
// swallows the native scroll in this webview. Nested scrollers (code
// blocks, tables) keep their own wheel until they reach their end.
$("view-body").addEventListener(
  "wheel",
  (event) => {
    const body = $("view-body");
    const nested = (event.target as HTMLElement).closest?.("pre, .table") as HTMLElement | null;
    if (nested && nested !== body) {
      const down = event.deltaY > 0 && nested.scrollTop + nested.clientHeight < nested.scrollHeight - 1;
      const up = event.deltaY < 0 && nested.scrollTop > 0;
      const right = event.deltaX > 0 && nested.scrollLeft + nested.clientWidth < nested.scrollWidth - 1;
      const left = event.deltaX < 0 && nested.scrollLeft > 0;
      if (down || up || right || left) return;
    }
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? body.clientHeight : 1;
    body.scrollTop += event.deltaY * unit;
    body.scrollLeft += event.deltaX * unit;
    event.preventDefault();
  },
  { passive: false },
);

// Drag the panel's left edge to make it wider or narrower. The width is
// remembered; double-clicking the edge resets it.
const WIDTH_KEY = "muse-viewer-width";
const savedWidth = Number(localStorage.getItem(WIDTH_KEY));
if (savedWidth >= 360) document.body.style.setProperty("--viewer-width", `${savedWidth}px`);
$("view-drag").addEventListener("pointerdown", (event) => {
  const handle = $("view-drag");
  handle.setPointerCapture(event.pointerId);
  document.body.classList.add("viewer-dragging");
  const move = (e: PointerEvent) => {
    const width = Math.min(window.innerWidth * 0.97, Math.max(360, window.innerWidth - e.clientX));
    document.body.style.setProperty("--viewer-width", `${Math.round(width)}px`);
  };
  const up = () => {
    handle.removeEventListener("pointermove", move);
    handle.removeEventListener("pointerup", up);
    handle.removeEventListener("pointercancel", up);
    document.body.classList.remove("viewer-dragging");
    const width = $("viewer").getBoundingClientRect().width;
    localStorage.setItem(WIDTH_KEY, String(Math.round(width)));
    // A PDF page is drawn to the panel's width, so redraw it at the new one.
    pdf?.refit();
  };
  handle.addEventListener("pointermove", move);
  handle.addEventListener("pointerup", up);
  handle.addEventListener("pointercancel", up);
});
$("view-drag").addEventListener("dblclick", () => {
  document.body.style.removeProperty("--viewer-width");
  localStorage.removeItem(WIDTH_KEY);
  requestAnimationFrame(() => pdf?.refit());
});
