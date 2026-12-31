// Rust sends full snapshots for navigation and history changes, and only
// the mutable end of the conversation while a reply streams.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "../fonts";
import { gemFor, hueFor, STORAGE_ACCOUNTS } from "../storage";
import type { Account, Approval as LocalQuestion, ViewMemorySync } from "../types";
import { memoryBannerText, memoryFailureKey, shouldShowMemoryBanner } from "../memoryStatus";
import { initTheme } from "../theme";
import { ALLOW, ALWAYS, answerKey, DENY, expiry, inView, KEYS, READ_MS, SESSION } from "../approval";
import { createAttachments, size, type Attachment } from "./attach";
import { createChats, type ChatTab } from "./chats";
import { copyButton, copyText, el, highlight, linksIn, markdown, setRunner } from "./markdown";
import { streamMessages, textDelta } from "./stream";
import { checklistView, classifyImageSource, imageCaption, parseChecklist } from "./checklist";
import { createMentions, type Mention } from "./mention";
import { createPicker } from "./picker";
import { drawActivity, resetActivity, startClock } from "./activity";
import { addTask, separateAnswers, tasks, type TaskUpdate } from "./taskTimeline";
import { idleWork, onEvent, onTick, statusLine, type WorkState } from "./working";
import { canRun, run } from "./run";
import { fileFeed, type FrameActions, framesIn, isSubmit, type Keep, type LiveFrameEl, LiveText, liveFrame, tidyFrames, usesNetwork } from "./sandbox";
import type { Step } from "./steps";
import { startTrailClock, trailView } from "./trail";
import { plan } from "./turns";
import { createPages } from "./pages";
import { createVoiceUI, type VoicePhase } from "./voice";
import { createUndoStack, undoKey } from "../undoStack";
import { askCard } from "./askcard";
import { askView, parseAsk } from "./ask";
import {
  artifactCodeLang,
  artifactDocument,
  artifactExt,
  artifactKind,
  artifactLabel,
  artifactTitle,
  collectArtifacts,
  type Artifact,
  type ArtifactKind,
  writing,
} from "./page";
import { clearPreviews, closeViewer } from "./viewer";
import { extension, how, preview, view as viewFile, type MuseFile } from "./viewer";
import "./chat.css";

initTheme();

