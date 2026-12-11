// Looking at a file Muse made, without leaving the chat. Documents this page
// cannot draw (Office and the like) open in the computer's own program.
import { invoke } from "@tauri-apps/api/core";
import { copyText, el, markdown } from "./markdown";
import type { Pdf } from "./pdf";

export type MuseFile = { path: string; kind: "image" | "audio" | "video" | "file"; name: string; bytes: number | null };

const TEXT = new Set(
  "txt log json yaml yml toml xml ini cfg conf env py js mjs ts tsx jsx rs sh bash zsh fish css scss c h cpp hpp java kt go rb php sql swift lua r pl diff patch tex srt vtt".split(" "),
);
const OUTSIDE = new Set("rtf epub doc docx xls xlsx ppt pptx odt ods odp".split(" "));
const IMAGE = new Set("png jpg jpeg gif webp bmp svg avif".split(" "));
const AUDIO = new Set("mp3 wav ogg flac m4a opus".split(" "));
const VIDEO = new Set("mp4 webm mov mkv".split(" "));
/** More than this is cut, so a huge file cannot freeze the page. */
const MOST_TEXT = 400_000;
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

const COPY_IMAGE: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
};

const $ = (id: string) => document.getElementById(id)!;
let showing: string | null = null;
let url: string | null = null;
let before: Element | null = null;
let pdf: Pdf | null = null;
let currentPage = 1;
let copyHandler: (() => Promise<boolean>) | null = null;
let copyLabel = "Copy";
let rawState: { text: string; raw: boolean } | null = null;

/** The buttons only a PDF has. */
function pdfTools(on: boolean) {
  for (const id of ["view-prev", "view-page", "view-next", "view-out", "view-fit", "view-in"]) $(id).hidden = !on;
  $("view-page").textContent = "";
  currentPage = 1;
}

function setCopy(label: string, handler: (() => Promise<boolean>) | null) {
  const btn = $("view-copy") as HTMLButtonElement;
  copyHandler = handler;
  copyLabel = label;
  btn.textContent = label;
  btn.hidden = handler === null;
  btn.disabled = false;
}

function renderMarkdownBody(text: string, raw: boolean): HTMLElement {
  if (raw) {
    return el("pre", "raw-md", text);
  }
  const body = el("div", "body");
  body.append(markdown(text, (link) => void invoke("chat_open", { url: link }).catch(() => {})));
  return body;
}

function setMarkdownTools(text: string | null) {
  const rawBtn = $("view-raw") as HTMLButtonElement;
  if (text === null) {
    rawState = null;
    rawBtn.hidden = true;
    return;
  }
  rawState = { text, raw: false };
  rawBtn.hidden = false;
  rawBtn.textContent = "Raw";
  rawBtn.setAttribute("aria-pressed", "false");
}

export function closeViewer() {
  if ($("viewer").hidden) return;
  $("viewer").hidden = true;
  $("view-body").replaceChildren();
  if (url) URL.revokeObjectURL(url);
  url = null;
  showing = null;
  pdf?.close();
  pdf = null;
  setCopy("Copy", null);
  setMarkdownTools(null);
  if (before instanceof HTMLElement) before.focus();
}

async function draw(file: MuseFile, as: Exclude<How, "outside" | null>): Promise<Node> {
  const bytes = await invoke<ArrayBuffer>("chat_file", { path: file.path });
  if (as === "pdf") {
    const { openPdf } = await import("./pdf");
    let total = 0;
    const opened = await openPdf(bytes, $("view-body"), (page) => {
      currentPage = page;
      $("view-page").textContent = `${page} / ${total}`;
    });
    // Closed, or another file opened, while this one loaded.
    if (showing !== file.path) {
      opened.close();
      return document.createDocumentFragment();
    }
    pdf = opened;
    total = opened.pages;
    pdfTools(true);
    $("view-page").textContent = `1 / ${total}`;
    setCopy("Copy text", async () => {
      const text = await opened.extractText();
      return text ? copyText(text) : false;
    });
    return opened.node;
  }
  if (as === "image" || as === "audio" || as === "video") {
    const type = extension(file.name) === "svg" ? "image/svg+xml" : "";
    url = URL.createObjectURL(new Blob([bytes], { type }));
    if (as === "image") {
      const img = el("img");
      img.alt = file.name;
      img.src = url;
      const mime = COPY_IMAGE[extension(file.name)];
      if (mime) {
        setCopy("Copy", async () => {
          try {
            await navigator.clipboard.write([new ClipboardItem({ [mime]: new Blob([bytes], { type: mime }) })]);
            return true;
          } catch {
            return false;
          }
        });
      }
      return img;
    }
    const media = el(as);
    media.controls = true;
    media.src = url;
    return media;
  }
  const fullText = new TextDecoder().decode(bytes);
  const cut = fullText.length > MOST_TEXT;
  const text = cut ? fullText.slice(0, MOST_TEXT) : fullText;
  setCopy("Copy", () => copyText(fullText));
  let node: HTMLElement;
  if (as === "page") {
    // No scripts, no forms, no navigation: a picture made of HTML.
    const frame = el("iframe");
    frame.setAttribute("sandbox", "");
    frame.title = file.name;
    frame.srcdoc = text;
    node = frame;
  } else if (as === "markdown") {
    setMarkdownTools(text);
    node = renderMarkdownBody(text, false);
  } else if (as === "table") {
    node = el("div", "table");
    const table = el("table");
    for (const [i, row] of rows(text, extension(file.name) === "tsv" ? "\t" : ",").entries()) {
      const tr = el("tr");
      tr.append(...row.map((value) => el(i === 0 ? "th" : "td", "", value)));
      table.append(tr);
    }
    node.append(table);
  } else {
    node = el("pre", "", text);
  }
  if (!cut) return node;
  const both = document.createDocumentFragment();
  both.append(el("p", "note", "Only the beginning is shown. Save the file to read all of it."), node);
  return both;
}

