// The chat: a message list and a box. The Rust side talks to Muse and
// sends the whole state when something changes; only changed messages are
// redrawn.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "@fontsource-variable/figtree";
import "@fontsource-variable/newsreader";
import "@fontsource-variable/newsreader/wght-italic.css";
import { hueFor, STORAGE_ACCOUNTS } from "../storage";
import type { Account } from "../types";
import { copyButton, el, markdown } from "./markdown";
import { extension, how, view as viewFile, type MuseFile as File } from "./viewer";
import "./chat.css";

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
  files: File[];
  choices: { options: string[]; selected: string | null }[];
  card: Card | null;
  voices: string[];
  html: string | null;
};
type Source = { id: string; label: string };
type Decision = { kind: string; label: string; scope: string | null };
type Approval = { id: string; title: string; summary: string; details: [string, string][]; options: Decision[] };
type View = {
  session: string | null;
  messages: Message[];
  approvals: Approval[];
  connection: "connecting" | "online" | "offline" | "expired" | "signed_out";
  error: string | null;
  name: string | null;
  avatar: string | null;
  working: boolean;
  more: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const scroller = $("scroll");
const log = $("log");
const box = $<HTMLTextAreaElement>("box");
const chats = $<HTMLSelectElement>("chats");
const quote = $("quote");

// Only this webview's events and account (the module that names it would
// triple the page).
const { label } = (window as unknown as { __TAURI_INTERNALS__: { metadata: { currentWebview: { label: string } } } })
  .__TAURI_INTERNALS__.metadata.currentWebview;

let view: View | null = null;
/** The name the user gave this account. */
let account = "";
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
/** Sent but not yet in the history. */
let pending: { text: string; after: number }[] = [];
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
  node.textContent = text ? String(text) : "";
  node.hidden = !text;
}