type Card = { id: string | null; kind: string; title: string; subtitle: string | null; url: string | null; status: string | null };
type Message = {
  task_updates?: TaskUpdate[];
  seq: number;
  id: string;
  role: "user" | "assistant";
  text: string;
  at_ms: number;
  done: boolean;
  push: boolean;
  reply_to: string | null;
  files: MuseFile[];
  choices: { options: string[]; selected: string | null }[];
  card: Card | null;
  voices: string[];
  html: string | null;
  widget_id: string | null;
  widget_state: unknown;
  widget_version: number | null;
  /** Skills and tools asked for with this message. */
  uses: string[];
  /** The app's answer to a tool request. */
  tool_result: string | null;
};
type Source = { id: string; label: string };
type Decision = { kind: string; label: string; scope: string | null };
type Approval = { id: string; title: string; summary: string; details: [string, string][]; options: Decision[]; target: string | null; expires_at_ms: number | null };
type ApprovalMode = "ask" | "routine" | "all";
type View = {
  prefix?: [number, number, string];
  session: string | null;
  messages: Message[];
  approvals: Approval[];
  approval_mode: ApprovalMode;
  work_mode: boolean;
  app_tools?: boolean;
  connection: "connecting" | "online" | "offline" | "expired" | "signed_out";
  error: string | null;
  name: string | null;
  avatar: string | null;
  working: boolean;
  /** Unified phase from Rust; the working bar renders this only. */
  phase?: "idle" | "working" | "waiting" | "reconnecting" | "error";
  working_since_ms?: number | null;
  more: boolean;
  status?: { text: string; emoji: string | null } | null;
  activity?: Step[];
  local?: LocalQuestion[];
  /** Every chat open in this account, for the tab strip. */
  tabs?: ChatTab[];
  /** This chat is temporary: nothing kept, deleted when closed. */
  temporary?: boolean;
  /** Curated one-time Muse memory sync state for this account. */
  memory_sync?: ViewMemorySync;
};
type CallView = {
  account: string;
  muse: string;
  phase: "idle" | "connecting" | "active" | "ending" | "error";
  muted: boolean;
  since_ms: number | null;
  speaking: boolean;
  error: string | null;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const scroller = $("scroll");
const log = $("log");
const box = $<HTMLTextAreaElement>("box");
const quote = $("quote");
const modeButton = $<HTMLButtonElement>("mode-button");
const modeLabel = $<HTMLSpanElement>("mode-label");
const modeMenu = $<HTMLDivElement>("mode-menu");
let changingWork: Promise<void> | null = null;
let changingApproval: Promise<void> | null = null;

// Only this webview's events and account (the module that names it would
// triple the page).
const { label } = (window as unknown as { __TAURI_INTERNALS__: { metadata: { currentWebview: { label: string } } } })
  .__TAURI_INTERNALS__.metadata.currentWebview;

let view: View | null = null;
/** Working-bar state: elapsed time + stall watchdog (working.ts). */
let work: WorkState = idleWork(Date.now());
/** When the user pressed Stop. For a moment after, state that was already
    on its way here (from before Stop) must not bring the status back. */
let stoppedAt = 0;
const STOP_HOLD_MS = 1500;
const holding = () => Date.now() - stoppedAt < STOP_HOLD_MS;
setInterval(() => {
  if (work.since === null) return;
  const prevReconnecting = work.reconnecting;
  const tick = onTick(work, Date.now());
  work = tick.state;
  if (work.reconnecting !== prevReconnecting && !document.hidden) render();
  // Silent stream while working: resync on our own instead of hanging
  // until the user asks "done?". join() re-subscribes and re-reads state.
  if (tick.resync) void join().catch(() => {});
}, 1000);

/** Muse is running something the user can stop: from Rust's unified phase,
    working flag, running steps, plus a message still on its way. */
function busyNow(v: View): boolean {
  if (holding()) return false;
  return (
    !!v.working ||
    v.phase === "working" ||
    v.phase === "waiting" ||
    !!v.activity?.some((s) => s.state === "running") ||
    pending.some((p) => !p.stopped)
  );
}
/** The name the user gave this account. */
let account = "";
/** The other account's name, when there is exactly one other. */
function otherMuse(): string | null {
  try {
    const all = JSON.parse(localStorage.getItem(STORAGE_ACCOUNTS) ?? "[]") as Account[];
    const others = all.filter((a) => a.id !== label.replace(/^muse-/, ""));
    return others.length === 1 ? others[0].label : null;
  } catch {
    return null;
  }
}
const museName = () => view?.name || account || "Muse";

/** Take this account's colour, gem and name from the interface's account list. */
function identify() {
  let accounts: Account[] = [];
  try {
    accounts = JSON.parse(localStorage.getItem(STORAGE_ACCOUNTS) ?? "[]") as Account[];
  } catch {
    // Keep the neutral colour.
  }
  const id = label.replace(/^muse-/, "");
  const mine = accounts.find((a) => a.id === id);
  if (mine) {
    account = mine.label;
    document.documentElement.style.setProperty("--hue", hueFor(accounts, id));
    document.documentElement.style.setProperty("--gem", gemFor(hueFor(accounts, id)));
  }
  name();
}

function name() {
  const muse = museName();
  $("muse").textContent = muse;
  $("account").textContent = account && account.toLowerCase() !== muse.toLowerCase() ? account : "";
  for (const mark of document.querySelectorAll<HTMLElement>(".mark")) {
    if (portrait) {
      const shown = mark.querySelector("img");
      if (shown?.src !== portrait) {
        const img = el("img");
        img.alt = "";
        img.src = portrait;
        mark.replaceChildren(img);
      }
    } else mark.replaceChildren();
  }
  box.placeholder = `Message ${muse}`;
  box.setAttribute("aria-label", `Message ${muse}`);
}
/** The Muse's picture, once fetched. */
let portrait: string | null = null;
let portraitOf: string | null = null;

function fetchPortrait(revision: string | null) {
  if (revision === portraitOf) return;
  portraitOf = revision;
  const use = (next: string | null) => {
    if (portrait) URL.revokeObjectURL(portrait);
    portrait = next;
    name();
  };
  if (revision === null) return use(null);
  invoke<ArrayBuffer>("muse_avatar").then(
    (bytes) => use(URL.createObjectURL(new Blob([bytes]))),
    () => (portraitOf = null),
  );
}

let replyTo: Message | null = null;
/** Words selected in a reply, quoted into the next message. */
let quoted = "";
/** Sent but not yet in the history. */
type Pending = { text: string; after: number; files: Attachment[]; uses: string[]; stopped?: boolean; sent?: boolean };
let pending: Pending[] = [];
const messageTime = new Intl.DateTimeFormat([], { hour: "2-digit", minute: "2-digit" });
const drawn = new Map<string, { message: Message; answer: string | null; node: HTMLElement }>();
const files = new Map<string, Promise<string>>();
const normId = (id: string) => id.replace(/^assistant-msg-/, "");
const msgKey = (m: Message) => (m.id ? `id:${normId(m.id)}` : `seq:${m.seq}`);
/** Reading the newest messages, so stay there as pictures arrive. */
let stuck = true;
scroller.addEventListener(
  "scroll",
  () => {
    const below = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    stuck = below < 80;
    const jump = $("jump");
    if (jump.hidden !== (below < 500)) jump.hidden = below < 500;
  },
  { passive: true },
);

// A question or a longer draft takes room from the messages, and fonts arrive
// late: the newest one stays in sight.
const stay = () => {
  if (stuck) scroller.scrollTop = scroller.scrollHeight;
};
// Follow growth after layout, once per frame even when several pictures load.
const follow = new ResizeObserver(stay);
follow.observe(scroller);
follow.observe(log);
void document.fonts.ready.then(stay);

function problem(text: unknown) {
  const node = $("problem");
  node.classList.remove("info");
  node.textContent = text ? String(text) : "";
  node.hidden = !text;
}
/** A plain answer in the same place, not an error. */
function notice(text: string) {
  problem(text);
  $("problem").classList.add("info");
}

const open = (url: string) => {
  if (!url.startsWith("sandbox://")) return void invoke("chat_open", { url }).catch(problem);
  const name = decodeURIComponent(url.split(/[?#]/)[0].split("/").pop() || "file");
  const file: MuseFile = { path: url, kind: "file", name, bytes: null };
  if (how(file) === null) return void invoke("chat_save", { path: url }).catch(problem);
  void viewFile(file, problem, frameActions(null));
};

function frameActions(message: Message | null): FrameActions {
  return {
    prompt: (text) => {
      void send(text, message?.id || null);
      notice("Sent to Muse.");
    },
    copy: (text) => {
      void copyText(text).then((ok) => notice(ok ? "Copied." : "Copy failed."));
    },
    download: (filename, content) => {
      const dot = filename.lastIndexOf(".");
      const ext = dot > 0 ? filename.slice(dot + 1) : "txt";
      void invoke("chat_save_page", { name: filename, html: content, ext }).then(() => notice("Saved to Downloads."), problem);
    },
    toast: (text) => notice(text),
  };
}

async function send(
  text: string,
  inReplyTo: string | null,
  attached: Attachment[] = [],
  mentions: Mention[] = [],
): Promise<boolean> {
  const session = view?.session ?? null;
  const entry: Pending = {
    text,
    after: view?.messages[view.messages.length - 1]?.seq ?? 0,
    files: attached,
    uses: mentions.map((m) => m.title),
  };
  pending.push(entry);
  stoppedAt = 0;
  problem(null);
  render(true);
  try {
    if (changingWork || changingApproval) {
      await Promise.all([changingWork, changingApproval]);
      if (view?.session !== session) throw new Error("The active chat changed before the message was sent.");
    }
    await invoke("send_message", {
      message: text,
      inReplyTo,
      files: attached.map(({ name, mime, data }) => ({ name, mime, data })),
      mentions,
    });
    entry.sent = true;
    const status = pendingNodes.get(entry)?.querySelector('[role="status"]');
    if (status) status.textContent = "Sent · waiting for chat sync";
    return true;
  } catch (e) {
    pending = pending.filter((p) => p !== entry);
    problem(e);
    render();
    return false;
  }
}

/** Saved widget state, per chat: widget -> state. Read once per chat. */
const widgetStates = new Map<string, Promise<Record<string, unknown>>>();
const stateTimers = new Map<string, ReturnType<typeof setTimeout>>();
const safeName = (text: string) => text.replace(/[^A-Za-z0-9._:-]/g, "_").slice(0, 120) || "_";

/** Submissions already sent to Muse, so a re-render never re-sends one. */
const widgetSent = new Set<string>();

/** The value a submitted widget carries, in plain words for Muse. */
function widgetValue(state: unknown): string {
  if (state && typeof state === "object") {
    const o = state as Record<string, unknown>;
    for (const key of ["value", "input", "answer", "text", "choice", "selected"]) {
      if (typeof o[key] === "string" && o[key]) return o[key] as string;
      if (typeof o[key] === "number") return String(o[key]);
    }
  }
  return JSON.stringify(state);
}

/** Where the widget `slot` of `message` keeps its state (window.hatchWidget).
    Saved on this computer AND, for backend widgets, in the durable store
    the agent reads. A submit (hatchWidget.submit, or sent:true) also
    sends the input to Muse automatically — the user never has to type
    "read it". Debounced and deduped per widget + value. */
function keepFor(message: Message, slot: string): Keep {
  const scope = safeName(view?.session ?? "main").slice(0, 80);
  const widget = `${safeName(normId(message.id) || String(message.seq))}#${slot}`;
  const backendId = slot === "html" ? message.widget_id : null;
  const all = () => {
    let saved = widgetStates.get(scope);
    if (!saved) {
      saved = invoke<Record<string, { data: { v?: unknown } }>>("widget_state_load", { scope }).then(
        (rows) => Object.fromEntries(Object.entries(rows ?? {}).map(([key, row]) => [key, row.data?.v ?? null])),
        () => ({}),
      );
      widgetStates.set(scope, saved);
    }
    return saved;
  };
  let loadedJson: string | null = null;
  let backendVersion = message.widget_version ?? 0;
  return {
    load: () =>
      all().then((states) => {
        const found = states[widget] ?? (backendId ? (message.widget_state ?? null) : null);
        loadedJson = JSON.stringify(found ?? null);
        return found;
      }),
    save: (state, submitFlag = false) => {
      void all().then((states) => (states[widget] = state));
      // A submit notifies the agent: backend widgets use structured widget_ref,
      // while fenced markdown widgets/artifacts send a clean message reply.
      let submit = isSubmit(state, submitFlag);
      if (submit && !submitFlag && loadedJson !== null && JSON.stringify(state) === loadedJson) submit = false;
      if (submit) {
        const dedupe = `${backendId ?? widget}|${widgetValue(state)}`;
        if (widgetSent.has(dedupe)) submit = false;
        else widgetSent.add(dedupe);
      }
      const key = `${scope}|${widget}`;
      clearTimeout(stateTimers.get(key));
      stateTimers.set(
        key,
        setTimeout(() => {
          stateTimers.delete(key);
          invoke("widget_state_save", { scope, widget, data: JSON.stringify({ v: state }) }).catch(problem);
          if (backendId) {
            invoke<{ version: number }>("widget_state_backend", {
              widgetId: backendId,
              state,
              baseVersion: backendVersion,
              submit,
              inReplyTo: message.id || null,
            }).then(
              (reply) => {
                backendVersion = reply.version;
                if (submit) notice(`Widget input sent: ${widgetValue(state)}`);
              },
              (e) => problem(`Widget input could not be saved: ${String(e)}`),
            );
          } else if (submit) {
            const summary = widgetValue(state);
            void send(`Submitted from widget: ${summary}`, message.id || null);
            notice(`Sent to Muse: ${summary.slice(0, 80)}`);
          }
        }, submit ? 0 : 500),
      );
    },
  };
}

/** Something in the chat grew or shrank: stay at the newest message, or at
    what is being read when the change was above it. */
const keepScrolled = (by = 0, where?: HTMLElement) => {
  if (stuck) scroller.scrollTop = scroller.scrollHeight;
  else if (by && where && !CSS.supports("overflow-anchor", "auto") && where.getBoundingClientRect().top < scroller.getBoundingClientRect().top) scroller.scrollTop += by;
};
framesIn(scroller);
setRunner({ can: canRun, run: (code, language) => run(code, language, keepScrolled) });

const isDirectMedia = (path: string) =>
  path.startsWith("https://") || path.startsWith("http://") || path.startsWith("data:image/");

/** A file's bytes as an object URL (or direct URL), fetched once. */
function load(path: string): Promise<string> {
  if (isDirectMedia(path)) return Promise.resolve(path);
  let url = files.get(path);
  if (!url) {
    url = invoke<ArrayBuffer>("chat_file", { path }).then((bytes) => {
      const type = /\.svg$/i.test(path) ? "image/svg+xml" : "";
      return URL.createObjectURL(new Blob([bytes], { type }));
    });
    url.catch(() => { if (files.get(path) === url) files.delete(path); });
    files.set(path, url);
  }
  return url;
}

function releaseMedia(path: string) {
  const url = files.get(path);
  files.delete(path);
  void url?.then(u => URL.revokeObjectURL(u), () => {});
}

function clearMedia() {
  for (const path of files.keys()) releaseMedia(path);
  visibleImages.clear();
}

// Reserve the measured size when releasing distant bitmaps. Multiple copies
// of an image share one URL until the last one leaves the preload area.
const visibleImages = new Map<HTMLImageElement, string>();
function releaseImage(img: HTMLImageElement) {
  const path = visibleImages.get(img);
  if (!path) return;
  visibleImages.delete(img);
  if (img.isConnected && img.naturalWidth) {
    img.style.width = img.width + "px";
    img.style.aspectRatio = img.naturalWidth + " / " + img.naturalHeight;
  }
  img.removeAttribute("src");
  if (![...visibleImages.values()].includes(path)) releaseMedia(path);
}

const nearby = new IntersectionObserver(entries => {
  for (const entry of entries) {
    const img = entry.target as HTMLImageElement;
    const path = img.dataset.path;
    if (!path) continue;
    if (!entry.isIntersecting || !img.isConnected) {
      releaseImage(img);
      if (!img.isConnected) nearby.unobserve(img);
      continue;
    }
    visibleImages.set(img, path);
    const pending = load(path);
    const current = () => img.isConnected && visibleImages.has(img) &&
      (isDirectMedia(path) || files.get(path) === pending);
    pending.then(url => {
      if (current() && img.src !== url) img.src = url;
    }, () => {
      if (img.isConnected && visibleImages.has(img) && !files.has(path)) {
        visibleImages.delete(img);
        nearby.unobserve(img);
        img.replaceWith(el("span", "missing", "Image unavailable"));
      }
    });
  }
}, { root: scroller, rootMargin: "1200px 0px" });

/** File kinds whose contents copy to the clipboard as text or an image. */
const COPY_IMAGE: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
};

function copyable(file: MuseFile): boolean {
  if (isDirectMedia(file.path)) return false;
  const kind = how(file);
  if (kind === "markdown" || kind === "table" || kind === "text" || kind === "page") return true;
  return kind === "image" && extension(file.name) in COPY_IMAGE;
}

async function copyFile(file: MuseFile): Promise<void> {
  const bytes = await invoke<ArrayBuffer>("chat_file", { path: file.path });
  const mime = COPY_IMAGE[extension(file.name)];
  if (mime) {
    await navigator.clipboard.write([new ClipboardItem({ [mime]: new Blob([bytes], { type: mime }) })]);
  } else {
    const ok = await copyText(new TextDecoder().decode(bytes));
    if (!ok) throw new Error("Copy failed");
  }
}

function replyButton(message: Message, preview: string) {
  const button = el("button", "", "Reply");
  button.type = "button";
  button.addEventListener("click", () => {
    replyTo = message;
    quoted = "";
    quote.querySelector("span")!.textContent = preview;
    quote.hidden = false;
    box.focus();
  });
  return button;
}

function fileView(file: MuseFile, message: Message): HTMLElement {
  const wrap = el("figure", file.kind);
  const save = el("button", "", isDirectMedia(file.path) && !file.path.startsWith("data:") ? "Open" : "Save");
  save.type = "button";
  save.addEventListener("click", () => {
    if (file.path.startsWith("data:")) {
      const a = document.createElement("a");
      a.href = file.path;
      a.download = file.name || "image.png";
      a.click();
      save.textContent = "Saved";
      return;
    }
    if (isDirectMedia(file.path)) {
      open(file.path);
      return;
    }
    save.textContent = "Saving…";
    invoke("chat_save", { path: file.path }).then(
      () => (save.textContent = "Saved to Downloads"),
      (e) => {
        save.textContent = "Save";
        problem(e);
      },
    );
  });
  const caption = el("figcaption");
  if (file.kind === "file") {
    caption.append(el("span", "ext", extension(file.name).slice(0, 4).toUpperCase() || "FILE"));
  }
  if (file.kind !== "image") {
    caption.append(el("span", "name", file.name), el("span", "faint", size(file.bytes)));
  }
  if (how(file) !== null) {
    // Clicking opens a zoom/document overlay inside the chat (never a right sidebar).
    wrap.classList.add("openable");
    wrap.title = file.kind === "image" ? "Click to zoom" : how(file) === "outside" ? `Open ${file.name} in its program` : `Inspect ${file.name}`;
    wrap.addEventListener("click", (event) => {
      if (!event.isTrusted || (event.target as HTMLElement).closest("button, audio, video")) return;
      void viewFile(file, problem, frameActions(null));
    });
  }
  if (copyable(file)) {
    const copy = el("button", "", "Copy");
    copy.type = "button";
    copy.setAttribute("aria-label", `Copy ${file.name}`);
    copy.addEventListener("click", async () => {
      copy.disabled = true;
      try {
        await copyFile(file);
        copy.textContent = "Copied";
        setTimeout(() => {
          copy.textContent = "Copy";
          copy.disabled = false;
        }, 1500);
      } catch (e) {
        copy.disabled = false;
        problem(e);
      }
    });
    caption.append(copy);
  }
  caption.append(save);
  if (file.kind === "image") {
    if (message.id) caption.append(replyButton(message, "Image"));
    const img = el("img");
    img.decoding = "async";
    img.alt = "Attached image";
    img.dataset.path = file.path;
    nearby.observe(img);
    wrap.append(img);
  } else if (file.kind === "audio" || file.kind === "video") {
    const play = el("button", "chip", "Play");
    play.type = "button";
    play.addEventListener("click", () => {
      play.textContent = "Loading…";
      load(file.path).then((url) => {
        const media = el(file.kind as "audio" | "video");
        media.controls = true;
        media.autoplay = true;
        media.src = url;
        play.replaceWith(media);
      }, problem);
    });
    wrap.append(play);
  }
  // An HTML file runs right here, kept alive across message redraws.
  const look = how(file) === "page" ? fileFrameFor(file) : preview(file);
  if (look) wrap.append(look);
  wrap.append(caption);
  return wrap;
}

function cardView(card: Card): HTMLElement {
  const url = card.url || (/^https?:\/\/[^\s]+$/i.test(card.title) ? card.title : null);
  const node = el(url ? "button" : "div", "card");
  const head = el("span", "card-title", card.title);
  node.append(head);
  if (card.subtitle) node.append(el("span", "card-sub", card.subtitle));
  const facts = [card.status].filter((f): f is string => !!f);
  if (facts.length) {
    const meta = el("span", "card-meta");
    meta.append(...facts.map((f) => el("span", "", f)));
    node.append(meta);
  }
  if (!url) return node;
  const row = el("div", "card-link");
  (node as HTMLButtonElement).type = "button";
  node.title = url;
  node.addEventListener("click", () => open(url));
  const copy = copyButton(url, "Copy link");
  copy.title = "Copy link";
  row.append(node, copy);
  return row;
}

function choiceView(message: Message, options: string[], picked: string | null, closed: boolean): HTMLElement {
  const row = el("div", "choices");
  for (const option of options) {
    const button = el("button", `chip${option === picked ? " picked" : ""}`, option);
    button.type = "button";
    button.disabled = closed;
    button.addEventListener("click", () => {
      row.querySelectorAll("button").forEach((b) => (b.disabled = true));
      void send(option, message.id || null);
    });
    row.append(button);
  }
  return row;
}

function artifactSvg(kind: ArtifactKind): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  if (kind === "svg") {
    path.setAttribute("d", "M4 19l5-13 5 9 3-4 3 8zM16.5 6.5a1.5 1.5 0 1 0 0 .01");
  } else if (kind === "mermaid") {
    path.setAttribute("d", "M5 5h5v4H5zM14 5h5v4h-5zM9.5 15h5v4h-5zM7.5 9v3h9V9M12 12v3");
  } else {
    path.setAttribute("d", "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM3 9h18M8 14l2-2-2-2M12 15h4");
  }
  svg.append(path);
  return svg;
}

/** Render a markdown `![alt](src)` image inline right where Muse placed it,
    tracking its normalized path so `message.files` does not duplicate it below. */
function inlineImageNode(src: string, alt: string, seen: Set<string>, message: Message): HTMLElement | null {
  const classified = classifyImageSource(src);
  if (!classified) return null;
  const resolved = classified.kind === "tunnel" ? classified.path : classified.url;
  seen.add(resolved);
  seen.add(src.trim());
  let rawName = resolved.startsWith("data:") ? "image.png" : resolved.split(/[?#]/)[0].split("/").pop() || "image.png";
  try { rawName = decodeURIComponent(rawName); } catch { /* Keep a literal percent sign. */ }
  const caption = imageCaption(alt, src, rawName);
  const fileName = /\.[a-z0-9]{2,5}$/i.test(rawName) ? rawName : `${alt.trim().replace(/[^a-z0-9_-]+/gi, "-") || "image"}.png`;
  const file: MuseFile = { path: resolved, kind: "image", name: fileName, bytes: null };

  const wrap = el("span", "md-media");
  const img = el("img", "md-img");
  img.decoding = "async";
  img.alt = caption || "Image";
  img.title = "Click to zoom";
  img.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    void viewFile(file, problem, frameActions(message));
  });
  if (classified.kind === "direct") {
    img.loading = "lazy";
    img.src = resolved;
    img.addEventListener("error", () => {
      const fallback = el("button", "md-img-fallback", caption ? `Open image: ${caption}` : "Open image");
      fallback.type = "button";
      fallback.addEventListener("click", (ev) => ev.isTrusted && open(resolved));
      wrap.replaceWith(fallback);
    });
  } else {
    img.dataset.path = resolved;
    nearby.observe(img);
  }

  const bar = el("span", "md-media-bar");
  if (caption) bar.append(el("span", "md-media-caption", caption));

  const zoom = el("button", "", "Zoom");
  zoom.type = "button";
  zoom.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    event.stopPropagation();
    void viewFile(file, problem, frameActions(message));
  });
  bar.append(zoom);

  if (copyable(file)) {
    const copy = el("button", "", "Copy");
    copy.type = "button";
    copy.addEventListener("click", async (event) => {
      if (!event.isTrusted) return;
      event.stopPropagation();
      copy.disabled = true;
      try {
        await copyFile(file);
        copy.textContent = "Copied";
        setTimeout(() => {
          copy.textContent = "Copy";
          copy.disabled = false;
        }, 1500);
      } catch (e) {
        copy.disabled = false;
        problem(e);
      }
    });
    bar.append(copy);
  }

  const save = el("button", "", classified.kind === "direct" && !resolved.startsWith("data:") ? "Open" : "Save");
  save.type = "button";
  save.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    event.stopPropagation();
    if (resolved.startsWith("data:")) {
      const a = document.createElement("a");
      a.href = resolved;
      a.download = fileName;
      a.click();
      save.textContent = "Saved";
      return;
    }
    if (classified.kind === "direct") {
      open(resolved);
      return;
    }
    save.textContent = "Saving…";
    invoke("chat_save", { path: resolved }).then(
      () => (save.textContent = "Saved"),
      (e) => {
        save.textContent = "Save";
        problem(e);
      },
    );
  });
  bar.append(save);

  if (message.id) bar.append(replyButton(message, caption || "Image"));
  wrap.append(img, bar);
  return wrap;
}