/** Open a markdown string (such as a Muse reply) in the side-pane viewer. */
export function viewMarkdown(title: string, text: string) {
  before = $("viewer").hidden ? document.activeElement : before;
  pdf?.close();
  pdf = null;
  pdfTools(false);
  if (url) URL.revokeObjectURL(url);
  url = null;
  showing = `reply:${title}`;
  $("view-name").textContent = title;
  $("view-open").hidden = true;
  const save = $("view-save") as HTMLButtonElement;
  save.textContent = "Save .md";
  save.onclick = () => {
    const blobUrl = URL.createObjectURL(new Blob([text], { type: "text/markdown;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = blobUrl;
    a.download = `${title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "reply"}.md`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(blobUrl), 1000);
    save.textContent = "Saved";
    setTimeout(() => (save.textContent = "Save .md"), 1500);
  };
  setMarkdownTools(text);
  setCopy("Copy", () => copyText(text));
  $("view-body").className = "markdown";
  $("view-body").replaceChildren(renderMarkdownBody(text, false));
  $("viewer").hidden = false;
  $("view-close").focus();
}

/** Show a file, or hand it to the program that can. */
export async function view(file: MuseFile, problem: (e: unknown) => void) {
  const as = how(file);
  if (as === null) return problem("This kind of file can only be saved.");
  if (as === "outside") return invoke("chat_open_file", { path: file.path }).catch(problem);
  before = $("viewer").hidden ? document.activeElement : before;
  pdf?.close();
  pdf = null;
  pdfTools(false);
  setCopy("Copy", null);
  setMarkdownTools(null);
  showing = file.path;
  $("view-name").textContent = file.name;
  const save = $("view-save") as HTMLButtonElement;
  save.textContent = "Save";
  save.onclick = () =>
    invoke("chat_save", { path: file.path }).then(() => (save.textContent = "Saved to Downloads"), problem);
  // Another program, for printing or for what this page cannot show.
  const outside = $("view-open") as HTMLButtonElement;
  outside.hidden = as === "page";
  outside.onclick = (event) => {
    if (event.isTrusted) invoke("chat_open_file", { path: file.path }).catch(problem);
  };
  $("view-body").className = as;
  $("view-body").replaceChildren(el("p", "note", "Opening…"));
  $("viewer").hidden = false;
  $("view-close").focus();
  try {
    const node = await draw(file, as);
    if (showing === file.path) $("view-body").replaceChildren(node);
  } catch (e) {
    if (showing === file.path) $("view-body").replaceChildren(el("p", "note", `Could not open this file: ${e}`));
  }
}

$("view-close").addEventListener("click", closeViewer);
$("view-prev").addEventListener("click", () => pdf?.goTo(Math.max(1, currentPage - 1)));
$("view-next").addEventListener("click", () => pdf?.goTo(Math.min(pdf.pages, currentPage + 1)));
$("view-in").addEventListener("click", () => pdf?.zoom(1.2));
$("view-out").addEventListener("click", () => pdf?.zoom(1 / 1.2));
$("view-fit").addEventListener("click", () => pdf?.fit());
$("view-wide").addEventListener("click", () => {
  const wide = $("viewer").classList.toggle("wide");
  const btn = $("view-wide") as HTMLButtonElement;
  btn.textContent = wide ? "Narrow" : "Wide";
  btn.setAttribute("aria-pressed", String(wide));
  if (pdf) requestAnimationFrame(() => pdf?.fit());
});
$("view-raw").addEventListener("click", () => {
  if (!rawState) return;
  rawState.raw = !rawState.raw;
  const btn = $("view-raw") as HTMLButtonElement;
  btn.textContent = rawState.raw ? "Preview" : "Raw";
  btn.setAttribute("aria-pressed", String(rawState.raw));
  $("view-body").replaceChildren(renderMarkdownBody(rawState.text, rawState.raw));
});
$("view-copy").addEventListener("click", async () => {
  if (!copyHandler) return;
  const btn = $("view-copy") as HTMLButtonElement;
  btn.disabled = true;
  if (pdf) btn.textContent = "Copying…";
  try {
    const ok = await copyHandler();
    btn.textContent = ok ? "Copied" : "Copy failed";
  } catch {
    btn.textContent = "Copy failed";
  }
  setTimeout(() => {
    btn.textContent = copyLabel;
    btn.disabled = false;
  }, 1500);
});
window.addEventListener("keydown", (event) => {
  if (event.key === "Escape") closeViewer();
});