const open = (url: string) => {
  if (!url.startsWith("sandbox://")) return void invoke("chat_open", { url }).catch(problem);
  const name = decodeURIComponent(url.split(/[?#]/)[0].split("/").pop() || "file");
  const file: File = { path: url, kind: "file", name, bytes: null };
  if (how(file) === null) return void invoke("chat_save", { path: url }).catch(problem);
  void viewFile(file, problem);
};

async function send(text: string, inReplyTo: string | null): Promise<boolean> {
  const entry = { text, after: view?.messages[view.messages.length - 1]?.seq ?? 0 };
  pending.push(entry);
  problem(null);
  render(true);
  try {
    await invoke("send_message", { message: text, inReplyTo });
    return true;
  } catch (e) {
    pending = pending.filter((p) => p !== entry);
    problem(e);
    render();
    return false;
  }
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

const size = (n: number | null) =>
  n === null ? "" : n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`;

function fileView(file: File): HTMLElement {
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
  }
  caption.append(save);
  if (file.kind === "image") {
    const img = el("img");
    img.alt = file.name;
    img.addEventListener("load", () => {
      if (stuck) scroller.scrollTop = scroller.scrollHeight;
    });
    img.addEventListener("click", () => void viewFile(file, problem));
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
  if (message.text) {
    const body = el("div", "body");
    if (message.role === "assistant") body.append(markdown(message.text, open));
    else body.textContent = message.text;
    node.append(body);
  }
  for (const file of message.files) node.append(fileView(file));
  if (message.card) node.append(cardView(message.card));
  if (message.html !== null) {
    // No scripts, no forms, no navigation: a picture made of HTML.
    const frame = el("iframe");
    frame.setAttribute("sandbox", "");
    frame.title = "Presentation from Muse";
    frame.srcdoc = message.html;
    node.append(frame);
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
    meta.append(el("time", "", new Date(message.at_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })));
  }
  if (message.text) meta.append(copyButton(message.text));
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
  node.append(meta);
  return node;
}

const day = (ms: number) => new Date(ms).toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" });

function drawLog(messages: Message[]) {
  // A browser task is re-sent as it progresses; only the latest card stays.
  const latest = new Map<string, number>();
  for (const m of messages) if (m.card?.id) latest.set(m.card.id, m.seq);
  const shown = messages.filter((m) => !m.card?.id || latest.get(m.card.id) === m.seq);
  const byId = new Map(shown.filter((m) => m.id).map((m) => [m.id, m]));
  // What the user said next answers a message's option buttons.
  const answers = new Map<number, string>();
  let next: string | null = null;
  for (let i = shown.length - 1; i >= 0; i--) {
    if (next !== null) answers.set(shown[i].seq, next);
    if (shown[i].role === "user") next = shown[i].text.trim();
  }
  const nodes: Node[] = [];
  let previous = "";
  let speaker = "";
  for (const message of shown) {
    const date = message.at_ms ? day(message.at_ms) : previous;
    if (date !== previous) {
      nodes.push(el("h4", "day", date));
      speaker = "";
    }
    previous = date;
    const answer = answers.get(message.seq) ?? (pending[0]?.text ?? null);
    const key = JSON.stringify([message, answer]);
    let entry = drawn.get(message.seq);
    if (entry?.key !== key) {
      entry = { key, node: draw(message, answer, byId) };
      drawn.set(message.seq, entry);
    }
    entry.node.classList.toggle("follow", message.role === speaker);
    speaker = message.role;
    nodes.push(entry.node);
  }
  for (const entry of pending) {
    const node = el("article", "user sending");
    node.append(el("div", "body", entry.text));
    nodes.push(node);
  }
  log.replaceChildren(...nodes);
  const present = new Set(shown.map((m) => m.seq));
  for (const seq of drawn.keys()) if (!present.has(seq)) drawn.delete(seq);
}

function drawApprovals(approvals: Approval[]) {
  const holder = $("approvals");
  const key = JSON.stringify(approvals);
  if (holder.dataset.key === key) return;
  holder.dataset.key = key;
  holder.replaceChildren(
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
    (p) => !view!.messages.some((m) => m.role === "user" && m.seq > p.after && m.text.trim() === p.text),
  );
  drawLog(view.messages);
  drawApprovals(view.approvals);
  $("older").hidden = !view.more;
  name();
  const muse = museName();
  $("thread").classList.toggle("busy", view.working);
  $("working").hidden = !view.working;
  $("working").textContent = `${muse} is working…`;
  const out = view.connection === "signed_out" || view.connection === "expired";
  const empty = $("empty");
  empty.hidden = out || view.messages.length > 0 || pending.length > 0;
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
}
let lastError: string | null = null;

function show(next: View) {
  const switched = view !== null && view.session !== next.session;
  if (switched) {
    pending = [];
    drawn.clear();
    for (const url of files.values()) url.then(URL.revokeObjectURL, () => {});
    files.clear();
  }
  const first = !view?.messages.length;
  const expired = next.connection === "expired" && view !== null && view.connection !== "expired";
  view = next;
  fetchPortrait(next.avatar);
  // The logins to offer come with a fresh subscription.
  if (expired) void join().catch(problem);
  render(first || switched);
}

async function loadChats() {
  const sessions = await invoke<{ id: string; title: string | null; unread: number | null }[]>("chat_sessions");
  const current = view?.session ?? "";
  chats.replaceChildren(new Option("Main chat", ""), ...sessions.map((s) => new Option(s.title || "Untitled chat", s.id)));
  chats.value = current;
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

function grow() {
  $<HTMLButtonElement>("send").disabled = !box.value.trim();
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
  box.placeholder = live ? "Listening…" : `Message ${museName()}`;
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
  micState();
  grow();
  box.scrollTop = box.scrollHeight;
}

box.addEventListener("keydown", (event) => {
  if (event.key === "Escape") stopDictation(false);
});

document.querySelector("form")!.addEventListener("submit", (event) => {
  event.preventDefault();
  if (dictating) {
    // What is on screen is what gets sent.
    stopDictation();
    dictating = null;
    micState();
  }
  const text = box.value.trim();
  if (!text) return;
  const target = replyTo?.id ?? null;
  box.value = "";
  grow();
  replyTo = null;
  quote.hidden = true;
  void send(text, target).then((sent) => {
    if (!sent && !box.value) {
      box.value = text;
      grow();
    }
  });
});
box.addEventListener("input", grow);
box.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    document.querySelector("form")!.requestSubmit();
  }
});
quote.querySelector("button")!.addEventListener("click", () => {
  replyTo = null;
  quote.hidden = true;
});
$("older").addEventListener("click", () => void invoke("get_history").catch(problem));
chats.addEventListener("focus", () => void loadChats().catch(problem));
chats.addEventListener("change", () => void invoke("chat_switch", { session: chats.value || null }).catch(problem));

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
    drawn.clear();
    void join().then(loadChats).catch(problem);
  },
  { target },
);
join().then(() => loadChats(), problem).catch(problem);
box.focus();
