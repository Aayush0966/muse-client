// The light chat: a message list and a box. The Rust side talks to Muse and
// sends the whole state when something changes; only changed messages are
// redrawn.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { el, markdown } from "./markdown";
import "./chat.css";

type File = { path: string; kind: "image" | "audio" | "video" | "file"; name: string; bytes: number | null };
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
type Decision = { kind: string; label: string; scope: string | null };
type Approval = { id: string; title: string; summary: string; details: [string, string][]; options: Decision[] };
type View = {
  session: string | null;
  messages: Message[];
  approvals: Approval[];
  connection: "connecting" | "online" | "offline";
  error: string | null;
  name: string | null;
  working: boolean;
  more: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const scroller = $("scroll");
const log = $("log");
const box = $<HTMLTextAreaElement>("box");
const chats = $<HTMLSelectElement>("chats");
const quote = $("quote");

let view: View | null = null;
let replyTo: Message | null = null;
/** Sent but not yet in the history. */
let pending: { text: string; after: number }[] = [];
const drawn = new Map<number, { key: string; node: HTMLElement }>();
const files = new Map<string, Promise<string>>();
/** Reading the newest messages, so stay there as pictures arrive. */
let stuck = true;
scroller.addEventListener("scroll", () => {
  stuck = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
});

function problem(text: unknown) {
  const node = $("problem");
  node.textContent = text ? String(text) : "";
  node.hidden = !text;
}

const open = (url: string) => {
  const command = url.startsWith("sandbox://") ? invoke("chat_save", { path: url }) : invoke("chat_open", { url });
  command.catch(problem);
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
        (e) => img.replaceWith(el("span", "faint", `Could not show ${img.alt}: ${e}`)),
      );
    }
  },
  { root: scroller, rootMargin: "300px" },
);

const size = (n: number | null) =>
  n === null ? "" : n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`;

function fileView(file: File): HTMLElement {
  const wrap = el("figure", file.kind);
  const save = el("button", "quiet", "Save");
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
  caption.append(el("span", "name", file.name), el("span", "faint", size(file.bytes)), save);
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
  const meta = [card.status, card.url && host(card.url)].filter(Boolean).join(" · ");
  if (meta) node.append(el("span", "faint", meta));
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
  node.title = message.at_ms ? new Date(message.at_ms).toLocaleString() : "";
  const quoted = message.reply_to ? byId.get(message.reply_to) : undefined;
  if (quoted?.text) node.append(el("blockquote", "quoted", quoted.text.slice(0, 160)));
  if (message.push) node.append(el("span", "faint", "Sent on its own"));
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
  if (message.role === "assistant" && message.id && message.text) {
    const reply = el("button", "quiet reply", "Reply");
    reply.type = "button";
    reply.addEventListener("click", () => {
      replyTo = message;
      quote.querySelector("span")!.textContent = message.text.slice(0, 120);
      quote.hidden = false;
      box.focus();
    });
    node.append(reply);
  }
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
  for (const message of shown) {
    const label = message.at_ms ? day(message.at_ms) : previous;
    if (label !== previous) nodes.push(el("h4", "day", label));
    previous = label;
    const answer = answers.get(message.seq) ?? (pending[0]?.text ?? null);
    const key = JSON.stringify([message, answer]);
    let entry = drawn.get(message.seq);
    if (entry?.key !== key) {
      entry = { key, node: draw(message, answer, byId) };
      drawn.set(message.seq, entry);
    }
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
  $("working").hidden = !view.working;
  const name = view.name ?? "Muse";
  box.placeholder = `Message ${name}`;
  const empty = $("empty");
  empty.hidden = view.messages.length > 0 || pending.length > 0;
  empty.textContent = view.connection === "online" ? `Say hello to ${name}.` : "";
  const state = $("state");
  state.textContent = view.connection === "online" ? "" : view.connection === "offline" ? "Offline" : "Connecting…";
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
  view = next;
  render(first || switched);
}

async function loadChats() {
  const sessions = await invoke<{ id: string; title: string | null; unread: number | null }[]>("chat_sessions");
  const current = view?.session ?? "";
  chats.replaceChildren(new Option("Main chat", ""), ...sessions.map((s) => new Option(s.title || "Untitled chat", s.id)));
  chats.value = current;
}

async function join() {
  const { view: current, draft } = await invoke<{ view: View; draft: string | null }>("subscribe");
  show(current);
  if (draft !== null) {
    box.value = draft;
    grow();
    box.focus();
  }
}

function grow() {
  box.style.height = "auto";
  box.style.height = `${Math.min(box.scrollHeight, 180)}px`;
}

document.querySelector("form")!.addEventListener("submit", (event) => {
  event.preventDefault();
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

// Only this webview's events (the module that names it would triple the page).
const { label } = (window as unknown as { __TAURI_INTERNALS__: { metadata: { currentWebview: { label: string } } } })
  .__TAURI_INTERNALS__.metadata.currentWebview;
const target = { kind: "Webview" as const, label };
void listen<View>("chat://state", (event) => show(event.payload), { target });
void listen("chat://compose", () => void join().catch(problem), { target });
join().then(() => loadChats(), problem).catch(problem);
box.focus();