/** A block Muse chose to show interactively inline in chat:
    - ```muse-ask: quick option buttons
    - ```muse-checklist / ```checklist: interactive checklist & structured inputs
    - ```artifact / ```page / ```svg / ```mermaid / ```html / ```widget: live
      visual artifacts, diagrams, and widgets rendered directly in chat (never
      forcing a separate right sidebar). */
function liveBlock(
  message: Message,
  answer: string | null,
  index: number,
  source: string,
  complete: boolean,
  lang: string,
  info: string,
): HTMLElement | null {
  if (lang === "muse-ask") {
    if (!complete) return writing("Preparing a question…");
    const questions = parseAsk(source);
    return questions ? askView(questions, answer, (text) => void send(text, message.id || null)) : null;
  }
  if (lang === "muse-checklist" || lang === "checklist") {
    if (!complete) return writing("Preparing checklist…");
    const spec = parseChecklist(source);
    return spec
      ? checklistView(spec, keepFor(message, `checklist-${index}`), answer, (text) => void send(text, message.id || null))
      : null;
  }
  const kind = artifactKind(lang, source);
  if (kind !== null) {
    const title = artifactTitle(source, kind, info);
    if (!complete && (kind === "svg" || kind === "mermaid")) {
      return writing(`Drawing ${artifactLabel(kind).toLowerCase()}…`);
    }
    return artifactFrameFor(message, String(index), source, complete, kind, title);
  }
  return frameFor(message, String(index), source, complete, lang === "html" && usesNetwork(source));
}

/** Frames in the chat, by message and place. A message is drawn again
    whenever it changes, but a running frame stays where it is: moving one in
    the page would start it over. */
type Frame = {
  node: LiveFrameEl;
  text: LiveText | null;
  page: boolean;
  rawSource?: string;
  title?: string;
  kind?: ArtifactKind;
  updateBar?: (title: string, complete: boolean, rawSource: string) => void;
};
const liveFrames = new Map<string, Frame>();

function fileFrameFor(file: MuseFile): HTMLElement {
  const id = `${view?.session ?? "main"}|file:${file.path}`;
  const had = liveFrames.get(id);
  if (had) {
    if (had.node.isConnected) {
      const stand = el("i", "live-here");
      stand.dataset.live = id;
      return stand;
    }
    return had.node;
  }
  const node = liveFrame({
    id,
    feed: fileFeed(file.path),
    page: true,
    label: file.name,
    actions: frameActions(null),
    resized: keepScrolled,
  });
  liveFrames.set(id, { node, text: null, page: true });
  return node;
}

/** Render a titled Artifact, SVG graphic, or Mermaid diagram directly inline
    in chat with Preview/Code toggle, Expand height toggle, Reset, Copy & Save,
    and full two-way `keepFor` / `frameActions` interactivity. */
function artifactFrameFor(
  message: Message,
  slot: string,
  rawSource: string,
  done: boolean,
  kind: ArtifactKind,
  title: string,
): HTMLElement {
  const id = `${view?.session ?? "main"}|${normId(message.id) || message.seq}#art-${slot}`;
  const doc = artifactDocument(rawSource, kind, title);
  const had = liveFrames.get(id);
  if (had) {
    had.rawSource = rawSource;
    had.title = title;
    had.updateBar?.(title, done, rawSource);
    had.text?.update(doc, done);
    if (had.node.isConnected) {
      const stand = el("i", "live-here");
      stand.dataset.live = id;
      return stand;
    }
    return had.node;
  }

  const text = new LiveText(doc, done);
  const actions = frameActions(message);
  let currentRaw = rawSource;
  let currentTitle = title;
  let showingCode = false;
  let codePane: HTMLElement | null = null;
  let codeBtn!: HTMLButtonElement;
  let expandBtn!: HTMLButtonElement;
  let node!: LiveFrameEl;

  const renderInlineCode = () => {
    const pre = el("pre", "inline-artifact-code");
    pre.append(highlight(currentRaw, artifactCodeLang(kind)));
    return pre;
  };

  node = liveFrame({
    id,
    feed: text.feed,
    page: true,
    keep: keepFor(message, slot),
    actions,
    label: `${title} · ${done ? artifactLabel(kind) : "Building…"}`,
    tools: [
      [
        "Code",
        () => {
          showingCode = !showingCode;
          codeBtn.textContent = showingCode ? "Preview" : "Code";
          codeBtn.setAttribute("aria-pressed", String(showingCode));
          node.classList.toggle("showing-code", showingCode);
          if (showingCode) {
            codePane?.remove();
            codePane = renderInlineCode();
            node.append(codePane);
          } else {
            codePane?.remove();
            codePane = null;
          }
        },
      ],
      [
        "Expand",
        () => {
          const expanded = node.classList.toggle("expanded");
          expandBtn.textContent = expanded ? "Compact" : "Expand";
          expandBtn.setAttribute("aria-pressed", String(expanded));
          node.dispatchEvent(new Event("muse:refit"));
        },
      ],
      [
        "Reset",
        () => {
          if (showingCode) {
            showingCode = false;
            codeBtn.textContent = "Code";
            codeBtn.setAttribute("aria-pressed", "false");
            node.classList.remove("showing-code");
            codePane?.remove();
            codePane = null;
          }
          node.reload?.();
        },
      ],
      [
        "Copy",
        () => void copyText(currentRaw).then((ok) => notice(ok ? "Copied." : "Copy failed.")),
      ],
      [
        "Save",
        () =>
          void invoke("chat_save_page", { name: currentTitle, html: currentRaw, ext: artifactExt(kind) }).then(
            () => notice("Saved to Downloads."),
            problem,
          ),
      ],
    ],
    resized: keepScrolled,
  });

  node.classList.add("is-artifact");
  node.dataset.artifactTitle = title;
  const barButtons = node.querySelectorAll<HTMLButtonElement>(":scope > .widget-bar > button");
  codeBtn = barButtons[0];
  expandBtn = barButtons[1];
  const barLabel = node.querySelector<HTMLElement>(":scope > .widget-bar > span");

  const updateBar = (nextTitle: string, nextDone: boolean, nextRaw: string) => {
    currentTitle = nextTitle;
    currentRaw = nextRaw;
    node.dataset.artifactTitle = nextTitle;
    if (barLabel) {
      const nextLabel = `${nextTitle} · ${nextDone ? artifactLabel(kind) : "Building…"}`;
      if (barLabel.textContent !== nextLabel) barLabel.textContent = nextLabel;
    }
    if (showingCode && codePane) {
      const fresh = renderInlineCode();
      codePane.replaceWith(fresh);
      codePane = fresh;
    }
  };

  liveFrames.set(id, { node, text, page: true, rawSource, title, kind, updateBar });
  return node;
}

function frameFor(message: Message, slot: string, source: string, done: boolean, page: boolean): HTMLElement {
  const id = `${view?.session ?? "main"}|${normId(message.id) || message.seq}#${slot}`;
  const had = liveFrames.get(id);
  if (had) {
    had.text?.update(source, done);
    // Its place in the new drawing; settle() puts the frame itself there.
    if (had.node.isConnected) {
      const stand = el("i", "live-here");
      stand.dataset.live = id;
      return stand;
    }
    return had.node;
  }
  const text = new LiveText(source, done);
  const actions = frameActions(message);
  let node!: LiveFrameEl;
  node = liveFrame({
    id,
    feed: text.feed,
    page,
    keep: keepFor(message, slot),
    actions,
    label: page ? "Interactive" : "Interactive widget",
    tools: [
      ["Reset", () => node.reload?.()],
      ["Copy code", () => void copyText(text.text).then((ok) => notice(ok ? "Copied." : "Copy failed."))],
    ],
    resized: keepScrolled,
  });
  liveFrames.set(id, { node, text, page });
  return node;
}

/** Make `now` read like `next`, leaving live frames at any depth untouched. */
function settle(now: HTMLElement, next: HTMLElement) {
  now.className = next.className;
  const oldFigures = [...now.querySelectorAll<HTMLElement>(":scope > figure")];
  let figIdx = 0;
  const want = [...next.childNodes].map((node) => {
    if (!(node instanceof HTMLElement)) return node;
    if (node.dataset.live) return liveFrames.get(node.dataset.live)?.node ?? node;
    if (node.classList.contains("body")) {
      const old = now.querySelector<HTMLElement>(":scope > .body");
      if (old && node.querySelector(":scope > .live-here")) {
        settle(old, node);
        return old;
      }
    }
    if (node.tagName === "FIGURE" && node.querySelector(":scope > .live-here")) {
      const old = oldFigures[figIdx++];
      if (old) {
        settle(old, node);
        return old;
      }
    }
    return node;
  });
  const keep = new Set<Node>(want);
  for (const node of [...now.childNodes]) if (!keep.has(node)) node.remove();
  let at = now.firstChild;
  for (const node of want) {
    if (node === at) at = at.nextSibling;
    else now.insertBefore(node, at);
  }
}

/** Artifacts in this chat, by title (page.ts), for the quick jump menu. */
let pages = new Map<string, Artifact>();
let fenced: Message[] | null = null;
let lastActivitySig = "";
let lastSteps: Step[] = [];
function sameSteps(steps: Step[], previous = lastSteps) {
  return steps.length === previous.length && steps.every((s, i) => {
    const old = previous[i];
    return old.id === s.id && old.state === s.state && old.title === s.title &&
      old.muse_task === s.muse_task && old.at_ms === s.at_ms && old.done_ms === s.done_ms &&
      old.name === s.name && old.source === s.source && old.detail === s.detail && old.output === s.output;
  });
}

const artifactsPicker = createPicker($("artifacts-picker"), $<HTMLButtonElement>("artifacts-button"), $("artifacts-menu"));

function jumpToInlineArtifact(title: string) {
  const matches = [...log.querySelectorAll<HTMLElement>(`[data-artifact-title="${CSS.escape(title)}"]`)];
  const target = matches[matches.length - 1];
  if (!target) return;
  target.scrollIntoView({ behavior: "smooth", block: "center" });
  target.classList.add("artifact-highlight");
  setTimeout(() => target.classList.remove("artifact-highlight"), 1600);
}

