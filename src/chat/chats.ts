// Conversations: the list in the header, starting, naming and deleting side
// chats, and searching what was said.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";
import { createPicker } from "./picker";

type Session = { id: string; title: string | null; unread: number | null };
type Hit = {
  snippet: string;
  role: string;
  at_ms: number | null;
  message_id: string | null;
  session: string | null;
  title: string | null;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** A question over the page, since the webview has no prompt of its own. */
function ask(title: string, about: string, action: string, value: string | null): Promise<string | null> {
  const dialog = $<HTMLDialogElement>("ask");
  const input = dialog.querySelector("input")!;
  const confirm = dialog.querySelector<HTMLButtonElement>("button[value=ok]")!;
  dialog.querySelector("h3")!.textContent = title;
  dialog.querySelector("p")!.textContent = about;
  input.hidden = value === null;
  input.value = value ?? "";
  confirm.textContent = action;
  confirm.classList.toggle("danger", value === null);
  dialog.returnValue = "";
  dialog.showModal();
  if (value === null) dialog.querySelector<HTMLButtonElement>("button[value=cancel]")!.focus();
  else input.select();
  return new Promise((resolve) =>
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok" ? input.value.trim() : null), { once: true }),
  );
}

export function createChats(
  current: () => string | null,
  jump: (session: string | null, messageId: string | null) => void,
  problem: (e: unknown) => void,
) {
  const picker = $("chat-picker");
  const button = $<HTMLButtonElement>("chats-button");
  const label = $<HTMLSpanElement>("chats-label");
  const menu = $<HTMLDivElement>("chats-menu");
  const chatPicker = createPicker(picker, button, menu);
  const rename = $<HTMLButtonElement>("chat-rename");
  const remove = $<HTMLButtonElement>("chat-delete");
  let sessions: Session[] = [];

  /** Rename and delete are for side chats only. */
  function show() {
    const session = current() ?? "";
    if (session && !sessions.some((s) => s.id === session)) {
      sessions.push({ id: session, title: null, unread: null });
    }
    const items = [{ id: "", title: "Main chat" }, ...sessions.map((s) => ({ id: s.id, title: s.title || "New chat" }))];
    const key = JSON.stringify(items.map((i) => [i.id, i.title]));
    if (menu.dataset.key !== key) {
      menu.dataset.key = key;
      menu.replaceChildren(
        ...items.map((item) => {
          const row = document.createElement("button");
          row.type = "button";
          row.role = "menuitemradio";
          row.dataset.session = item.id;
          const name = document.createElement("b");
          name.textContent = item.title;
          row.append(name);
          row.addEventListener("click", (event) => {
            if (!event.isTrusted) return;
            chatPicker.setOpen(false);
            void go(item.id || null);
          });
          return row;
        }),
      );
    }
    for (const row of menu.querySelectorAll<HTMLButtonElement>("button")) {
      row.setAttribute("aria-checked", String(row.dataset.session === session));
    }
    label.textContent = items.find((i) => i.id === session)?.title ?? "Main chat";
    rename.hidden = remove.hidden = !session;
  }

  async function load() {
    sessions = await invoke<Session[]>("chat_sessions");
    show();
  }

  const go = (session: string | null) => invoke("chat_switch", { session }).catch(problem);

  button.addEventListener("focus", () => void load().catch(problem));
  $("chat-new").addEventListener("click", () => {
    invoke("chat_new").then(() => void load().catch(() => {}), problem);
  });
  rename.addEventListener("click", async () => {
    const session = current();
    if (!session) return;
    const old = sessions.find((s) => s.id === session)?.title ?? "";
    const title = await ask("Rename chat", "Give this chat a name you will recognise.", "Rename", old);
    if (title) invoke("chat_rename", { session, title }).then(() => load(), problem);
  });
  remove.addEventListener("click", async (event) => {
    const session = current();
    if (!session || !event.isTrusted) return;
    const title = sessions.find((s) => s.id === session)?.title || "this chat";
    const sure = await ask("Delete chat?", `“${title}” and its messages will be deleted for good.`, "Delete", null);
    if (sure === null) return;
    invoke("chat_delete", { session }).then(() => load(), problem);
  });

  const panel = $("search");
  const query = $<HTMLInputElement>("search-box");
  const results = $("search-results");
  let asked = 0;
  let timer = 0;

  function close() {
    panel.hidden = true;
  }
  function open() {
    panel.hidden = false;
    query.select();
    query.focus();
  }

  function draw(hits: Hit[]) {
    if (!hits.length) return results.replaceChildren(el("p", "note", "Nothing found."));
    results.replaceChildren(
      ...hits.map((hit) => {
        const row = el("button", "hit");
        row.type = "button";
        const head = el("span", "hit-head");
        const when = hit.at_ms ? new Date(hit.at_ms).toLocaleDateString([], { month: "short", day: "numeric" }) : "";
        head.append(
          el("b", "", hit.role === "user" ? "You" : "Muse"),
          el("span", "", [hit.session ? hit.title || "Side chat" : "Main chat", when].filter(Boolean).join(" · ")),
        );
        // The server marks matches with tags; show them as plain text.
        row.append(head, el("span", "hit-text", (hit.snippet ?? "").replace(/<\/?\w+>/g, "")));
        row.addEventListener("click", () => {
          close();
          jump(hit.session, hit.message_id);
        });
        return row;
      }),
    );
  }

  query.addEventListener("input", () => {
    clearTimeout(timer);
    const text = query.value.trim();
    const turn = ++asked;
    if (text.length < 2) return results.replaceChildren();
    timer = window.setTimeout(() => {
      results.replaceChildren(el("p", "note", "Searching…"));
      invoke<Hit[]>("chat_search", { query: text }).then(
        (hits) => turn === asked && draw(hits),
        (e) => turn === asked && results.replaceChildren(el("p", "note", `Could not search: ${e}`)),
      );
    }, 300);
  });
  $("chat-search").addEventListener("click", () => (panel.hidden ? open() : close()));
  $("search-close").addEventListener("click", close);
  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") close();
    if (event.key === "f" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      open();
    }
  });

  return { load, show, close };
}
