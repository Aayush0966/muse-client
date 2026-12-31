// Conversations: categorized list in the header with instant filter, direct
// rename/delete without switching chats, tab strip for open chats, and search.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";
import { createPicker } from "./picker";

import {
  CATEGORY_LABELS, CATEGORY_ORDER, conversations, filterConversations, PAGE_SIZE,
  type CategoryFilter, type ChatTab, type Conversation, type Session,
} from "./conversations";
export type { ChatTab } from "./conversations";

type Hit = {
  snippet: string;
  role: string;
  at_ms: number | null;
  message_id: string | null;
  session: string | null;
  title: string | null;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function svgIcon(paths: string[], cls = ""): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  if (cls) svg.setAttribute("class", cls);
  for (const d of paths) {
    const p = document.createElementNS(ns, "path");
    p.setAttribute("d", d);
    svg.append(p);
  }
  return svg;
}

const ICONS = {
  main: ["M12 3l2.2 6.3L20.5 12l-6.3 2.7L12 21l-2.2-6.3L3.5 12l6.3-2.7z"],
  chats: ["M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-7l-5 4v-4a2 2 0 0 1-2-2z"],
  temp: ["M7 11V8a5 5 0 0 1 10 0v3M5.5 11h13v9h-13z"],
  pill: ["M4 12h2M9 7v10M12 4v16M15 7v10M18 12h2"],
  meetings: ["M3 8a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM15 11l6-3v8l-6-3"],
  asked: ["M7 8h12M15 4l4 4-4 4M17 16H5M9 12l-4 4 4 4"],
  workflows: ["M6 6h4v4H6zM14 6h4v4h-4zM14 14h4v4h-4zM10 8h4M8 10v6h6"],
  rename: ["M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4"],
  trash: ["M4 7h16M9 7V4h6v3M6.5 7l1 13h9l1-13M10 11v5M14 11v5"],
  close: ["M6 6l12 12M18 6L6 18"],
  search: ["M11 5a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM20 20l-4.5-4.5"],
};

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
  account: string,
  current: () => string | null,
  jump: (session: string | null, messageId: string | null) => void,
  problem: (e: unknown) => void,
) {
  const picker = $("chat-picker");
  const button = $<HTMLButtonElement>("chats-button");
  const label = $<HTMLSpanElement>("chats-label");
  const menu = $<HTMLDivElement>("chats-menu");
  let limit = PAGE_SIZE;
  let loading = false;
  let generation = 0;
  let loaded = false;
  let sessions: Session[] = [];
  let openTabs: ChatTab[] = [];
  let items: Conversation[] = [];
  let activeCategory: CategoryFilter = "all";
  let filterText = "";
  let confirmDeleteId: string | null = null;
  const deletingIds = new Set<string>();

  // Persistent popover chrome so typing in the filter input never loses focus on re-renders.
  const head = el("div", "chats-head");
  const filterWrap = el("label", "chats-filter-wrap");
  filterWrap.append(svgIcon(ICONS.search, "chats-filter-icon"));
  const filterInput = document.createElement("input");
  filterInput.type = "search";
  filterInput.className = "chats-filter";
  filterInput.placeholder = "Find a chat or project";
  filterInput.setAttribute("aria-label", "Filter conversations");
  filterWrap.append(filterInput);

  const tempChatBtn = el("button", "chats-head-btn");
  tempChatBtn.type = "button";
  tempChatBtn.title = "New temporary chat: nothing is saved, deleted when closed";
  tempChatBtn.setAttribute("aria-label", "New temporary chat");
  tempChatBtn.append(svgIcon(ICONS.temp), el("span", "", "Temporary"));

  head.append(filterWrap, tempChatBtn);

  const category = el("select");
  category.setAttribute("aria-label", "Filter by category");
  category.onchange = () => {
    activeCategory = category.value as CategoryFilter;
    resetFilter();
  };
  const body = el("div", "chats-body");
  // Projects are local to this Muse. Never store chat contents or temporary IDs.
  const projectKey = "muse.projects." + account;
  let projects = new Map<string, string>();
  try {
    projects = new Map(JSON.parse(localStorage.getItem(projectKey) ?? "[]"));
  } catch { /* An unreadable preference should not prevent opening a chat. */ }
  const selected = new Set<string>();
  let selecting = false;
  let deleting = false;
  const tools = el("div", "project-tools");
  // Dialog clicks belong to the picker until the action finishes.
  $("ask").addEventListener("click", event => event.stopPropagation());
  const project = el("select");
  project.setAttribute("aria-label", "Filter by project");
  const select = el("button", "", "Select");
  const move = el("select");
  move.setAttribute("aria-label", "Move selected chats to project");
  const trash = el("button", "danger");
  tools.append(category, project, select, move, trash);
  menu.replaceChildren(head, tools, body);

  function updateProjects() {
    const names = [...new Set(projects.values())].sort();
    const filter = project.value;
    project.replaceChildren(new Option("All projects", ""), ...names.map(n => new Option(n, n)));
    if (names.includes(filter)) project.value = filter;
    move.replaceChildren(new Option("Move to…", ""), new Option("+ New project", ""), new Option("Unassigned", ""),
      ...names.map(n => new Option(n, n)));
  }

  function updateTools() {
    project.hidden = project.options.length <= 1 || selecting;
    category.hidden = selecting;
    move.hidden = trash.hidden = !selecting;
    trash.disabled = move.disabled = !selected.size || deleting;
    select.disabled = deleting;
    select.textContent = selecting ? "Cancel" : "Select";
    trash.textContent = deleting ? "Deleting…" : "Delete (" + selected.size + ")";
  }

  function saveProjects() {
    updateProjects();
    try { localStorage.setItem(projectKey, JSON.stringify([...projects])); }
    catch (e) { problem(e); }
  }

  updateProjects();
  project.onchange = () => { activeCategory = "all"; resetFilter(); };
  select.onclick = () => {
    selecting = !selecting;
    selected.clear();
    resetFilter();
  };
  move.onchange = async () => {
    const index = move.selectedIndex;
    if (!index || deleting) return;
    const ids = [...selected];
    const name = index === 1 ? await ask("New project", "Choose a name for these chats.", "Move", "") : move.value;
    move.selectedIndex = 0;
    if (name === null || (!name && index !== 2)) return;
    for (const id of ids) {
      if (name) projects.set(id, name);
      else projects.delete(id);
    }
    saveProjects();
    selecting = false;
    selected.clear();
    updateTools();
    project.value = name;
    resetFilter();
  };
  trash.onclick = async (event) => {
    if (!event.isTrusted || deleting || !selected.size) return;
    const ids = [...selected];
    const titles = items.filter(item => selected.has(item.id)).map(item => item.title);
    if (await ask("Delete " + ids.length + " chats?", "Permanently delete these chats and their messages? " + titles.join(", "), "Delete", null) === null) return;
    deleting = true;
    renderMenu();
    const failed = [];
    const removed = new Set<string>();
    for (const session of ids) {
      try {
        await invoke("chat_delete", { session });
        projects.delete(session);
        selected.delete(session);
        removed.add(session);
      } catch { failed.push(session); }
    }
    sessions = sessions.filter(s => !removed.has(s.id));
    saveProjects();
    deleting = false;
    selecting = !!failed.length;
    refresh();
    if (failed.length) problem("Could not delete " + failed.length + " chats. They remain selected.");
  };

  function positionMenu() {
    const rect = button.getBoundingClientRect();
    const left = Math.max(10, Math.min(rect.left, window.innerWidth - menu.offsetWidth - 10));
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(rect.bottom + 8)}px`;
    menu.style.maxHeight = `${Math.max(0, window.innerHeight - rect.bottom - 20)}px`;
  }

  const chatPicker = createPicker(picker, button, menu, (isOpen) => {
    confirmDeleteId = null;
    if (isOpen) {
      positionMenu();
      void load();
      refresh();
      filterInput.focus();
    } else {
      if (!deleting && !$("ask").matches("[open]")) { selected.clear(); selecting = false; }
      filterText = filterInput.value = "";
      limit = PAGE_SIZE;
      items = [];
      body.replaceChildren();
    }
  });

  window.addEventListener("resize", () => {
    if (chatPicker.isOpen()) positionMenu();
  });

  function resetFilter() {
    limit = PAGE_SIZE;
    body.scrollTop = 0;
    confirmDeleteId = null;
    renderMenu();
  }

  // Escape inside the popover cancels an active inline delete confirmation first,
  // before letting createPicker close the popover on the next Escape press.
  menu.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && confirmDeleteId !== null) {
      event.preventDefault();
      event.stopPropagation();
      confirmDeleteId = null;
      renderMenu();
    }
  });

  filterInput.addEventListener("keydown", event => {
    if (event.key !== "ArrowDown" && event.key !== "Enter") return;
    const first = body.querySelector<HTMLButtonElement>(".chat-row-main:not(:disabled)");
    if (!first || event.isComposing) return;
    event.preventDefault();
    if (event.key === "Enter" && event.isTrusted && !selecting && confirmDeleteId === null) {
      const id = first.closest<HTMLElement>(".chat-row")?.dataset.session;
      if (id === undefined) return;
      chatPicker.setOpen(false);
      void go(id || null);
    } else first.focus();
  });
  filterInput.addEventListener("input", () => {
    filterText = filterInput.value;
    resetFilter();
  });

  function startChat(temporary: boolean) {
    chatPicker.setOpen(false);
    void invoke(temporary ? "chat_new_temporary" : "chat_new").catch(problem);
  }
  tempChatBtn.addEventListener("click", event => { if (event.isTrusted) startChat(true); });
  $("chat-new").addEventListener("click", event => { if (event.isTrusted) startChat(false); });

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

  function drawTabs(tabs: ChatTab[], opened: boolean) {
    if (!opened && openTabs.length === tabs.length && tabs.every((tab, i) => {
      const prev = openTabs[i];
      return tab.session === prev.session && tab.title === prev.title && tab.working === prev.working &&
        tab.phase === prev.phase && tab.unread === prev.unread && tab.active === prev.active && tab.temporary === prev.temporary;
    })) return;
    openTabs = tabs;
    refresh();
    strip.hidden = tabs.length < 2;
    if (strip.hidden) return strip.replaceChildren();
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

  async function renameSession(sessionId: string) {
    const old = sessions.find((s) => s.id === sessionId)?.title ?? openTabs.find(t => t.session === sessionId)?.title ?? "";
    const title = await ask("Rename chat", "Give this chat a name you will recognise.", "Rename", old);
    if (title) {
      void invoke("chat_rename", { session: sessionId, title }).then(() => {
        const session = sessions.find(s => s.id === sessionId);
        if (session) session.title = title;
        refresh();
        void load();
      }, problem);
    }
  }

  function deleteSessionDirect(sessionId: string) {
    if (!sessionId || deletingIds.has(sessionId)) return;
    deletingIds.add(sessionId);
    confirmDeleteId = null;
    renderMenu();
    invoke("chat_delete", { session: sessionId })
      .then(() => {
        projects.delete(sessionId);
        saveProjects();
        sessions = sessions.filter((s) => s.id !== sessionId);
        deletingIds.delete(sessionId);
        refresh();
      })
      .catch((e) => {
        deletingIds.delete(sessionId);
        renderMenu();
        problem(e);
      });
  }

  function makeRow(item: Conversation): HTMLDivElement {
    const isMain = item.id === "";
    const isConfirming = !isMain && confirmDeleteId === item.id;
    const isDeleting = !isMain && deletingIds.has(item.id);
    const row = el(
      "div",
      `chat-row${item.active ? " active" : ""}${isMain ? " is-main" : ""}${isConfirming ? " confirming" : ""}${isDeleting ? " deleting" : ""}`,
    );
    row.dataset.session = item.id;

    const mainBtn = el("button", "chat-row-main");
    mainBtn.type = "button";
    mainBtn.setAttribute("aria-current", item.active ? "true" : "false");
    const selectable = !isMain && !item.temporary;
    mainBtn.disabled = isDeleting || (selecting && (!selectable || deleting));
    if (selecting && selectable) {
      mainBtn.setAttribute("role", "checkbox");
      mainBtn.setAttribute("aria-checked", String(selected.has(item.id)));
      mainBtn.append(el("span", "selection", selected.has(item.id) ? "✓" : ""));
    }

    const iconPaths =
      isMain ? ICONS.main
      : item.temporary ? ICONS.temp
      : ICONS[item.category];
    mainBtn.append(svgIcon(iconPaths, "chat-row-icon"));

    mainBtn.title = item.title;
    mainBtn.append(el("span", "chat-row-title", item.title));
    if (item.phase && item.phase !== "idle") {
      const status = { working: "Working", waiting: "Waiting", reconnecting: "Reconnecting", error: "Sign in" };
      mainBtn.append(el("span", "chat-row-tag live", status[item.phase]));
    } else if (item.unread) {
      mainBtn.append(el("span", "chat-row-tag live", "Unread"));
    }
    const name = selectable && projects.get(item.id);
    if (name && !selecting) mainBtn.append(el("span", "chat-row-tag project-name", name));
    if (isMain) {
      mainBtn.append(el("span", "chat-row-tag", "Pinned"));
    } else if (item.temporary) {
      mainBtn.append(el("span", "chat-row-tag", "Temp"));
    }

    mainBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      if (!event.isTrusted || isDeleting) return;
      if (selecting) {
        if (selected.has(item.id)) selected.delete(item.id);
        else selected.add(item.id);
        mainBtn.setAttribute("aria-checked", String(selected.has(item.id)));
        mainBtn.querySelector(".selection")!.textContent = selected.has(item.id) ? "✓" : "";
        updateTools();
        return;
      }
      if (confirmDeleteId === item.id) {
        confirmDeleteId = null;
        renderMenu();
        return;
      }
      chatPicker.setOpen(false);
      void go(item.id || null);
    });

    row.append(mainBtn);

    if (!isMain && !selecting) {
      const actions = el("div", "chat-row-actions");
      if (isConfirming) {
        const confirmBtn = el("button", "chat-act confirm", "Delete?");
        confirmBtn.type = "button";
        confirmBtn.title = `Delete "${item.title}" permanently`;
        confirmBtn.setAttribute("aria-label", `Confirm delete ${item.title}`);
        confirmBtn.addEventListener("click", (event) => {
          event.stopPropagation();
          if (!event.isTrusted) return;
          deleteSessionDirect(item.id);
        });
        const cancelBtn = el("button", "chat-act cancel");
        cancelBtn.type = "button";
        cancelBtn.title = "Cancel delete";
        cancelBtn.setAttribute("aria-label", "Cancel delete");
        cancelBtn.append(svgIcon(ICONS.close));
        cancelBtn.addEventListener("click", (event) => {
          event.stopPropagation();
          confirmDeleteId = null;
          renderMenu();
        });
        actions.append(confirmBtn, cancelBtn);
      } else {
        if (!item.temporary) {
          const renBtn = el("button", "chat-act");
          renBtn.type = "button";
          renBtn.title = "Rename chat";
          renBtn.setAttribute("aria-label", `Rename ${item.title}`);
          renBtn.disabled = isDeleting;
          renBtn.append(svgIcon(ICONS.rename));
          renBtn.addEventListener("click", (event) => {
            event.stopPropagation();
            if (!event.isTrusted) return;
            chatPicker.setOpen(false);
            void renameSession(item.id);
          });
          actions.append(renBtn);
        }
        const delBtn = el("button", "chat-act danger");
        delBtn.type = "button";
        delBtn.title = "Delete chat";
        delBtn.setAttribute("aria-label", `Delete ${item.title}`);
        delBtn.disabled = isDeleting;
        delBtn.append(svgIcon(ICONS.trash));
        delBtn.addEventListener("click", (event) => {
          event.stopPropagation();
          if (!event.isTrusted) return;
          confirmDeleteId = item.id;
          renderMenu();
          menu.querySelector<HTMLButtonElement>(`.chat-row[data-session="${CSS.escape(item.id)}"] .chat-act.confirm`)?.focus();
        });
        actions.append(delBtn);
      }
      row.append(actions);
    }

    return row;
  }

  function renderMenu() {
    if (!chatPicker.isOpen()) return;
    updateTools();
    const { matches, counts, active } = filterConversations(items, activeCategory, filterText, selecting, projects, project.value);
    activeCategory = active;
    const options: CategoryFilter[] = ["all", ...CATEGORY_ORDER.filter(cat => counts[cat])];
    category.replaceChildren(...options.map(cat => new Option(`${CATEGORY_LABELS[cat]} (${counts[cat]})`, cat)));
    category.value = active;
    const nodes: HTMLElement[] = [];
    let group = "";
    for (const item of matches.slice(0, limit)) {
      const heading = !item.id ? "" : item.open ? "Open chats" : "History";
      if (heading && heading !== group) nodes.push(el("div", "chats-section", heading));
      group = heading;
      nodes.push(makeRow(item));
    }
    if (matches.length > limit) {
      const more = el("button", "chats-more", `Show more (${matches.length - limit})`);
      more.type = "button";
      more.onclick = () => {
        const previous = limit;
        limit += PAGE_SIZE;
        renderMenu();
        body.querySelectorAll<HTMLButtonElement>(".chat-row-main")[previous]?.focus();
      };
      nodes.push(more);
    }
    if (!loaded && loading) nodes.push(el("p", "chats-empty", "Loading history…"));
    else if (!nodes.length) nodes.push(el("p", "chats-empty", "No matching chats"));
    body.replaceChildren(...nodes);
  }

  function refresh() {
    const id = current();
    const tab = openTabs.find(t => t.session === id);
    const title = tab?.temporary ? "Temporary chat" : id
      ? sessions.find(s => s.id === id)?.title || tab?.title || "New chat" : "Main chat";
    if (label.textContent !== title) {
      label.textContent = title;
      button.title = `Browse conversations · ${title}`;
    }
    if (!chatPicker.isOpen()) return;
    items = conversations(sessions, openTabs, id);
    renderMenu();
  }

  async function load() {
    if (loading || deleting) return;
    loading = true;
    const request = ++generation;
    try {
      const list = await invoke<Session[]>("chat_sessions");
      if (request !== generation) return;
      sessions = list;
      loaded = true;
    } catch (error) {
      if (request === generation) problem(error);
    } finally {
      if (request === generation) {
        loading = false;
        refresh();
      }
    }
  }

  function go(session: string | null) {
    if (session === current()) return;
    void invoke("chat_switch", { session }).catch(problem);
  }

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

  function reset() {
    generation++;
    sessions = [];
    loading = loaded = false;
    openTabs = [];
    chatPicker.setOpen(false);
    strip.replaceChildren();
    strip.hidden = true;
  }
  return { reset, close, drawTabs };
}