function drawArtifactsMenu() {
  const picker = $("artifacts-picker");
  const menu = $("artifacts-menu");
  const count = $("artifacts-count");
  picker.hidden = pages.size === 0;
  count.textContent = String(pages.size);
  if (pages.size === 0) {
    artifactsPicker.setOpen(false);
    menu.replaceChildren();
    return;
  }
  const list = [...pages.values()].reverse();
  menu.replaceChildren(
    ...list.map((art) => {
      const btn = el("button");
      btn.type = "button";
      btn.setAttribute("role", "menuitem");
      btn.dataset.artifactTitle = art.title;
      const latest = art.versions[art.versions.length - 1];
      const icon = el("span", "art-menu-icon");
      icon.append(artifactSvg(latest?.kind ?? art.kind));
      const copy = el("span", "art-menu-copy");
      copy.append(
        el("b", "", art.title),
        el("small", "", `${artifactLabel(latest?.kind ?? art.kind)}${art.versions.length > 1 ? ` · ${art.versions.length} versions` : ""} · Jump in chat`),
      );
      btn.append(icon, copy);
      btn.addEventListener("click", (event) => {
        if (!event.isTrusted) return;
        artifactsPicker.setOpen(false);
        jumpToInlineArtifact(art.title);
      });
      return btn;
    }),
  );
}

/** Track every inline Artifact in the chat for the header jump picker,
    memoized so unchanged message history is never re-parsed. */
function trackPages(messages: Message[]) {
  const next = messages.filter(m => m.role === "assistant" && m.text.includes("```"));
  const prior = fenced;
  if (prior && next.length === prior.length && next.every((m, i) =>
    m === prior[i] || (m.text === prior[i].text && m.done === prior[i].done))) return;
  fenced = next;
  pages = collectArtifacts(next);
  drawArtifactsMenu();
}

function draw(message: Message, answer: string | null, byId: Map<string, Message>): HTMLElement {
  const node = el("article", `${message.role}${message.done ? "" : " draft"}`);
  const quoted = message.reply_to ? byId.get(message.reply_to) : undefined;
  if (quoted) {
    const photo = quoted.files.some(f => f.kind === "image") || /!\[[^\]]*\]\(/.test(quoted.text);
    if (photo || quoted.text) node.append(el("blockquote", "quoted", photo ? "Image" : quoted.text.slice(0, 160)));
  }
  if (message.push) node.append(el("span", "note", `${museName()} wrote first`));
  if (message.uses?.length) node.append(usesView(message.uses));
  let links: string[] = [];
  const inlineMediaSeen = new Set<string>();
  const photoLabel = message.role === "assistant" && message.files.some(file =>
    file.kind === "image" && (message.text.trim() === file.name || message.text.trim() === file.path));
  if (message.text && !photoLabel) {
    const body = el("div", "body");
    if (message.role === "assistant") {
      // Only an assistant message may carry live blocks, inline images, and
      // interactive checklists; user messages stay plain text.
      body.append(
        markdown(
          separateAnswers(message.text),
          open,
          (index, source, complete, lang, info) => liveBlock(message, answer, index, source, complete, lang, info),
          {
            streaming: !message.done,
            media: (src, alt) => inlineImageNode(src, alt, inlineMediaSeen, message),
            onCheckSubmit: (items) => {
              const lines = items.map((it) => `- [${it.checked ? "x" : " "}] ${it.label}`);
              void send(`Checklist update:\n${lines.join("\n")}`, message.id || null);
            },
          },
        ),
      );
    } else body.textContent = message.text;
    links = linksIn(body);
    node.append(body);
  }
  for (const file of message.files) {
    if (inlineMediaSeen.size > 0) {
      const classified = classifyImageSource(file.path);
      const norm = classified ? (classified.kind === "tunnel" ? classified.path : classified.url) : file.path;
      if (inlineMediaSeen.has(file.path) || inlineMediaSeen.has(norm)) continue;
    }
    node.append(fileView(file, message));
  }
  if (message.role === "user" && message.files.length) {
    const sent = el("span", "file-sent", "✓ Sent to Muse");
    sent.title = "Attachment appears in the conversation history";
    node.append(sent);
  }
  if (message.card) node.append(cardView(message.card));
  if (message.html !== null) {
    // Interactive HTML: scripts run in a sandbox with no access to the
    // app, the chat, or the user's files. The widget reports its height.
    node.append(frameFor(message, "html", message.html, message.done, usesNetwork(message.html)));
  }
  if (message.voices.length) {
    const row = el("div", "choices");
    for (const voice of message.voices) {
      const button = el("button", "chip", voice);
      button.type = "button";
      button.addEventListener("click", () => void send(`Use the ${voice} voice.`, message.id || null));
      row.append(button);
    }
    node.append(row);
  }
  for (const choice of message.choices) {
    const picked = choice.selected ?? (answer && choice.options.includes(answer) ? answer : null);
    node.append(choiceView(message, choice.options, picked, picked !== null || answer !== null));
  }
  const meta = el("div", "meta");
  if (message.at_ms) {
    meta.append(el("time", "", messageTime.format(message.at_ms)));
  }
  if (message.text && !photoLabel) meta.append(copyButton(message.text));
  if (links.length) {
    // Every URL in plain text, each with Copy: link text never hides one.
    const list = el("ul", "links");
    list.hidden = true;
    for (const href of links) {
      const row = el("li");
      row.append(el("code", "", href), copyButton(href));
      list.append(row);
    }
    const toggle = el("button", "", `Links (${links.length})`);
    toggle.type = "button";
    toggle.setAttribute("aria-expanded", "false");
    toggle.addEventListener("click", () => {
      list.hidden = !list.hidden;
      toggle.setAttribute("aria-expanded", String(!list.hidden));
    });
    meta.append(toggle);
    node.append(list);
  }
  if (message.role === "assistant" && message.id && message.text && !photoLabel &&
      !inlineMediaSeen.size && !message.files.some(f => f.kind === "image")) {
    meta.append(replyButton(message, message.text.slice(0, 120)));
  }
  node.append(meta);
  return node;
}

function usesView(titles: string[]): HTMLElement {
  const row = el("div", "used");
  row.append(...titles.map((title) => el("span", "", title)));
  return row;
}

/** Whose turn it is, once above everything in it. */
function msgHead(): HTMLElement {
  const head = el("div", "msg-head");
  const mark = el("span", "mark");
  if (portrait) {
    const img = el("img");
    img.alt = "";
    img.src = portrait;
    mark.append(img);
  }
  head.append(mark, el("span", "", museName()));
  return head;
}

const dayFormat = new Intl.DateTimeFormat([], { weekday: "long", month: "long", day: "numeric" });

