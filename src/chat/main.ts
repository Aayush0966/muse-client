// The chat: a message list and a box. The Rust side talks to Muse and
// sends the whole state when something changes; only changed messages are
// redrawn.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "@fontsource-variable/figtree";
import "@fontsource-variable/newsreader";
import "@fontsource-variable/newsreader/wght-italic.css";
import { hueFor, STORAGE_ACCOUNTS } from "../storage";
import type { Account, Approval as LocalQuestion } from "../types";
import { htmlFrame, mountBlock, noteSent, onPrefs, prefsFor, prefsRevision, release, styleNote, sweep, type Host } from "../genui";
import { mountPrefsPanel } from "../genui/preferences/panel";
import { initTheme } from "../theme";
import { createAttachments, size, type Attachment } from "./attach";
import { createChats, type ChatTab } from "./chats";
import { copyButton, el, linksIn, markdown } from "./markdown";
import { createMentions, type Mention } from "./mention";
import { createPicker } from "./picker";
import { drawActivity, startClock, tasks } from "./activity";
import { stepsView, type Step } from "./steps";
import { extension, how, view as viewFile, type MuseFile } from "./viewer";
import "./chat.css";

initTheme();

type Card = { id: string | null; kind: string; title: string; subtitle: string | null; url: string | null; status: string | null };
type Message = {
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
  /** Skills and tools asked for with this message. */
  uses: string[];
  /** The app's instructions went with it. */
  intro: boolean;
  /** The app's answer to a tool request. */
  tool_result: string | null;
};
type Source = { id: string; label: string };
type Decision = { kind: string; label: string; scope: string | null };
type Approval = { id: string; title: string; summary: string; details: [string, string][]; options: Decision[] };
type ApprovalMode = "ask" | "routine" | "all";
/** Mirrors Turn and Shown in src-tauri/src/gateway/tally.rs. Characters only. */
type Turn = { input_chars: number; output_chars: number; tool_result_chars: number; tool_rounds: number; overhead_chars: number };
type ChatUsage = {
  total: Turn;
  last: Turn;
  messages: number;
  since_ms: number;
  context_chars: number;
  loaded: number;
  next_overhead_chars: number;
  estimated: boolean;
};
type View = {
  session: string | null;
  messages: Message[];
  approvals: Approval[];
  approval_mode: ApprovalMode;
  work_mode: boolean;
  connection: "connecting" | "online" | "offline" | "expired" | "signed_out";
  error: string | null;
  name: string | null;
  avatar: string | null;
  working: boolean;
  more: boolean;
  status?: { text: string; emoji: string | null } | null;
  activity?: Step[];
  local?: LocalQuestion[];
  usage?: ChatUsage | null;
  /** SSH access is on and this chat is in Work mode. */
  ssh?: boolean;
  /** Every chat open in this account, for the tab strip. */
  tabs?: ChatTab[];
  /** This chat is temporary: nothing kept, deleted when closed. */
  temporary?: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const scroller = $("scroll");
const log = $("log");
const box = $<HTMLTextAreaElement>("box");
const quote = $("quote");
const modeButton = $<HTMLButtonElement>("mode-button");
const modeLabel = $<HTMLSpanElement>("mode-label");
const modeMenu = $<HTMLDivElement>("mode-menu");
let changingApproval: Promise<void> | null = null;

// Only this webview's events and account (the module that names it would
// triple the page).
const { label } = (window as unknown as { __TAURI_INTERNALS__: { metadata: { currentWebview: { label: string } } } })
  .__TAURI_INTERNALS__.metadata.currentWebview;

/** This account's id: the genui engine keeps its caches and saved state apart by it. */
const accountId = label.replace(/^muse-/, "");

let view: View | null = null;
/** The name the user gave this account. */
let account = "";
/** The user's other accounts, to pass a reply on to. */
let others: Account[] = [];
const museName = () => view?.name || account || "Muse";

/** Take this account's colour and name from the interface's account list. */
function identify() {
  let accounts: Account[] = [];
  try {
    accounts = JSON.parse(localStorage.getItem(STORAGE_ACCOUNTS) ?? "[]") as Account[];
  } catch {
    // Keep the neutral colour.
  }
  const id = label.replace(/^muse-/, "");
  const mine = accounts.find((a) => a.id === id);
  others = accounts.filter((a) => a.id !== id);
  if (mine) {
    account = mine.label;
    document.documentElement.style.setProperty("--hue", hueFor(accounts, id));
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
    } else mark.textContent = muse.charAt(0).toUpperCase();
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
type Pending = { text: string; after: number; files: Attachment[]; uses: string[] };
let pending: Pending[] = [];
const drawn = new Map<number, { key: string; node: HTMLElement }>();
const files = new Map<string, Promise<string>>();
/** Reading the newest messages, so stay there as pictures arrive. */
let stuck = true;
scroller.addEventListener(
  "scroll",
  () => {
    const below = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    stuck = below < 80;
    $("jump").hidden = below < 500;
  },
  { passive: true },
);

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

/** /ssh, /ssh on, /ssh off: handled here, never sent to Muse. */
const SSH_COMMAND = /^\/ssh(?:\s+(on|off))?$/i;
function sshCommand(text: string): boolean {
  const found = SSH_COMMAND.exec(text.trim());
  if (!found) return false;
  const on = found[1] ? found[1].toLowerCase() === "on" : null;
  box.value = "";
  // Saves the empty draft, resizes, and closes the skill menu "/" opened.
  box.dispatchEvent(new Event("input"));
  invoke<string>("chat_ssh", { on }).then(notice, problem);
  return true;
}

const open = (url: string) => {
  if (!url.startsWith("sandbox://")) return void invoke("chat_open", { url }).catch(problem);
  const name = decodeURIComponent(url.split(/[?#]/)[0].split("/").pop() || "file");
  const file: MuseFile = { path: url, kind: "file", name, bytes: null };
  if (how(file) === null) return void invoke("chat_save", { path: url }).catch(problem);
  void viewFile(file, problem);
};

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
  problem(null);
  render(true);
  try {
    if (changingApproval) {
      await changingApproval;
      if (view?.session !== session) throw new Error("The active chat changed before the message was sent.");
    }
    // How the user wants replies to look rides along, hidden from the chat.
    const note = styleNote(accountId, session);
    await invoke("send_message", {
      message: note ? `${text}\n\n${note}` : text,
      inReplyTo,
      files: attached.map(({ name, mime, data }) => ({ name, mime, data })),
      mentions,
    });
    if (note) noteSent(accountId, session);
    return true;
  } catch (e) {
    pending = pending.filter((p) => p !== entry);
    problem(e);
    render();
    return false;
  }
}

/** What a generated interface in one message may reach: the chat, nothing else. */
function uiHost(message: Message): Host {
  const session = view?.session ?? null;
  const id = message.id || String(message.seq);
  return {
    account: accountId,
    session,
    message: id,
    mode: "chat",
    open,
    loadFile: (path) => load(path),
    viewFile: (path) => open(path),
    send: (text, replyTo) => send(text, replyTo ?? (message.id || null)),
    resized: () => {
      if (stuck) scroller.scrollTop = scroller.scrollHeight;
    },
    notice,
    canAct: true,
    pin: (info) =>
      invoke<boolean>("genui_pin", { session, message: id, index: info.index, title: info.title, source: info.source, state: info.state }).then(
        () => true,
        (e) => (problem(e), false),
      ),
  };
}

/** A file's bytes as an object URL, fetched once. */
function load(path: string): Promise<string> {
  let url = files.get(path);
  if (!url) {
    url = invoke<ArrayBuffer>("chat_file", { path }).then((bytes) => {
      const type = /\.svg$/i.test(path) ? "image/svg+xml" : "";
      return URL.createObjectURL(new Blob([bytes], { type }));
    });
    url.catch(() => files.delete(path));
    files.set(path, url);
  }
  return url;
}

// Pictures load when they scroll near.
const nearby = new IntersectionObserver(
  (entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      nearby.unobserve(entry.target);
      const img = entry.target as HTMLImageElement;
      load(img.dataset.path!).then(
        (url) => (img.src = url),
        (e) => img.replaceWith(el("span", "missing", `Could not show ${img.alt}: ${e}`)),
      );
    }
  },
  { root: scroller, rootMargin: "300px" },
);

/** File kinds whose contents copy to the clipboard as text or an image. */
const COPY_IMAGE: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
};

function copyable(file: MuseFile): boolean {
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
    await navigator.clipboard.writeText(new TextDecoder().decode(bytes));
  }
}

function fileView(file: MuseFile): HTMLElement {
  const wrap = el("figure", file.kind);
  const save = el("button", "", "Save");
  save.type = "button";
  save.addEventListener("click", () => {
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
  const label = el("span", "name", file.name);
  caption.append(label, el("span", "faint", size(file.bytes)));
  if (how(file) !== null) {
    const look = el("button", "look", "View");
    look.type = "button";
    look.setAttribute("aria-label", `View ${file.name}`);
    look.addEventListener("click", (event) => {
      if (event.isTrusted) void viewFile(file, problem);
    });
    caption.append(look);
    // The whole card opens the file, same as View. Buttons and media keep
    // their own actions, so a click from inside one does not open it.
    wrap.classList.add("openable");
    wrap.addEventListener("click", (event) => {
      if (!event.isTrusted || (event.target as HTMLElement).closest("button, audio, video")) return;
      void viewFile(file, problem);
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
    const img = el("img");
    img.alt = file.name;
    img.addEventListener("load", () => {
      if (stuck) scroller.scrollTop = scroller.scrollHeight;
    });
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
  wrap.append(caption);
  return wrap;
}

const host = (url: string) => {
  try {
    return new URL(url).host.replace(/^www\./, "");
  } catch {
    return url;
  }
};

function cardView(card: Card): HTMLElement {
  const node = el(card.url ? "button" : "div", "card");
  const head = el("span", "card-title", card.title);
  node.append(head);
  if (card.subtitle) node.append(el("span", "card-sub", card.subtitle));
  const facts = [card.status, card.url && host(card.url)].filter((f): f is string => !!f);
  if (facts.length) {
    const meta = el("span", "card-meta");
    meta.append(...facts.map((f) => el("span", "", f)));
    node.append(meta);
  }
  if (card.url) {
    (node as HTMLButtonElement).type = "button";
    node.title = card.url;
    node.addEventListener("click", () => open(card.url!));
  }
  return node;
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

function draw(message: Message, answer: string | null, byId: Map<string, Message>): HTMLElement {
  const node = el("article", `${message.role}${message.done ? "" : " draft"}`);
  const quoted = message.reply_to ? byId.get(message.reply_to) : undefined;
  if (quoted?.text) node.append(el("blockquote", "quoted", quoted.text.slice(0, 160)));
  if (message.push) node.append(el("span", "note", `${museName()} wrote first`));
  if (message.uses?.length) node.append(usesView(message.uses));
  if (message.role === "assistant" && message.text) node.append(msgHead());
  let links: string[] = [];
  if (message.text) {
    const body = el("div", "body");
    if (message.role === "assistant") {
      // Only a finished-or-streaming assistant message may carry muse-ui blocks;
      // a user's message, a quote and a tool result never reach this branch.
      const host = uiHost(message);
      body.append(markdown(message.text, open, (index, source, complete) => mountBlock(host, index, source, complete)));
    }
    else body.textContent = message.text;
    links = linksIn(body);
    node.append(body);
  }
  for (const file of message.files) node.append(fileView(file));
  if (message.card) node.append(cardView(message.card));
  if (message.html !== null) {
    // Interactive HTML: scripts run in a sandbox with no access to the
    // app, the chat, or the user's files. The widget reports its height.
    node.append(htmlFrame(message.html, { allowed: prefsFor(accountId, view?.session ?? null).html, resized: () => {
      if (stuck) scroller.scrollTop = scroller.scrollHeight;
    } }));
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
  if (message.intro) {
    const note = el("span", "note", "Sent with this app's instructions");
    note.title = `${museName()} was told how to open sites and use tools here. It also shows on muse.ai.`;
    node.append(note);
  }
  const meta = el("div", "meta");
  if (message.at_ms) {
    meta.append(el("time", "", new Date(message.at_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })));
  }
  if (message.text) meta.append(copyButton(message.text));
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
  if (message.role === "assistant" && message.id && message.text) {
    const reply = el("button", "", "Reply");
    reply.type = "button";
    reply.addEventListener("click", () => {
      replyTo = message;
      quote.querySelector("span")!.textContent = message.text.slice(0, 120);
      quote.hidden = false;
      box.focus();
    });
    meta.append(reply);
  }
  if (message.role === "assistant" && message.text) {
    for (const other of others) {
      const pass = el("button", "", `Send to ${other.label}`);
      pass.type = "button";
      pass.title = `Put this in ${other.label}'s message box`;
      pass.addEventListener("click", (event) => {
        if (!event.isTrusted) return;
        const quoted = `From my other Muse, ${museName()}:\n\n${message.text.slice(0, 8000)}\n\n`;
        invoke("chat_forward", { to: other.id, message: quoted }).catch(problem);
      });
      meta.append(pass);
    }
  }
  node.append(meta);
  return node;
}

function usesView(titles: string[]): HTMLElement {
  const row = el("div", "used");
  row.append(...titles.map((title) => el("span", "", title)));
  return row;
}

/** Who said it, above an assistant reply's card. */
function msgHead(): HTMLElement {
  const head = el("div", "msg-head");
  const mark = el("span", "mark");
  if (portrait) {
    const img = el("img");
    img.alt = "";
    img.src = portrait;
    mark.append(img);
  } else {
    mark.textContent = museName().slice(0, 1);
  }
  head.append(mark, el("span", "", museName()));
  return head;
}

const day = (ms: number) => new Date(ms).toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" });

/** Runs of tool steps, kept so what is unfolded stays so. */
const stepNodes = new Map<string, { key: string; node: HTMLElement }>();
const dayNodes = new Map<string, HTMLElement>();
const unfolded = new Set<string>();

/** Put `nodes` in the log, moving only what moved, so players keep playing. */
function place(nodes: Node[]) {
  nodes.forEach((node, i) => {
    if (log.childNodes[i] !== node) log.insertBefore(node, log.childNodes[i] ?? null);
  });
  while (log.childNodes.length > nodes.length) log.lastChild!.remove();
}

function drawLog(messages: Message[], steps: Step[], more: boolean) {
  // A browser task is re-sent as it progresses; only the latest card stays.
  const latest = new Map<string, number>();
  for (const m of messages) if (m.card?.id) latest.set(m.card.id, m.seq);
  const ran = steps.filter((s) => s.source === "app").map((s) => s.at_ms);
  const shown = messages.filter((m) => {
    if (m.card?.id && latest.get(m.card.id) !== m.seq) return false;
    // The steps already say what was done; keep the answer only without them.
    if (m.tool_result !== null) return !ran.some((at) => at <= m.at_ms && m.at_ms - at < 5 * 60_000);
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
  const queue = steps.filter((s) => s.at_ms >= from).sort((a, b) => a.at_ms - b.at_ms);
  const nodes: Node[] = [];
  const groups = new Set<string>();
  let previous = "";
  let speaker = "";
  const date = (ms: number) => {
    const text = ms ? day(ms) : previous;
    if (text === previous) return;
    let node = dayNodes.get(text);
    if (!node) dayNodes.set(text, (node = el("h4", "day", text)));
    nodes.push(node);
    previous = text;
    speaker = "";
  };
  const stepsBefore = (ms: number) => {
    const run: Step[] = [];
    while (queue.length && queue[0].at_ms <= ms) run.push(queue.shift()!);
    if (!run.length) return;
    date(run[0].at_ms);
    const id = run[0].id;
    const key = JSON.stringify(run);
    let entry = stepNodes.get(id);
    if (entry?.key !== key) stepNodes.set(id, (entry = { key, node: stepsView(run, unfolded) }));
    groups.add(id);
    nodes.push(entry.node);
    speaker = "";
  };
  for (const message of shown) {
    if (message.at_ms) stepsBefore(message.at_ms - 1);
    date(message.at_ms);
    const answer = answers.get(message.seq) ?? (pending[0]?.text || null);
    const key = JSON.stringify([message, answer, prefsRevision()]);
    let entry = drawn.get(message.seq);
    if (entry?.key !== key) {
      const node = message.tool_result === null ? draw(message, answer, byId) : resultView(message.tool_result);
      entry = { key, node };
      drawn.set(message.seq, entry);
    }
    entry.node.dataset.id = message.id;
    entry.node.classList.toggle("follow", message.role === speaker);
    speaker = message.role;
    nodes.push(entry.node);
  }
  stepsBefore(Infinity);
  for (const entry of pending) {
    let node = pendingNodes.get(entry);
    if (!node) pendingNodes.set(entry, (node = sendingView(entry)));
    nodes.push(node);
  }
  place(nodes);
  const present = new Set(shown.map((m) => m.seq));
  for (const seq of drawn.keys()) if (!present.has(seq)) drawn.delete(seq);
  // Widgets of messages no longer in the list stop their timers and polling.
  sweep(accountId, view?.session ?? null, new Set(shown.map((m) => m.id || String(m.seq))));
  for (const id of stepNodes.keys()) if (!groups.has(id)) stepNodes.delete(id);
}

function resultView(result: string): HTMLElement {
  const node = el("article", "assistant result");
  const details = el("details");
  details.append(el("summary", "", "The app sent a tool result to Muse"), el("pre", "", result));
  node.append(details);
  return node;
}

const pendingNodes = new WeakMap<Pending, HTMLElement>();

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
  node.append(el("span", "note", entry.files.length ? "Uploading…" : "Sending…"));
  return node;
}

/** A tool on this computer wants a yes or no. */
function questionView(question: LocalQuestion): HTMLElement {
  const node = el("section", "approval");
  node.append(el("strong", "", `${museName()} wants to run: ${question.title}`), el("pre", "", question.detail));
  const row = el("div", "choices");
  const answer = (label: string, allow: boolean, always: boolean) => {
    const button = el("button", `chip${allow && !always ? " allow" : ""}`, label);
    button.type = "button";
    button.addEventListener("click", (event) => {
      // Only a real click: a script driving this page cannot approve.
      if (!event.isTrusted) return;
      row.querySelectorAll("button").forEach((b) => (b.disabled = true));
      invoke("chat_local_decide", { request: question.id, allow, always }).catch(problem);
    });
    row.append(button);
  };
  answer("Allow once", true, false);
  if (question.always) answer("Always allow", true, true);
  // Only this exact command, until the app restarts (shell.rs).
  if (question.session) answer("Allow this exact command for this session", true, true);
  answer("Don't allow", false, false);
  node.append(row);
  return node;
}

function drawApprovals(approvals: Approval[], questions: LocalQuestion[]) {
  const holder = $("approvals");
  const key = JSON.stringify([approvals, questions]);
  if (holder.dataset.key === key) return;
  holder.dataset.key = key;
  holder.replaceChildren(
    ...questions.map(questionView),
    ...approvals.map((approval) => {
      const node = el("section", "approval");
      node.append(el("strong", "", approval.title));
      if (approval.summary) node.append(el("p", "", approval.summary));
      const list = el("dl");
      for (const [label, value] of approval.details) list.append(el("dt", "", label), el("dd", "", value));
      node.append(list);
      const row = el("div", "choices");
      for (const option of approval.options) {
        // Only the one-time yes stands out; wider ones are a deliberate pick.
        const button = el("button", `chip${option.kind === "allow_once" ? " allow" : ""}`, option.label);
        button.type = "button";
        button.addEventListener("click", (event) => {
          // Only a real click: a script driving this page cannot approve.
          if (!event.isTrusted) return;
          row.querySelectorAll("button").forEach((b) => (b.disabled = true));
          invoke("chat_decide", { approval: approval.id, kind: option.kind, scope: option.scope }).catch((e) => {
            row.querySelectorAll("button").forEach((b) => (b.disabled = false));
            problem(e);
          });
        });
        row.append(button);
      }
      node.append(row);
      return node;
    }),
  );
}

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
  signInStatus("Finish signing in, in the window that opened.");
  invoke("chat_sign_in_web").catch((e) => signInStatus(String(e), true));
});

function render(toEnd = false) {
  if (!view) return;
  const atEnd = toEnd || scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  const fromBottom = scroller.scrollHeight - scroller.scrollTop;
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
  drawLog(view.messages, view.activity ?? [], view.more);
  drawApprovals(view.approvals, view.local ?? []);
  $("older").hidden = !view.more;
  name();
  const muse = museName();
  $("thread").classList.toggle("busy", view.working);
  $("temp-banner").hidden = !view.temporary;
  document.body.classList.toggle("temporary", !!view.temporary);
  $("working").hidden = !view.working;
  const running = view.activity?.find((s) => s.state === "running");
  const doing = view.local?.length
    ? `${muse} is waiting for your answer`
    : view.status
      ? [view.status.emoji, view.status.text].filter(Boolean).join(" ")
      : running
        ? `${muse} is using ${running.title}…`
        : `${muse} is working…`;
  // Only when it changes, or a screen reader would repeat it.
  if ($("doing").textContent !== doing) $("doing").textContent = doing;
  const asks = view.messages.filter((m) => m.role === "user" && m.tool_result === null && m.at_ms);
  drawActivity($("activity-list"), tasks(asks, view.activity ?? [], view.working), doing);
  const out = view.connection === "signed_out" || view.connection === "expired";
  const empty = $("empty");
  empty.hidden = out || view.messages.length > 0 || pending.length > 0;
  $("starters").hidden = view.connection !== "online";
  const [title, about] =
    view.connection === "online"
      ? [`Say hello to ${muse}`, "This is the start of your conversation."]
      : view.connection === "offline"
        ? [`Can't reach ${muse}`, "Check your connection. It will try again on its own."]
        : [`Connecting to ${muse}…`, "Fetching your conversation."];
  empty.querySelector("h2")!.textContent = title;
  empty.querySelector("p")!.textContent = about;
  drawSignIn(out, view.connection === "expired");
  const state = $("state");
  state.textContent = view.connection === "offline" ? "Offline" : view.connection === "connecting" ? "Connecting…" : "";
  state.title = view.error ?? "";
  if (view.connection === "offline" && view.error) problem(view.error);
  else if ($("problem").textContent === lastError) problem(null);
  lastError = view.error;
  scroller.scrollTop = atEnd ? scroller.scrollHeight : scroller.scrollHeight - fromBottom;
  seek();
}
/** A search result to scroll to once its chat is loaded. */
let wanted: { session: string | null; id: string; tries: number } | null = null;

function seek() {
  if (!wanted || view?.session !== wanted.session || !view.messages.length) return;
  const node = log.querySelector<HTMLElement>(`[data-id="${CSS.escape(wanted.id)}"]`);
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
function keepDraft() {
  // A temporary chat leaves nothing behind, not even a half-typed message.
  if (view?.temporary) return;
  const key = draftKey(view?.session ?? null);
  if (box.value) localStorage.setItem(key, box.value);
  else localStorage.removeItem(key);
}
let lastError: string | null = null;

const MODE_TEXT: Record<ApprovalMode, string> = {
  ask: "Ask every time",
  routine: "Approve routine tools",
  all: "Approve all in chat",
};
let currentMode: ApprovalMode = "ask";

const modePicker = createPicker($("approval-mode"), modeButton, modeMenu);
function modeOpen(open: boolean) {
  modePicker.setOpen(open);
}
function setModeUI(mode: ApprovalMode) {
  currentMode = mode;
  modeLabel.textContent = MODE_TEXT[mode];
  modeButton.dataset.mode = mode;
  for (const option of modeMenu.querySelectorAll<HTMLButtonElement>("[data-mode]")) {
    option.setAttribute("aria-checked", String(option.dataset.mode === mode));
  }
}
function setModeDisabled(disabled: boolean) {
  modeButton.disabled = disabled;
  if (disabled) modeOpen(false);
}
let workMode = true;
function setWorkUI(work: boolean) {
  workMode = work;
  $("work-label").textContent = work ? "Work" : "Chat";
  $("work-mode").setAttribute("aria-pressed", String(work));
  $("work-mode").classList.toggle("chat", !work);
}
$("work-mode").addEventListener("click", (event) => {
  if (!event.isTrusted || !view) return;
  const session = view.session;
  const work = !workMode;
  setWorkUI(work);
  invoke("chat_work_mode", { session, work }).catch((error) => {
    setWorkUI(view?.work_mode ?? true);
    problem(error);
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

// How replies look. A change redraws what is shown; Muse is not asked again.
const displayPicker = createPicker($("display"), $<HTMLButtonElement>("display-button"), $("display-menu"));
mountPrefsPanel($("display-menu"), { account: accountId, session: () => view?.session ?? null });
onPrefs(() => {
  drawn.clear();
  if (view) render();
});
void displayPicker;

/** No real token counts exist: chars / 4, always shown with "est.". */
const tokens = (chars: number) => Math.ceil(chars / 4);
const count = (n: number) => (n < 1000 ? String(n) : `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}k`);
const usagePicker = createPicker($("usage"), $<HTMLButtonElement>("usage-button"), $("usage-menu"));
function drawUsage(usage: ChatUsage | null | undefined) {
  $("usage").hidden = !usage;
  if (!usage) return;
  const est = usage.estimated ? " est." : "";
  const spent = (t: Turn) => tokens(t.input_chars + t.output_chars);
  const next = tokens(usage.context_chars + usage.next_overhead_chars);
  $("usage-label").textContent = `${count(spent(usage.total))} tok · last ${count(spent(usage.last))} · next ~${count(next)}${est}`;
  const rows: [string, string][] = [];
  const turn = (title: string, t: Turn) => {
    rows.push([title, ""]);
    rows.push(["Sent (tokens" + est + ")", `${count(tokens(t.input_chars))} · ${count(t.input_chars)} chars`]);
    rows.push(["Received (tokens" + est + ")", `${count(tokens(t.output_chars))} · ${count(t.output_chars)} chars`]);
    rows.push(["Tool results", `${count(t.tool_result_chars)} chars`]);
    rows.push(["Tool rounds", String(t.tool_rounds)]);
    rows.push(["Intro and footer", `${count(t.overhead_chars)} chars`]);
  };
  turn(`This chat (${usage.messages} sent${usage.since_ms ? `, since ${new Date(usage.since_ms).toLocaleString()}` : ""})`, usage.total);
  turn("Last message", usage.last);
  rows.push(["Next message", ""]);
  rows.push([`Context (${usage.loaded} loaded messages)`, `${count(usage.context_chars)} chars`]);
  rows.push(["Intro and footer due", `${count(usage.next_overhead_chars)} chars`]);
  rows.push([`Next message (tokens${est})`, `~${count(next)}`]);
  $("usage-list").replaceChildren(
    ...rows.flatMap(([title, value]) =>
      value ? [el("dt", "", title), el("dd", "", value)] : [el("dt", "head", title)],
    ),
  );
}
$("usage-reset").addEventListener("click", (event) => {
  if (!event.isTrusted || !view) return;
  usagePicker.setOpen(false);
  invoke("chat_usage_reset", { session: view.session }).catch(problem);
});

function show(next: View) {
  const switched = view !== null && view.session !== next.session;
  const opened = view === null || switched;
  if (switched) {
    pending = [];
    release(accountId, view?.session ?? null);
    drawn.clear();
    stepNodes.clear();
    for (const url of files.values()) url.then(URL.revokeObjectURL, () => {});
    files.clear();
  }
  const first = !view?.messages.length;
  const expired = next.connection === "expired" && view !== null && view.connection !== "expired";
  if (opened || view?.approval_mode !== next.approval_mode) setModeUI(next.approval_mode);
  if (opened || view?.work_mode !== next.work_mode) setWorkUI(next.work_mode);
  setModeDisabled(changingApproval !== null || next.connection !== "online");
  drawUsage(next.usage);
  chats.drawTabs(next.tabs ?? []);
  $("ssh").hidden = !next.ssh;
  view = next;
  if (opened) {
    box.value = localStorage.getItem(draftKey(next.session)) ?? "";
    grow();
    chats.show();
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
  show(current);
  if (draft !== null) {
    box.value = draft;
    grow();
    box.focus();
  }
}

const attachments = createAttachments($("attachments"), () => grow(), problem);
const mentions = createMentions(box, $("mentions"), $("uses"), $<HTMLButtonElement>("use"), () => grow(), problem);
const picker = $<HTMLInputElement>("picker");
$("attach").addEventListener("click", () => picker.click());
picker.addEventListener("change", () => {
  void attachments.add([...(picker.files ?? [])]);
  picker.value = "";
  box.focus();
});

function grow() {
  $<HTMLButtonElement>("send").disabled =
    !attachments?.ready || (!box.value.trim() && !attachments.count && !mentions?.count);
  box.style.height = "auto";
  box.style.height = `${Math.min(box.scrollHeight, 180)}px`;
}

/** The text that was in the box when dictation began; null when not dictating. */
let dictating: { before: string; stopping: boolean } | null = null;
const mic = $<HTMLButtonElement>("mic");

function micState() {
  const live = dictating !== null && !dictating.stopping;
  mic.setAttribute("aria-pressed", String(live));
  mic.setAttribute("aria-label", live ? "Stop dictation" : "Dictate a message");
  mic.disabled = dictating?.stopping ?? false;
  box.placeholder = live ? "Listening… speak now, tap the mic to stop" : `Message ${museName()}`;
}

function stopDictation(keep = true) {
  if (!dictating) return;
  if (keep) dictating.stopping = true;
  else {
    box.value = dictating.before;
    dictating = null;
    grow();
  }
  micState();
  void invoke("dictate_stop").catch(problem);
}

mic.addEventListener("click", (event) => {
  // Only a real click opens the microphone.
  if (!event.isTrusted) return;
  if (dictating) return stopDictation();
  problem(null);
  dictating = { before: box.value, stopping: false };
  micState();
  box.focus();
  invoke("dictate_start").catch((e) => {
    dictating = null;
    micState();
    problem(e);
  });
});

function heard({ text, done, error }: { text: string; done: boolean; error: string | null }) {
  if (!dictating) return;
  const gap = dictating.before && !/\s$/.test(dictating.before) && text ? " " : "";
  box.value = dictating.before + gap + text;
  if (done) dictating = null;
  if (error) problem(error);
  else if (done && !text.trim()) notice("Didn't hear anything — check the microphone and try again.");
  micState();
  grow();
  box.scrollTop = box.scrollHeight;
}

box.addEventListener("keydown", (event) => {
  if (event.key === "Escape") stopDictation(false);
});

const composer = $<HTMLFormElement>("composer");
composer.addEventListener("submit", (event) => {
  event.preventDefault();
  if (dictating) {
    // What is on screen is what gets sent.
    stopDictation();
    dictating = null;
    micState();
  }
  if (sshCommand(box.value)) return;
  const text = box.value.trim();
  if (!attachments.ready || (!text && !attachments.count && !mentions.count)) return;
  const target = replyTo?.id ?? null;
  const cited = quoted;
  const files = attachments.take();
  const uses = mentions.take();
  box.value = "";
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
    // Give back what did not go.
    if (!box.value) box.value = text;
    attachments.put(files);
    mentions.put(uses);
    grow();
  });
});
box.addEventListener("input", () => {
  keepDraft();
  grow();
});
box.addEventListener("keydown", (event) => {
  // Before the skill menu, which "/ssh" would otherwise open and pick from.
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing && sshCommand(box.value)) {
    event.preventDefault();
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
  const stop = event.currentTarget as HTMLButtonElement;
  stop.disabled = true;
  invoke("chat_stop")
    .catch(problem)
    .finally(() => (stop.disabled = false));
});

$("temp-close").addEventListener("click", (event) => {
  const session = view?.session;
  if (!event.isTrusted || !view?.temporary || !session) return;
  invoke("chat_delete", { session }).catch(problem);
});

// Select words in a Muse reply to answer or ask about just that part.
const askSel = $("ask-sel");
let selectTimer = 0;
let selected: { message: Message; text: string } | null = null;
const hideAsk = () => {
  askSel.hidden = true;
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

// Open by default where there is room; the user's choice is remembered.
function showActivity(open: boolean) {
  document.body.classList.toggle("activity-open", open);
  $("activity-toggle").setAttribute("aria-expanded", String(open));
}
const activityChoice = localStorage.getItem("muse.activity");
showActivity(activityChoice ? activityChoice === "open" : window.innerWidth >= 820);
$("activity-toggle").addEventListener("click", () => {
  const open = !document.body.classList.contains("activity-open");
  localStorage.setItem("muse.activity", open ? "open" : "closed");
  showActivity(open);
});
startClock($("activity-list"));

$("jump").addEventListener("click", () => {
  scroller.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
});
window.addEventListener("storage", identify);
identify();
const target = { kind: "Webview" as const, label };
void listen<View>("chat://state", (event) => show(event.payload), { target });
void listen("chat://compose", () => void join().catch(problem), { target });
void listen<Parameters<typeof heard>[0]>("dictation://text", (event) => heard(event.payload), { target });
// A sign-in finished (nothing) or was refused (why).
void listen<string | null>(
  "chat://signin",
  (event) => {
    if (event.payload) return signInStatus(event.payload, true);
    signInStatus("");
    view = null;
    release(accountId);
    drawn.clear();
    stepNodes.clear();
    void join().then(chats.load).catch(problem);
  },
  { target },
);
join().then(() => chats.load(), problem).catch(problem);
box.focus();
