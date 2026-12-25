// Conversations: the list in the header, starting, naming and deleting side
// chats, and searching what was said.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";
import { createPicker } from "./picker";

type Session = {
  id: string;
  title: string | null;
  unread: number | null;
  working?: boolean;
  open?: boolean;
  has_unread?: boolean;
  temporary?: boolean;
};

/** One open chat, as the backend's tab strip describes it. */
export type ChatTab = {
  session: string | null;
  title: string;
  working: boolean;
  phase?: "idle" | "working" | "waiting" | "reconnecting" | "error";
  unread: boolean;
  active: boolean;
  temporary?: boolean;
};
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
  let openTabs: ChatTab[] = [];

  // The tab strip: every chat open in this account, so a chat left working
  // in the background stays visible and one tap away. Built here because the
  // page markup is shared; it sits under the header and hides itself while
  // only one chat is open, leaving the single-chat page exactly as it was.
  const strip = document.createElement("nav");
  strip.id = "chat-tabs";
  strip.setAttribute("aria-label", "Open chats");
  strip.hidden = true;
  document.querySelector("header")?.after(strip);

  function dot(tab: ChatTab): HTMLSpanElement | null {
    const phase = tab.phase ?? (tab.working ? "working" : "idle");
    if (phase === "idle" && !tab.unread) return null;
    const mark = document.createElement("span");
    mark.className = phase !== "idle" ? "tab-dot working" : "tab-dot unread";
    mark.title =
      phase === "working" ? "Working" : phase === "waiting" ? "Waiting for your answer"
      : phase === "reconnecting" ? "Reconnecting" : phase === "error" ? "Sign-in problem" : "Unread";
    return mark;
  }

  function drawTabs(tabs: ChatTab[]) {
    openTabs = tabs;
    strip.hidden = tabs.length < 2;
    if (strip.hidden) return;
    const key = JSON.stringify(tabs.map((t) => [t.session, t.title, t.working, t.phase, t.unread, t.active, t.temporary]));
    if (strip.dataset.key === key) return;
    strip.dataset.key = key;
    strip.replaceChildren(
      ...tabs.map((tab, i) => {
        const row = document.createElement("button");
        row.type = "button";
        row.className = tab.temporary ? "chat-tab temporary" : "chat-tab";
        row.setAttribute("aria-current", String(tab.active));
        if (i < 9) row.title = `${tab.title} (Alt+${i + 1})`;
        const name = document.createElement("span");
        name.className = "chat-tab-name";
        name.textContent = tab.title;
        const mark = dot(tab);
        if (mark) row.append(mark);
        row.append(name);
        const shut = document.createElement("span");
        shut.className = "chat-tab-close";
        shut.textContent = "×";
        shut.title = tab.temporary ? "Close and delete this temporary chat" : "Close tab (chat is kept)";
        shut.addEventListener("click", (event) => {
          event.stopPropagation();
          if (!event.isTrusted) return;
          void invoke(tab.temporary && tab.session ? "chat_delete" : "chat_close", { session: tab.session }).catch(problem);
        });
        row.append(shut);
        row.addEventListener("click", (event) => {
          if (!event.isTrusted || tab.active) return;
          void go(tab.session);
        });
        return row;
      }),
    );
  }

  /** Rename and delete are for side chats only. */
  function show() {
    const session = current() ?? "";
    if (session && !sessions.some((s) => s.id === session)) {
      sessions.push({ id: session, title: null, unread: null });
    }
    const items = [
      { id: "", title: "Main chat", working: false, unread: false, temporary: false },
      ...sessions.map((s) => ({
        id: s.id,
        title: s.title || "New chat",
        working: !!s.working,
        unread: !!s.has_unread,
        temporary: !!s.temporary,
      })),
    ];
    const key = JSON.stringify(items.map((i) => [i.id, i.title, i.working, i.unread, i.temporary]));
    if (menu.dataset.key !== key) {
      menu.dataset.key = key;
      menu.replaceChildren(
        ...items.map((item) => {
          const row = document.createElement("button");
          row.type = "button";
          row.role = "menuitemradio";
          row.dataset.session = item.id;
          const name = document.createElement("b");
          name.textContent = item.temporary ? `🔒 ${item.title}` : item.title;
          const mark = dot({ session: item.id, title: item.title, working: item.working, unread: item.unread, active: false });
          if (mark) row.append(mark);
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
    rename.hidden = !session || !!items.find((i) => i.id === session)?.temporary;
    remove.hidden = !session;
  }

  async function load() {
    sessions = await invoke<Session[]>("chat_sessions");
    show();
  }

  const go = (session: string | null) => invoke("chat_switch", { session }).catch(problem);

  button.addEventListener("focus", () => void load().catch(problem));
  $("chat-temp").addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    invoke("chat_new_temporary").then(() => void load().catch(() => {}), problem);
  });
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
      return;
    }
    // Alt+1..9 switches open chat tabs inside this Muse (matches Rust on Linux, covers macOS/Windows).
    if (
      event.isTrusted &&
      event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey &&
      !event.getModifierState("AltGraph")
    ) {
      const m = /^Digit([1-9])$/.exec(event.code) ?? /^([1-9])$/.exec(event.key);
      if (m) {
        const target = openTabs[Number(m[1]) - 1];
        if (target) {
          event.preventDefault();
          if (!target.active) void go(target.session);
        }
      }
    }
  });

  return { load, show, close, drawTabs };
}