// Stream frames reuse completed rows by reference. For full snapshots compare
// fields structurally instead of stringifying the entire transcript.
function sameFiles(a: MuseFile[], b: MuseFile[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].path !== b[i].path || a[i].kind !== b[i].kind || a[i].name !== b[i].name || a[i].bytes !== b[i].bytes) return false;
  }
  return true;
}
function sameChoices(a: Message["choices"], b: Message["choices"]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].selected !== b[i].selected || a[i].options.length !== b[i].options.length) return false;
    for (let j = 0; j < a[i].options.length; j++) if (a[i].options[j] !== b[i].options[j]) return false;
  }
  return true;
}
function sameCard(a: Card | null, b: Card | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return a.id === b.id && a.kind === b.kind && a.title === b.title && a.subtitle === b.subtitle && a.url === b.url && a.status === b.status;
}
function sameStrings(a: string[], b: string[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}
function sameMessage(a: Message, b: Message): boolean {
  return a === b || (
    a.seq === b.seq && a.id === b.id && a.role === b.role && a.done === b.done &&
    a.push === b.push && a.at_ms === b.at_ms && a.reply_to === b.reply_to &&
    a.text === b.text && a.tool_result === b.tool_result &&
    a.html === b.html && a.widget_id === b.widget_id &&
    sameFiles(a.files, b.files) &&
    sameChoices(a.choices, b.choices) &&
    sameCard(a.card, b.card) &&
    sameStrings(a.voices, b.voices) &&
    sameStrings(a.uses, b.uses)
  );
}
function trailKey(
  item: { id: string; parts: ({ note: { seq: number; text: string } } | { step: Step })[]; running: boolean },
  says: string,
  sinceMs: number | null,
): string {
  let key = `${item.id}|${item.running ? 1 : 0}|${says}|${item.running ? (sinceMs ?? "") : ""}|${item.parts.length}`;
  for (const part of item.parts) {
    if ("note" in part) {
      key += `\0n:${part.note.seq}:${part.note.text.length}`;
    } else {
      const s = part.step;
      key += `\0s:${s.id}:${s.state}:${s.done_ms ?? ""}:${s.title}:${s.detail?.length ?? 0}:${s.output?.length ?? 0}`;
    }
  }
  return key;
}
/** Trails, asks and turn heads, kept so what is unfolded stays so. */
const stepNodes = new Map<string, { key: string; node: HTMLElement }>();
const dayNodes = new Map<string, HTMLElement>();
/** Trails and steps the user opened. */
const unfolded = new Set<string>();

/** Put `nodes` in the log without moving unchanged in-order elements, so
    live iframes and players inside messages never reload. */
function place(nodes: Node[]) {
  const keep = new Set<Node>(nodes);
  for (const child of [...log.childNodes]) if (!keep.has(child)) {
    child.remove();
    if (child instanceof HTMLElement) child.querySelectorAll<HTMLImageElement>("img[data-path]").forEach(img => {
      nearby.unobserve(img);
      releaseImage(img);
    });
  }
  let at = log.firstChild;
  for (const node of nodes) {
    if (node === at) at = at.nextSibling;
    else log.insertBefore(node, at);
  }
}

// A text delta changes one article. Keep the rest of the log, open trails,
// and live players in place. Rich content and state transitions use drawLog.
let previousLog: {
  messages: Message[]; steps: Step[]; busy: boolean; doing: string; since: number | null; name: string; more: boolean;
} | null = null;

function updateLog(next: View, busy: boolean, doing: string) {
  const { messages, activity: steps = [], more, prefix } = next;
  const name = museName();
  const prev = previousLog;
  previousLog = pending.length ? null : { messages, steps, busy, doing, since: work.since, name, more };
  if (prev && previousLog && prev.busy === busy && prev.doing === doing && prev.since === work.since &&
      prev.name === name && prev.more === more && textDelta(prev.messages, messages, prefix) && sameSteps(steps, prev.steps)) {
    const message = messages[messages.length - 1];
    const entry = drawn.get(msgKey(message));
    if (entry?.node.parentNode === log && !steps.some(step => step.at_ms >= message.at_ms)) {
      if (!sameMessage(entry.message, message)) {
        const node = draw(message, null, new Map());
        node.dataset.id = message.id;
        node.classList.toggle("follow", entry.node.classList.contains("follow"));
        entry.node.replaceWith(node);
        entry.message = message;
        entry.node = node;
      }
      return;
    }
  }
  trackPages(messages);
  drawLog(messages, steps, more, busy, doing, work.since);
}

function drawLog(messages: Message[], steps: Step[], more: boolean, busy: boolean, doing: string, sinceMs: number | null) {
  // A browser task is re-sent as it progresses; only the latest card stays.
  const latest = new Map<string, number>();
  for (const m of messages) if (m.card?.id) latest.set(m.card.id, m.seq);
  const ran = steps.filter((s) => s.source === "app").map((s) => s.at_ms);
  const shown = messages.filter((m) => {
    if (m.card?.id && latest.get(m.card.id) !== m.seq) return false;
    // The steps already say what was done; tolerate small clock skew between laptop and server.
    if (m.tool_result !== null) return !ran.some((at) => Math.abs(m.at_ms - at) < 5 * 60_000);
    // A reply that was only a tool request has nothing to read.
    return m.role === "user" || !!(m.text || m.files.length || m.card || m.html !== null || m.choices.length || m.voices.length);
  });
  const byId = new Map(shown.filter((m) => m.id).map((m) => [m.id, m]));
  // What the user said next answers a message's option buttons.
  const answers = new Map<number, string>();
  let next: string | null = null;
  for (let i = shown.length - 1; i >= 0; i--) {
    if (next !== null) answers.set(shown[i].seq, next);
    if (shown[i].role === "user" && shown[i].tool_result === null) next = shown[i].text.trim();
  }
  // Steps from before what is loaded wait for their messages.
  const from = more ? (messages[0]?.at_ms ?? 0) : 0;
  const nodes: Node[] = [];
  const kept = new Set<string>();
  /** A node that is drawn again only when `key` changes. */
  const keep = (id: string, key: string, make: () => HTMLElement) => {
    let entry = stepNodes.get(id);
    if (entry?.key !== key) {
      const list = entry?.node.querySelector(".trail-list");
      const read = list && { top: list.scrollTop, end: list.scrollHeight - list.scrollTop - list.clientHeight < 20 };
      stepNodes.set(id, (entry = { key, node: make() }));
      // An open trail stays where it is read; at its end, it follows.
      const next = entry.node.querySelector(".trail-list");
      if (read && next) requestAnimationFrame(() => (next.scrollTop = read.end ? next.scrollHeight : read.top));
    }
    kept.add(id);
    nodes.push(entry.node);
  };
  const sayMessage = (message: Message, first: boolean) => {
    // Only questions depend on the next answer. In particular, interacting
    // with a chart must not rebuild it when a new user message appears.
    const interactive = message.choices.length || message.text.includes("muse-ask") || message.text.includes("checklist");
    const answer = interactive ? answers.get(message.seq) ?? (pending[0]?.text || null) : null;
    // Live backend widget state/version mirrors the running iframe; changing
    // it on a background poll must never trigger a DOM redraw of the widget.
    const id = msgKey(message);
    let entry = drawn.get(id);
    if (!entry || entry.answer !== answer || !sameMessage(entry.message, message)) {
      let node = message.tool_result === null ? draw(message, answer, byId) : resultView(message.tool_result);
      if (entry && node.querySelector(".live-here")) {
        settle(entry.node, node);
        node = entry.node;
      }
      node.dataset.id = message.id;
      entry = { message, answer, node };
      drawn.set(id, entry);
    }
    entry.node.classList.toggle("follow", !first);
    nodes.push(entry.node);
  };
  // A message of yours still on its way: Muse's next turn comes after it.
  const waiting = pending.some((p) => !p.stopped);
  for (const item of plan(shown, steps.filter((s) => s.at_ms >= from), busy && !waiting)) {
    if (item.kind === "day") {
      const text = dayFormat.format(item.at_ms);
      let node = dayNodes.get(text);
      if (!node) dayNodes.set(text, (node = el("h4", "day", text)));
      nodes.push(node);
    } else if (item.kind === "head") keep(`head-${item.id}`, museName(), msgHead);
    else if (item.kind === "ask") keep(`ask-${item.step.id}`, JSON.stringify(item.step), () => askCard(item.step, otherMuse(), open));
    else if (item.kind === "message") sayMessage(item.message, item.first);
    else {
      const says = item.running ? doing : "";
      keep(`trail-${item.id}`, trailKey(item, says, sinceMs), () =>
        trailView(item.id, item.parts, item.running, says, unfolded, unfolded, sinceMs),
      );
    }
  }
  for (const entry of pending) {
    let node = pendingNodes.get(entry);
    if (!node) pendingNodes.set(entry, (node = sendingView(entry)));
    else if (!entry.sent) {
      const status = node.querySelector('[role="status"]');
      const nextStatus = pendingStatusText(entry);
      if (status && status.textContent !== nextStatus) status.textContent = nextStatus;
    }
    nodes.push(node);
  }
  place(nodes);
  const present = new Set(shown.map(msgKey));
  for (const k of drawn.keys()) if (!present.has(k)) drawn.delete(k);
  if (liveFrames.size) tidyFrames();
  for (const [id, frame] of liveFrames) if (!frame.node.isConnected) liveFrames.delete(id);
  for (const id of stepNodes.keys()) if (!kept.has(id)) stepNodes.delete(id);
}

function resultView(result: string): HTMLElement {
  const node = el("article", "assistant result");
  const details = el("details");
  const label = result.includes("Work mode rule") ? "The app reminded Muse to use an app tab" : "The app sent a tool result to Muse";
  details.append(el("summary", "", label), el("pre", "", result));
  node.append(details);
  return node;
}

const pendingNodes = new WeakMap<Pending, HTMLElement>();

function pendingStatusText(entry: Pending): string {
  if (view?.memory_sync?.state === "syncing") return "Updating Muse memory…";
  return entry.files.length ? "Uploading…" : "Sending…";
}

function sendingView(entry: Pending): HTMLElement {
  const node = el("article", "user sending");
  if (entry.uses.length) node.append(usesView(entry.uses));
  if (entry.text) node.append(el("div", "body", entry.text));
  for (const file of entry.files) {
    if (file.preview) {
      const img = el("img", "going");
      img.src = file.preview;
      img.alt = file.name;
      node.append(img);
    } else node.append(el("span", "note", `${file.name} · ${size(file.size)}`));
  }
  const status = el("span", "note", pendingStatusText(entry));
  status.setAttribute("role", "status");
  node.append(status);
  return node;
}

type Choice = { label: string; kind: "allow" | "deny" | "wider"; title?: string; act: () => Promise<unknown> };

/** One permission card. Everywhere the same: the one-time yes, the no, then
    anything wider, quieter (approval.ts). */
function permission(title: string, body: HTMLElement[], choices: Choice[], expires: number | null): { node: HTMLElement; press: (kind: "allow" | "deny") => void } {
  const node = el("section", "approval");
  const row = el("div", "choices");
  const buttons = new Map<Choice, HTMLButtonElement>();
  const rank = { allow: 0, deny: 1, wider: 2 };
  const pick = (choice: Choice) => {
    if ([...buttons.values()].some((b) => b.disabled)) return;
    buttons.forEach((b) => (b.disabled = true));
    choice.act().catch((e) => {
      buttons.forEach((b) => (b.disabled = false));
      problem(e);
    });
  };
  for (const choice of [...choices].sort((a, b) => rank[a.kind] - rank[b.kind])) {
    // Only the one-time yes stands out; wider ones are a deliberate pick.
    const button = el("button", `chip${choice.kind === "allow" ? " allow" : choice.kind === "wider" ? " quiet-chip" : ""}`, choice.label);
    button.type = "button";
    if (choice.title) button.title = choice.title;
    button.addEventListener("click", (event) => {
      // Only a real click: a script driving this page cannot approve.
      if (event.isTrusted) pick(choice);
    });
    buttons.set(choice, button);
    row.append(button);
  }
  node.append(el("strong", "", title), ...body, row);
  if (expires) {
    const left = el("span", "approval-left", expiry(expires));
    left.dataset.expires = String(expires);
    node.append(left);
  }
  return {
    node,
    press: (kind) => {
      const choice = choices.find((c) => c.kind === kind);
      if (choice) pick(choice);
    },
  };
}

/** A tool on this computer wants a yes or no. */
function questionView(question: LocalQuestion) {
  const answer = (allow: boolean, always: boolean) => () => invoke("chat_local_decide", { request: question.id, allow, always });
  const choices: Choice[] = [
    { label: ALLOW, kind: "allow", act: answer(true, false) },
    { label: DENY, kind: "deny", act: answer(false, false) },
  ];
  if (question.always) choices.push({ label: ALWAYS, kind: "wider", act: answer(true, true) });
  // Only this exact command, until the app restarts (shell.rs).
  if (question.session) choices.push({ label: SESSION, kind: "wider", act: answer(true, true) });
  return permission(`${museName()} wants to run: ${question.title}`, [el("pre", "", question.detail)], choices, question.expires_at);
}

/** Something Muse's own server holds until the user decides. */
function approvalView(approval: Approval) {
  const body: HTMLElement[] = [];
  if (approval.summary) body.push(el("p", "", approval.summary));
  const list = el("dl");
  for (const [label, value] of approval.details) list.append(el("dt", "", label), el("dd", "", value));
  body.push(list);
  // The one-time yes, found as Approval::once does (gateway/chat.rs).
  const yes =
    approval.options.find((o) => /^(allow|approve)_once$/.test(o.kind)) ??
    approval.options.find((o) => !o.scope && /^(allow|approve)$/.test(o.kind));
  const choices = approval.options.map((option): Choice => {
    const no = !option.scope && /^(deny|reject)/.test(option.kind);
    return {
      // Muse's own words, except for the two that mean the same everywhere.
      label: option.kind === "allow_once" ? ALLOW : no && option.kind === "deny" ? DENY : option.label,
      kind: option === yes ? "allow" : no ? "deny" : "wider",
      act: () => invoke("chat_decide", { approval: approval.id, kind: option.kind, scope: option.scope }),
    };
  });
  // Remembered across chats and restarts, for this Muse only; Settings
  // lists and removes them.
  if (approval.target && approval.options.some((o) => /^(allow|approve|accept|confirm|grant)/i.test(o.kind))) {
    const what = approval.target === approval.title ? "requests like this" : approval.target;
    choices.push({
      label: `Always allow ${what}`,
      kind: "wider",
      title: `Allow this now, and from now on let ${museName()} do ${what} without asking. Settings → What Muse can do removes it.`,
      act: () =>
        invoke<string>("chat_always_allow", { approval: approval.id }).then((target) =>
          notice(`${museName()} will no longer ask before using ${target}.`),
        ),
    });
  }
  return permission(approval.title, body, choices, approval.expires_at_ms ? approval.expires_at_ms / 1000 : null);
}

/** The card the keys answer, and since when it has been the first. */
let firstCard: { id: string; since: number; press: (kind: "allow" | "deny") => void } | null = null;

function drawApprovals(approvals: Approval[], questions: LocalQuestion[]) {
  const holder = $("approvals");
  const key = JSON.stringify([approvals, questions]);
  if (holder.dataset.key === key) return;
  holder.dataset.key = key;
  const cards = [
    ...questions.map((q) => ({ id: `local-${q.id}`, ...questionView(q) })),
    ...approvals.map((a) => ({ id: a.id, ...approvalView(a) })),
  ];
  holder.replaceChildren(...cards.map((c) => c.node));
  const first = cards[0];
  firstCard = first ? { id: first.id, press: first.press, since: firstCard?.id === first.id ? firstCard.since : Date.now() } : null;
  first?.node.querySelector(".chip.allow")?.append(el("kbd", "", KEYS.allow));
  first?.node.querySelector(".chip:not(.allow, .quiet-chip)")?.append(el("kbd", "", KEYS.deny));
}

window.addEventListener("keydown", (event) => {
  const said = firstCard && answerKey(event);
  if (!said) return;
  event.preventDefault();
  const card = $("approvals").firstElementChild;
  if (!inView(card)) {
    // Show it first; the next press can answer it.
    card?.scrollIntoView({ block: "center" });
    firstCard!.since = Date.now();
  } else if (Date.now() - firstCard!.since >= READ_MS) firstCard!.press(said);
});
setInterval(() => {
  if (document.hidden || !firstCard) return;
  for (const node of $("approvals").querySelectorAll<HTMLElement>("[data-expires]")) node.textContent = expiry(Number(node.dataset.expires));
}, 1000);

/** Logins already on this computer. */
let sources: Source[] = [];

/** The sign-in screen stands in for the whole conversation. */
function drawSignIn(out: boolean, expired: boolean) {
  $("signin").hidden = !out;
  document.body.classList.toggle("signed-out", out);
  if (!out) return;
  const who = account || "this account";
  $("signin").querySelector("h2")!.textContent = expired ? "Sign in again" : "Sign in to Muse";
  $("signin").querySelector("p")!.textContent = expired
    ? `The login for ${who} stopped working.`
    : `Each account has its own Muse. Sign ${who} in to start chatting.`;
  const holder = $("signin-sources");
  const key = JSON.stringify(sources);
  if (holder.dataset.key === key) return;
  holder.dataset.key = key;
  holder.replaceChildren(
    ...sources.map((source) => {
      const button = el("button", "", `Use ${source.label.replace(/^Login/, "the login")}`);
      button.type = "button";
      button.addEventListener("click", (event) => {
        if (!event.isTrusted) return;
        signInStatus("Checking that login…");
        invoke("chat_sign_in", { source: source.id }).catch((e) => signInStatus(String(e), true));
      });
      return button;
    }),
  );
}

function signInStatus(text: string, bad = false) {
  const node = $("signin-status");
  node.textContent = text;
  node.className = bad ? "bad" : "";
  node.hidden = !text;
}

$("signin-web").addEventListener("click", (event) => {
  if (!event.isTrusted) return;
  signInStatus("Finish signing in, in the tab that opened.");
  invoke("chat_sign_in_web").catch((e) => signInStatus(String(e), true));
});

function render(toEnd = false) {
  if (!view) return;
  const atEnd = toEnd || stuck;
  // Only compensate for prepended history. Streaming below the viewport
  // must never move someone reading an older answer.
  const firstKey = view.messages.length ? msgKey(view.messages[0]) : "";
  const anchor = !atEnd && firstKey !== log.dataset.first && log.firstElementChild;
  if (log.dataset.first !== firstKey) log.dataset.first = firstKey;
  const oldTop = anchor ? anchor.getBoundingClientRect().top : 0;
  pending = pending.filter(
    (p) =>
      !view!.messages.some(
        (m) =>
          m.role === "user" &&
          m.tool_result === null &&
          m.seq > p.after &&
          (m.text.trim() === p.text || (p.files.length > 0 && m.files.length > 0)),
      ),
  );
  drawApprovals(view.approvals, view.local ?? []);
  $("older").hidden = !view.more;
  const muse = museName();
  if ($("muse").textContent !== muse) name();
  const busy = busyNow(view);
  const syncingMemory = view.memory_sync?.state === "syncing";
  if (busy && work.since === null) work = { ...work, since: view.working_since_ms ?? Date.now() };
  if (!busy) work = { ...work, since: null, reconnecting: false };
  $("thread").classList.toggle("busy", busy || syncingMemory);
  $("temp-banner").hidden = !view.temporary;
  document.body.classList.toggle("temporary", !!view.temporary);
  paintMemoryBanner(view.memory_sync);
  const running = [...(view.activity ?? [])].reverse().find((s) => s.state === "running");
  const toolLabel =
    running?.detail && running.detail.length < 70 && !running.detail.includes("\n")
      ? `${running.title}: ${running.detail}`
      : (running?.title ?? null);
  const line = statusLine({
    connection: view.connection,
    busy,
    asking: !!view.local?.length || view.approvals.length > 0,
    status: view.status ? [view.status.emoji, view.status.text].filter(Boolean).join(" ") : null,
    tool: toolLabel,
    reconnecting: work.reconnecting,
    syncingMemory,
  });
  paintState(line);
  paintComposer();
  const doing = line?.text ?? "";
  updateLog(view, busy, doing);
  if (document.body.classList.contains("activity-open")) {
    const acts = view.activity ?? [];
    // Include updates to earlier parallel steps, even at equal output length.
    // Ignore ordinary text deltas: they don't change task state.
    const reports = view.messages.filter(m => m.task_updates?.length).map(m => [m.at_ms, m.task_updates]);
    const actSig = JSON.stringify([view.session, reports]);
    if (actSig !== lastActivitySig || !sameSteps(acts)) {
      lastSteps = acts;
      lastActivitySig = actSig;
      drawActivity($("activity-list"), tasks(view.messages, acts, view.session));
    }
  }
  const out = view.connection === "signed_out" || view.connection === "expired";
  const empty = $("empty");
  empty.hidden = out || busy || view.messages.length > 0 || pending.length > 0;
  $("starters").hidden = view.connection !== "online";
  const [title, about] =
    view.connection === "online"
      ? [`Say hello to ${muse}`, "This is the start of your conversation."]
      : view.connection === "offline"
        ? [`Can't reach ${muse}`, "Check your connection. It will try again on its own."]
        : [`Connecting to ${muse}…`, "Fetching your conversation."];
  if (!empty.hidden) {
    empty.querySelector("h2")!.textContent = title;
    empty.querySelector("p")!.textContent = about;
  }
  drawSignIn(out, view.connection === "expired");
  if (view.connection === "offline" && view.error) problem(view.error);
  else if ($("problem").textContent === lastError) problem(null);
  lastError = view.error;
  if (toEnd) {
    stuck = true;
    stay();
  } else if (anchor && anchor.isConnected && anchor !== log.firstElementChild) {
    scroller.scrollTop += anchor.getBoundingClientRect().top - oldTop;
  }
  seek();
}
/** A search result to scroll to once its chat is loaded. */
let wanted: { session: string | null; id: string; tries: number } | null = null;

function seek() {
  if (!wanted || view?.session !== wanted.session || !view.messages.length) return;
  const { id } = wanted;
  const node = log.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) ?? log.querySelector<HTMLDetailsElement>(`[data-holds~="${CSS.escape(id)}"]`);
  // Said in passing: it is inside the turn's trail.
  if (node instanceof HTMLDetailsElement) node.open = true;
  if (node) {
    wanted = null;
    node.scrollIntoView({ block: "center" });
    node.classList.add("found");
    setTimeout(() => node.classList.remove("found"), 2400);
  } else if (view.more && wanted.tries++ < 3) {
    void invoke("get_history").catch(problem);
  } else if (!view.more || wanted.tries > 3) {
    wanted = null;
    problem("That message is too old to show here. It is on muse.ai.");
  }
}

const chats = createChats(
  label,
  () => view?.session ?? null,
  (session, id) => {
    wanted = id ? { session, id, tries: 0 } : null;
    if (session === (view?.session ?? null)) seek();
    else void invoke("chat_switch", { session }).catch(problem);
  },
  problem,
);

/** What is typed is kept per chat, even across restarts. */
const draftKey = (session: string | null) => `muse-client.draft.${label}.${session ?? "main"}`;
// Batch synchronous storage writes during typing and dictation. Capture the
// key and text together so switching chats never writes into the next one.
let draftTimer = 0;
let unsaved: { key: string; text: string } | null = null;
function flushDraft() {
  clearTimeout(draftTimer);
  if (!unsaved) return;
  const { key, text } = unsaved;
  unsaved = null;
  try {
    if (text) localStorage.setItem(key, text);
    else localStorage.removeItem(key);
  } catch {
    problem("Could not save this draft on your device.");
  }
}
function keepDraft() {
  if (!view || view.temporary) return;
  unsaved = { key: draftKey(view.session), text: box.value };
  clearTimeout(draftTimer);
  if (!box.value) flushDraft();
  else draftTimer = window.setTimeout(flushDraft, 250);
}
box.addEventListener("blur", flushDraft);
window.addEventListener("pagehide", flushDraft);
document.addEventListener("visibilitychange", () => { if (document.hidden) flushDraft(); });
let lastError: string | null = null;

/** Short on the pill; the menu says what each one means. */
const MODE_TEXT: Record<ApprovalMode, string> = {
  ask: "Ask",
  routine: "Routine",
  all: "Approve all",
};
const MODE_TITLE: Record<ApprovalMode, string> = {
  ask: "Approvals: Muse asks before running any tool",
  routine: "Approvals: everyday tools run without asking",
  all: "Approvals: everything in this chat runs without asking",
};
let currentMode: ApprovalMode = "ask";

const modePicker = createPicker($("approval-mode"), modeButton, modeMenu);
function modeOpen(open: boolean) {
  modePicker.setOpen(open);
}
function setModeUI(mode: ApprovalMode) {
  currentMode = mode;
  modeLabel.textContent = MODE_TEXT[mode];
  modeButton.title = MODE_TITLE[mode];
  modeButton.dataset.mode = mode;
  for (const option of modeMenu.querySelectorAll<HTMLButtonElement>("[data-mode]")) {
    option.setAttribute("aria-checked", String(option.dataset.mode === mode));
  }
}
function setModeDisabled(disabled: boolean) {
  if (modeButton.disabled === disabled) return;
  modeButton.disabled = disabled;
  if (disabled) modeOpen(false);
}
let workMode = true;
function setWorkUI(work: boolean, enabled = view?.app_tools !== false) {
  workMode = work;
  $("work-label").textContent = !work ? "Chat" : enabled ? "Work" : "Work · App off";
  $("work-mode").title = !work ? "Chat mode · No app actions. Switch to Work mode."
    : enabled ? "Work mode · Muse can use app tabs and tools. Switch to Chat mode."
    : "App access is off. Enable Let Muse use this app in Settings.";
  $("work-mode").setAttribute("aria-pressed", String(work));
  $("work-mode").classList.toggle("chat", !work);
}
$("work-mode").addEventListener("click", (event) => {
  if (!event.isTrusted || !view) return;
  const session = view.session;
  if (changingWork) return;
  const work = !workMode;
  setWorkUI(work);
  const button = $<HTMLButtonElement>("work-mode");
  button.disabled = true;
  changingWork = invoke<void>("chat_work_mode", { session, work });
  void changingWork.catch((error) => {
    setWorkUI(view?.work_mode ?? true);
    problem(error);
  }).finally(() => {
    button.disabled = false;
    changingWork = null;
  });
});
/** Pick a mode: same invoke and same recovery as the old selector. */
function pickMode(mode: ApprovalMode) {
  modeOpen(false);
  if (!view || changingApproval || mode === currentMode) return;
  setModeDisabled(true);
  const session = view.session;
  changingApproval = invoke("chat_approval_mode", { session, mode });
  void changingApproval.then(
    () => {
      changingApproval = null;
      setModeDisabled(!view || view.connection !== "online");
    },
    (error) => {
      changingApproval = null;
      setModeUI(view?.approval_mode ?? "ask");
      setModeDisabled(!view || view.connection !== "online");
      problem(error);
    },
  );
}
for (const option of modeMenu.querySelectorAll<HTMLButtonElement>("[data-mode]")) {
  option.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    void pickMode(option.dataset.mode as ApprovalMode);
  });
}

function show(next: View) {
  const switched = view !== null && view.session !== next.session;
  const opened = view === null || switched;
  const nextBusy = busyNow(next);
  if (switched) {
    work = nextBusy
      ? { since: next.working_since_ms ?? Date.now(), lastEvent: Date.now(), lastResync: 0, reconnecting: false }
      : idleWork(Date.now());
  } else {
    work = onEvent(work, nextBusy, Date.now());
    if (next.working_since_ms && work.since !== null) work = { ...work, since: next.working_since_ms };
  }
  if (switched) {
    if (dictating) stopDictation(false, false);
    replyTo = null;
    quoted = "";
    quote.hidden = true;
    for (const entry of pending) {
      for (const file of entry.files) if (file.preview) URL.revokeObjectURL(file.preview);
    }
    pending = [];
    fenced = null;
    lastActivitySig = "";
    lastSteps = [];
    closeViewer(false);
    clearPreviews();
    nearby.disconnect();
    for (const timer of stateTimers.values()) clearTimeout(timer);
    stateTimers.clear();
    widgetStates.clear();
    widgetSent.clear();
    unfolded.clear();
    previousLog = null;
    dayNodes.clear();
    drawn.clear();
    log.replaceChildren();
    tidyFrames();
    liveFrames.clear();
    stepNodes.clear();
    resetActivity();
    clearMedia();
  }
  const first = !view?.messages.length;
  const expired = next.connection === "expired" && view !== null && view.connection !== "expired";
  if (opened || view?.approval_mode !== next.approval_mode) setModeUI(next.approval_mode);
  if (opened || view?.work_mode !== next.work_mode || view?.app_tools !== next.app_tools) setWorkUI(next.work_mode, next.app_tools !== false);
  setModeDisabled(changingApproval !== null || next.connection !== "online");
  view = next;
  chats.drawTabs(next.tabs ?? [], opened);
  if (opened) {
    if (switched) resetPages();
    flushDraft();
    box.value = next.temporary ? "" : localStorage.getItem(draftKey(next.session)) ?? "";
    boxUndo.reset(box.value);
    grow();
  }
  fetchPortrait(next.avatar);
  // The logins to offer come with a fresh subscription.
  if (expired) void join().catch(problem);
  render(first || switched);
}

async function join() {
  const reply = await invoke<{ view: View; draft: string | null; sources: Source[] }>("subscribe");
  const { view: current, draft } = reply;
  sources = reply.sources;
  cancelQueuedPaint();
  show(current);
  if (draft !== null) {
    box.value = draft;
    boxUndo.reset(box.value);
    grow();
    box.focus();
  }
}

const boxUndo = createUndoStack(box.value);
function recordBox(force = false) {
  boxUndo.record(box.value, box.selectionStart ?? box.value.length, box.selectionEnd ?? box.value.length, { force });
}
function applyBoxSnapshot(snap: { value: string; start: number; end: number }) {
  box.value = snap.value;
  box.setSelectionRange(snap.start, snap.end);
  keepDraft();
  grow();
}

const attachments = createAttachments($("attachments"), () => grow(), problem);
const mentions = createMentions(box, $("mentions"), $("uses"), $<HTMLButtonElement>("use"), () => {
  recordBox(true);
  grow();
}, problem);
const picker = $<HTMLInputElement>("picker");
$("attach").addEventListener("click", () => picker.click());
picker.addEventListener("change", () => {
  void attachments.add([...(picker.files ?? [])]);
  picker.value = "";
  box.focus();
});

const autoSize = CSS.supports("field-sizing", "content");
let resizeFrame = 0;
function grow() {
  $<HTMLButtonElement>("send").disabled = !hasDraft();
  paintComposer();
  if (autoSize || resizeFrame) return;
  // Older WebKit needs JS sizing. Measure at most once per frame.
  resizeFrame = requestAnimationFrame(() => {
    resizeFrame = 0;
    box.style.height = "auto";
    box.style.height = `${box.scrollHeight}px`;
  });
}

if (!autoSize) window.addEventListener("resize", grow);

function hasDraft(): boolean {
  return !!attachments?.ready && (!!box.value.trim() || !!attachments.count || !!mentions?.count);
}

/** While Muse works, Stop sits where Send is; Send comes back beside it as
    soon as there is something to send. */
function paintComposer() {
  const busy = !!view && busyNow(view);
  $("stop").hidden = !busy;
  $("send").hidden = busy && !hasDraft();
  // Muse takes several tasks at once: a message sent now is not lost or
  // held back, it runs alongside what Muse is already doing.
  const placeholder = busy ? `Add another task for ${museName()}` : `Message ${museName()}`;
  if (!dictating && box.placeholder !== placeholder) box.placeholder = placeholder;
}

/** The one status line, in the header: what Muse is doing, nothing when ready. */
function paintState(line: ReturnType<typeof statusLine>) {
  const node = $("state");
  node.hidden = !line;
  if (!line) return;
  node.className = line.tone;
  const text = $("state-text");
  if (text.textContent !== line.text) text.textContent = line.text;
  node.title = line.detail ?? view?.error ?? "";
}

/** Stop everything at once: the status clears now, not when Muse agrees. */
function stopAll() {
  if (!view || !busyNow(view)) return;
  stoppedAt = Date.now();
  for (const entry of pending) entry.stopped = true;
  work = idleWork(Date.now());
  render();
  invoke("chat_stop").catch((e) => {
    stoppedAt = 0;
    problem(e);
    render();
  });
}

/** Active dictation state; null when idle. */
let dictating: {
  session: number | null;
  before: string;
  spoken: string;
  stopping: boolean;
  sendOnDone: boolean;
  early: (() => void)[];
} | null = null;
const mic = $<HTMLButtonElement>("mic");
const voiceUI = createVoiceUI({
  card: $("voice-card"),
  composer: $("composer"),
  canvas: $<HTMLCanvasElement>("voice-canvas"),
  transcript: $("voice-transcript"),
  statusDot: $("voice-dot"),
  statusText: $("voice-status-text"),
  timer: $("voice-timer"),
  styleButtons: [...document.querySelectorAll<HTMLButtonElement>("[data-voice-style]")],
  cancelButton: $<HTMLButtonElement>("voice-cancel"),
  sendButton: $<HTMLButtonElement>("voice-send"),
  stopButton: $<HTMLButtonElement>("voice-stop"),
  onStop: () => stopDictation(true, false),
  onCancel: () => stopDictation(false, false),
  onSend: () => stopDictation(true, true),
});

function combineDictation(before: string, spoken: string): string {
  const gap = before && !/\s$/.test(before) && spoken ? " " : "";
  return before + gap + spoken;
}

function micState() {
  const live = dictating !== null && !dictating.stopping;
  mic.setAttribute("aria-pressed", String(live));
  mic.setAttribute("aria-label", live ? "Stop dictation" : "Dictate a message");
  mic.disabled = dictating?.stopping ?? false;
  if (!dictating) {
    paintComposer();
  }
}

function finishDictationUI(submitNow: boolean) {
  const active = dictating;
  dictating = null;
  recordBox(true);
  voiceUI.close();
  micState();
  grow();
  if (submitNow && active && combineDictation(active.before, active.spoken).trim()) {
    composer.requestSubmit();
  } else {
    box.focus();
    box.scrollTop = box.scrollHeight;
  }
}

function stopDictation(keep = true, sendAfter = false) {
  if (!dictating) return;
  const active = dictating;
  // If start is still in flight, its completion sends the scoped stop.
  const stop = () => active.session === null ? Promise.resolve() : invoke("dictate_stop", { session: active.session });
  if (!keep) {
    const before = dictating.before;
    dictating = null;
    box.value = before;
    recordBox(true);
    keepDraft();
    voiceUI.close();
    micState();
    grow();
    box.focus();
    void stop().catch(problem);
    return;
  }
  // If the user already has words and wants to send immediately, stop the mic
  // and submit right away without waiting for end-of-stream tail flush.
  if (sendAfter && combineDictation(dictating.before, dictating.spoken).trim()) {
    box.value = combineDictation(dictating.before, dictating.spoken);
    recordBox(true);
    keepDraft();
    void stop().catch(problem);
    finishDictationUI(true);
    return;
  }
  dictating.stopping = true;
  dictating.sendOnDone = sendAfter;
  voiceUI.setPhase("stopping");
  micState();
  void stop().catch((e) => {
    if (dictating !== active) return;
    problem(e);
    finishDictationUI(false);
  });
}

// Pre-warm the speech token on mic hover/focus so clicking starts almost instantly.
const warmMic = () => {
  if (!dictating && view?.connection === "online") {
    void invoke("dictate_warm").catch(() => {});
  }
};
mic.addEventListener("pointerenter", warmMic);
mic.addEventListener("focus", warmMic);

function canStartDictation(): boolean {
  if (document.body.classList.contains("signed-out") || !view) return false;
  if ($<HTMLDialogElement>("ask").open) return false;
  if (!$("search").hidden) return false;
  const viewerOpen = !$("viewer").hidden;
  if (viewerOpen && (document.body.classList.contains("viewer-full") || window.innerWidth < 1000)) {
    return false;
  }
  return true;
}

function toggleDictation() {
  if (dictating) {
    if (!dictating.stopping) stopDictation(true, false);
    return;
  }
  if (!canStartDictation()) return;
  problem(null);
  const before = box.value;
  dictating = { session: null, before, spoken: "", stopping: false, sendOnDone: false, early: [] };
  const active = dictating;
  voiceUI.open(before);
  micState();
  invoke<number>("dictate_start")
    .then((session) => {
      if (dictating !== active) {
        void invoke("dictate_stop", { session }).catch(problem);
        return;
      }
      active.session = session;
      if (active.stopping) stopDictation(true, active.sendOnDone);
      for (const deliver of active.early.splice(0)) deliver();
    })
    .catch((e) => {
      if (dictating !== active) return;
      dictating = null;
      voiceUI.close();
      micState();
      problem(e);
      box.focus();
    });
}

mic.addEventListener("click", (event) => {
  // Only a real click opens the microphone.
  if (!event.isTrusted) return;
  toggleDictation();
});

function onDictationPhase({ session, phase }: { session: number; phase: VoicePhase }) {
  if (!dictating) return;
  if (dictating.session === null) {
    dictating.early.push(() => onDictationPhase({ session, phase }));
    return;
  }
  if (session !== dictating.session || (dictating.stopping && phase !== "idle")) return;
  if (phase === "idle") {
    finishDictationUI(dictating.sendOnDone);
    return;
  }
  if (phase === "stopping") dictating.stopping = true;
  voiceUI.setPhase(phase);
  micState();
}

function onDictationLevel({ session, level, bands }: { session: number; level: number; bands: number[] }) {
  if (dictating?.session !== session) return;
  voiceUI.setLevel(level, bands);
}

function heard({ session, text, done, error }: { session: number; text: string; done: boolean; error: string | null }) {
  if (!dictating) return;
  if (dictating.session === null) {
    dictating.early.push(() => heard({ session, text, done, error }));
    return;
  }
  if (session !== dictating.session) return;
  dictating.spoken = text;
  box.value = combineDictation(dictating.before, text);
  keepDraft();
  voiceUI.setText(text);
  if (error) problem(error);
  else if (done && !text.trim() && !dictating.before.trim()) {
    notice("Didn't hear anything — check the microphone and try again.");
  }
  if (done) {
    const submitNow = dictating.sendOnDone && !error;
    finishDictationUI(submitNow);
  } else {
    grow();
  }
}

window.addEventListener("keydown", (event) => {
  if (
    event.isTrusted &&
    !event.repeat &&
    !event.isComposing &&
    (event.ctrlKey || event.metaKey) &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === "m"
  ) {
    event.preventDefault();
    toggleDictation();
    return;
  }
  if (!dictating) return;
  if (event.key === "Escape") {
    event.preventDefault();
    stopDictation(false, false);
  } else if (
    event.key === "Enter" &&
    !event.shiftKey &&
    !event.isComposing &&
    !(event.target as HTMLElement | null)?.closest("button")
  ) {
    event.preventDefault();
    stopDictation(true, true);
  }
});
// Escape in an empty message box stops Muse, when nothing else is open.
box.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.defaultPrevented || dictating || box.value) return;
  if (!$("mentions").hidden || document.querySelector(".picker-menu:not([hidden])")) return;
  if (view && busyNow(view)) {
    event.preventDefault();
    stopAll();
  }
});

const composer = $<HTMLFormElement>("composer");
$("add-task").onclick = () => {
  box.value = addTask(box.value);
  box.focus();
  box.setSelectionRange(box.value.length, box.value.length);
  recordBox(true);
  keepDraft();
  grow();
};

composer.addEventListener("submit", (event) => {
  event.preventDefault();
  if (dictating) {
    // What is on screen is what gets sent.
    stopDictation(true, false);
    dictating = null;
    voiceUI.close();
    micState();
  }
  const text = box.value.trim();
  if (/^Task \d+:[ \t]*$/im.test(text) && !text.includes("```")) {
    problem("Fill in each task or remove the empty line.");
    box.focus();
    return;
  }
  if (!attachments.ready || (!text && !attachments.count && !mentions.count)) return;
  const sendingSession = view?.session ?? null;
  const temporary = view?.temporary;
  const target = replyTo?.id ?? null;
  const cited = quoted;
  const files = attachments.take();
  const uses = mentions.take();
  box.value = "";
  boxUndo.reset("");
  keepDraft();
  grow();
  replyTo = null;
  quoted = "";
  quote.hidden = true;
  void send(cited ? `${cited.split("\n").map((l) => `> ${l}`).join("\n")}\n\n${text}` : text, target, files, uses).then((sent) => {
    if (sent) {
      for (const file of files) if (file.preview) URL.revokeObjectURL(file.preview);
      return;
    }
    // A failed send can finish after the user has switched chats.
    if (view?.session !== sendingSession) {
      if (!temporary && text) {
        const key = draftKey(sendingSession);
        try {
          if (!localStorage.getItem(key)) localStorage.setItem(key, text);
        } catch { problem("Could not restore the previous chat’s draft."); }
      }
      return;
    }
    // Give back what did not go.
    if (!box.value) {
      box.value = text;
      recordBox(true);
    }
    keepDraft();
    attachments.put(files);
    mentions.put(uses);
    grow();
  });
});
box.addEventListener("input", () => {
  recordBox();
  keepDraft();
  grow();
});
box.addEventListener("keydown", (event) => {
  const action = undoKey(event);
  if (action && !dictating) {
    const snap = action === "undo" ? boxUndo.undo() : boxUndo.redo();
    event.preventDefault();
    if (snap) applyBoxSnapshot(snap);
    return;
  }
  if (mentions.key(event)) return keepDraft();
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    composer.requestSubmit();
  }
});
$("stop").addEventListener("click", (event) => {
  if (!event.isTrusted) return;
  stopAll();
  box.focus();
});

$("temp-close").addEventListener("click", (event) => {
  const session = view?.session;
  if (!event.isTrusted || !view?.temporary || !session) return;
  invoke("chat_delete", { session }).catch(problem);
});

let dismissedMemoryError: string | null = null;
let retryingMemory = false;

function paintMemoryBanner(sync: ViewMemorySync | undefined) {
  if (sync?.state === "synced") dismissedMemoryError = null;
  const banner = $("memory-banner");
  const showBanner = shouldShowMemoryBanner(sync, dismissedMemoryError);
  banner.hidden = !showBanner;
  if (!showBanner) return;
  const { message, detail } = memoryBannerText(sync);
  const textNode = $("memory-banner-text");
  textNode.textContent = detail ? `${message} ${detail}` : message;
  textNode.title = detail || message;
  const retry = $<HTMLButtonElement>("memory-retry");
  retry.disabled = retryingMemory;
  retry.textContent = retryingMemory ? "Syncing…" : "Retry sync";
}

$("memory-retry").addEventListener("click", (event) => {
  if (!event.isTrusted || retryingMemory) return;
  retryingMemory = true;
  paintMemoryBanner(view?.memory_sync);
  invoke("muse_memory_sync", { account: label.replace(/^muse-/, ""), force: true })
    .then(
      () => {
        dismissedMemoryError = null;
        notice("Muse memory updated.");
      },
      (e) => {
        dismissedMemoryError = null;
        problem(e);
      },
    )
    .finally(() => {
      retryingMemory = false;
      paintMemoryBanner(view?.memory_sync);
    });
});

$("memory-dismiss").addEventListener("click", (event) => {
  if (!event.isTrusted) return;
  dismissedMemoryError = memoryFailureKey(view?.memory_sync);
  $("memory-banner").hidden = true;
});

// Select words in a Muse reply to answer or ask about just that part.
const askSel = $("ask-sel");
let selectTimer = 0;
let selected: { message: Message; text: string } | null = null;
const hideAsk = () => {
  if (!askSel.hidden) askSel.hidden = true;
  selected = null;
};
function readSelection() {
  const sel = window.getSelection();
  const text = sel?.toString().trim() ?? "";
  if (!sel || sel.isCollapsed || text.length < 2 || sel.rangeCount === 0) return hideAsk();
  const range = sel.getRangeAt(0);
  const from = (range.startContainer instanceof Element ? range.startContainer : range.startContainer.parentElement)?.closest<HTMLElement>("article.assistant");
  const to = (range.endContainer instanceof Element ? range.endContainer : range.endContainer.parentElement)?.closest<HTMLElement>("article.assistant");
  // One finished reply only, never the composer, a draft or a widget's controls.
  const message = from && from === to && from.dataset.id ? view?.messages.find((m) => m.id === from.dataset.id) : undefined;
  if (!message || !message.done || range.commonAncestorContainer.parentElement?.closest("input,textarea,button,.gu")) return hideAsk();
  selected = { message, text: text.slice(0, 1500) };
  const rect = range.getBoundingClientRect();
  askSel.hidden = false;
  const width = askSel.offsetWidth;
  askSel.style.left = `${Math.max(8, Math.min(window.innerWidth - width - 8, rect.left + rect.width / 2 - width / 2))}px`;
  askSel.style.top = `${Math.max(8, rect.top - askSel.offsetHeight - 8)}px`;
}
document.addEventListener("selectionchange", () => {
  // Only once the user stops dragging, or the toolbar chases the mouse.
  clearTimeout(selectTimer);
  selectTimer = window.setTimeout(readSelection, 180);
});
scroller.addEventListener("scroll", hideAsk, { passive: true });
askSel.addEventListener("mousedown", (event) => event.preventDefault());
$("ask-reply").addEventListener("click", (event) => {
  if (!event.isTrusted || !selected) return;
  replyTo = selected.message;
  quoted = selected.text;
  quote.querySelector("span")!.textContent = `“${quoted.slice(0, 120)}”`;
  quote.hidden = false;
  window.getSelection()?.removeAllRanges();
  hideAsk();
  box.focus();
});
$("ask-explain").addEventListener("click", (event) => {
  if (!event.isTrusted || !selected) return;
  const { message, text } = selected;
  window.getSelection()?.removeAllRanges();
  hideAsk();
  void send(`${text.split("\n").map((l) => `> ${l}`).join("\n")}\n\nExplain this part in more detail.`, message.id || null);
});

const STARTERS = [
  "What can you do through this app?",
  "Open news.ycombinator.com here and summarise the front page.",
  "Give me a short status: what you are working on and what you need from me.",
];
$("starters").replaceChildren(
  ...STARTERS.map((text) => {
    const button = el("button", "chip", text);
    button.type = "button";
    button.addEventListener("click", () => {
      box.value = text;
      recordBox(true);
      keepDraft();
      grow();
      box.focus();
    });
    return button;
  }),
);
quote.querySelector("button")!.addEventListener("click", () => {
  replyTo = null;
  quoted = "";
  quote.hidden = true;
});
$("older").addEventListener("click", () => void invoke("get_history").catch(problem));

// Give the conversation the full pane until Activity is explicitly opened.
// Remember wide-pane choices. Narrow panes use a temporary overlay.
function showActivity(open: boolean) {
  document.body.classList.toggle("activity-open", open);
  $("activity-toggle").setAttribute("aria-expanded", String(open));
  if (open && view) render();
}
const activityChoice = () => localStorage.getItem("muse.activity");
const roomy = window.matchMedia("(min-width: 820px)");
const settleActivity = () => showActivity(roomy.matches && activityChoice() === "open");
settleActivity();
// A smaller window, larger text or a page beside it must not leave it lying
// over the chat.
roomy.addEventListener("change", settleActivity);
$("activity-toggle").addEventListener("click", () => {
  const open = !document.body.classList.contains("activity-open");
  if (roomy.matches) localStorage.setItem("muse.activity", open ? "open" : "closed");
  showActivity(open);
  if (open) void peekPage();
});
startClock($("activity-list"));
startTrailClock(log);
const { peek: peekPage, reset: resetPages } = createPages($("pages"), $("activity-badge"),
  () => document.body.classList.contains("activity-open"), problem);

$("jump").addEventListener("click", () => {
  scroller.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
});
window.addEventListener("storage", event => {
  if (event.key === STORAGE_ACCOUNTS || event.key === null) identify();
});
identify();
const target = { kind: "Webview" as const, label };
// Official Muse voice calls (Cosmos WebRTC over ICE-TCP in Rust).
let activeCall: CallView | null = null;
const callToggle = $<HTMLButtonElement>("call-toggle");
const callCard = $("call-card");
const callDrag = $("call-drag");
const callWho = $("call-who");
const callLabel = $("call-label");
const callTimer = $("call-timer");
const callMini = $<HTMLButtonElement>("call-mini");
const callMute = $<HTMLButtonElement>("call-mute");
const callEnd = $<HTMLButtonElement>("call-end");

function formatCallTime(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  const mm = String(Math.floor(secs / 60)).padStart(2, "0");
  const ss = String(secs % 60).padStart(2, "0");
  return `${mm}:${ss}`;
}

function renderCall(next: CallView | null) {
  activeCall = next;
  const live = !!next && (next.phase === "connecting" || next.phase === "active" || next.phase === "ending");
  callToggle.setAttribute("aria-pressed", String(live));
  callToggle.title = live ? "End voice call" : "Voice call with Muse";
  callCard.hidden = !next;
  callCard.classList.toggle("connecting", next?.phase === "connecting");
  callCard.classList.toggle("speaking", next?.phase === "active" && next.speaking);
  callCard.classList.toggle("error", next?.phase === "error");
  if (!next) {
    callTimer.textContent = "";
    return;
  }
  const who = next.muse || museName();
  callWho.textContent = who;
  if (next.phase === "connecting") callLabel.textContent = "Connecting…";
  else if (next.phase === "active") callLabel.textContent = next.speaking ? "Speaking…" : next.muted ? "Muted" : "Listening…";
  else if (next.phase === "ending") callLabel.textContent = "Ending call…";
  else if (next.phase === "error") callLabel.textContent = next.error || "Voice call failed.";
  callTimer.textContent = next.phase === "active" && next.since_ms ? formatCallTime(Date.now() - next.since_ms) : "";
  callMute.hidden = next.phase === "error" || next.phase === "ending";
  callMute.setAttribute("aria-pressed", String(next.muted));
  callMute.textContent = next.muted ? "Unmute" : "Mute";
  callEnd.textContent = next.phase === "error" ? "Dismiss" : "End call";
}

// Drag the floating call card anywhere inside the chat window.
let dragOrigin: { x: number; y: number; left: number; top: number } | null = null;
callDrag.addEventListener("pointerdown", (event) => {
  if ((event.target as HTMLElement).closest("button")) return;
  const rect = callCard.getBoundingClientRect();
  dragOrigin = { x: event.clientX, y: event.clientY, left: rect.left, top: rect.top };
  callDrag.setPointerCapture(event.pointerId);
});
callDrag.addEventListener("pointermove", (event) => {
  if (!dragOrigin) return;
  const maxLeft = Math.max(8, window.innerWidth - callCard.offsetWidth - 8);
  const maxTop = Math.max(8, window.innerHeight - callCard.offsetHeight - 8);
  const left = Math.min(maxLeft, Math.max(8, dragOrigin.left + (event.clientX - dragOrigin.x)));
  const top = Math.min(maxTop, Math.max(8, dragOrigin.top + (event.clientY - dragOrigin.y)));
  callCard.style.left = `${left}px`;
  callCard.style.top = `${top}px`;
  callCard.style.right = "auto";
  callCard.style.bottom = "auto";
});
const endDrag = () => { dragOrigin = null; };
callDrag.addEventListener("pointerup", endDrag);
callDrag.addEventListener("pointercancel", endDrag);

callMini.addEventListener("click", () => {
  const mini = callCard.classList.toggle("mini");
  callMini.setAttribute("aria-expanded", String(!mini));
});
window.addEventListener("resize", () => {
  if (callCard.hidden || !callCard.style.left) return;
  const maxLeft = Math.max(8, window.innerWidth - callCard.offsetWidth - 8);
  const maxTop = Math.max(8, window.innerHeight - callCard.offsetHeight - 8);
  callCard.style.left = `${Math.min(maxLeft, Math.max(8, parseFloat(callCard.style.left) || 8))}px`;
  callCard.style.top = `${Math.min(maxTop, Math.max(8, parseFloat(callCard.style.top) || 8))}px`;
});

setInterval(() => {
  if (document.hidden) return;
  if (activeCall?.phase === "active" && activeCall.since_ms) {
    callTimer.textContent = formatCallTime(Date.now() - activeCall.since_ms);
  }
}, 1000);

callToggle.addEventListener("click", (event) => {
  if (!event.isTrusted) return;
  problem(null);
  if (activeCall && activeCall.phase !== "error") {
    void invoke("call_stop").catch(problem);
  } else {
    void invoke("call_start").catch(problem);
  }
});
callMute.addEventListener("click", (event) => {
  if (!event.isTrusted || !activeCall) return;
  void invoke<boolean>("call_mute", { muted: !activeCall.muted }).catch(problem);
});
callEnd.addEventListener("click", (event) => {
  if (!event.isTrusted) return;
  void invoke("call_stop").catch(problem);
});

void listen<CallView | null>("call://state", (event) => renderCall(event.payload), { target });
void invoke<CallView | null>("call_state").then(renderCall).catch(() => {});
// Coalesce streaming frames with queued snapshots (throttled to ~65ms while
// actively streaming so WebKitGTK doesn't rebuild the reply DOM 60 times/sec),
// but apply session switches and non-streaming updates immediately.
const STREAM_THROTTLE_MS = 65;
let queued: View | null = null;
let paintFrame = 0;
let paintTimer = 0;
let lastStreamPaint = 0;

function cancelQueuedPaint() {
  queued = null;
  if (paintFrame) {
    cancelAnimationFrame(paintFrame);
    paintFrame = 0;
  }
  if (paintTimer) {
    window.clearTimeout(paintTimer);
    paintTimer = 0;
  }
}

function flushQueuedPaint() {
  if (paintFrame) return;
  paintFrame = requestAnimationFrame(() => {
    paintFrame = 0;
    const next = queued;
    queued = null;
    if (next) {
      lastStreamPaint = Date.now();
      show(next);
    }
  });
}

void listen<View>("chat://state", ({ payload }) => {
  const isStreaming = Boolean(payload.prefix) || payload.messages.some((m) => !m.done);
  const messages = streamMessages(queued ?? view, payload);
  if (!messages) return; // Stale frame during a switch. Full snapshots own navigation.
  payload.messages = messages;
  if (!view || payload.session !== view.session) {
    cancelQueuedPaint();
    show(payload);
    return;
  }
  queued = payload;
  if (!isStreaming) {
    if (paintTimer) {
      window.clearTimeout(paintTimer);
      paintTimer = 0;
    }
    flushQueuedPaint();
    return;
  }
  const wait = STREAM_THROTTLE_MS - (Date.now() - lastStreamPaint);
  if (wait <= 0) {
    if (paintTimer) {
      window.clearTimeout(paintTimer);
      paintTimer = 0;
    }
    flushQueuedPaint();
  } else if (!paintTimer && !paintFrame) {
    paintTimer = window.setTimeout(() => {
      paintTimer = 0;
      flushQueuedPaint();
    }, wait);
  }
}, { target });
void listen("chat://compose", () => void join().catch(problem), { target });
void listen("chat://toggle-mic", () => toggleDictation(), { target });
void listen<Parameters<typeof heard>[0]>("dictation://text", (event) => heard(event.payload), { target });
void listen<Parameters<typeof onDictationPhase>[0]>("dictation://state", (event) => onDictationPhase(event.payload), { target });
void listen<Parameters<typeof onDictationLevel>[0]>("dictation://level", (event) => onDictationLevel(event.payload), { target });
// A sign-in finished (nothing) or was refused (why).
void listen<string | null>(
  "chat://signin",
  (event) => {
    if (event.payload) return signInStatus(event.payload, true);
    signInStatus("");
    dismissedMemoryError = null;
    cancelQueuedPaint();
    flushDraft();
    view = null;
    replyTo = null;
    quoted = "";
    quote.hidden = true;
    clearMedia();
    fenced = null;
    lastActivitySig = "";
    lastSteps = [];
    closeViewer(false);
    clearPreviews();
    nearby.disconnect();
    for (const timer of stateTimers.values()) clearTimeout(timer);
    stateTimers.clear();
    widgetStates.clear();
    widgetSent.clear();
    unfolded.clear();
    previousLog = null;
    dayNodes.clear();
    drawn.clear();
    log.replaceChildren();
    tidyFrames();
    liveFrames.clear();
    stepNodes.clear();
    resetActivity();
    chats.reset();
    void join().catch(problem);
  },
  { target },
);
void join().catch(problem);
box.focus();
