// The pages Muse has open, at the top of the Activity panel: the one it is
// working in with a live look at it, the rest as rows. A click opens the page
// beside the chat; nothing opens by itself.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { faviconFor, shortUrl } from "../storage";
import type { TabStatus } from "../types";
import { el } from "./markdown";

/** Rows before the rest fold away. */
const SHOWN = 4;
const LOOK_EVERY_MS = 4000;

const nameOf = (p: TabStatus) => p.title || shortUrl(p.url) || "New tab";
const hostOf = (p: TabStatus) => shortUrl(p.url).split("/")[0];
const actionOf = (p: TabStatus) => p.muses.find((m) => m.action)?.action ?? null;

function icon(p: TabStatus): HTMLElement {
  const box = el("span", "page-icon", hostOf(p).charAt(0));
  const src = faviconFor(p.url);
  if (src) {
    const img = el("img");
    img.alt = "";
    img.addEventListener("load", () => box.replaceChildren(img), { once: true });
    img.src = src;
  }
  return box;
}

export function createPages(root: HTMLElement, badge: HTMLElement, visible: () => boolean, problem: (e: unknown) => void) {
  let pages: TabStatus[] = [];
  let all = false;
  let drawn = "";
  let timer = 0;
  /** The last look at the page Muse works in. */
  let look: { tab: string; url: string } | null = null;
  let looking = false;

  const show = (tabId: string | null) => void invoke("chat_page_show", { tabId }).catch(problem);

  function card(p: TabStatus, featured: boolean): HTMLElement {
    const node = el("div", `page-card${featured ? " featured" : ""}${p.shown ? " shown" : ""}${p.asleep ? " asleep" : ""}`);
    const main = el("button", "page-main");
    main.type = "button";
    main.title = p.shown ? "Hide this page" : `Open beside the chat\n${shortUrl(p.url)}`;
    main.setAttribute("aria-pressed", String(p.shown));
    main.addEventListener("click", () => show(p.shown ? null : p.tab_id));
    if (featured) {
      const window = el("span", "page-look");
      const img = el("img");
      img.alt = "";
      img.hidden = look?.tab !== p.tab_id;
      if (!img.hidden) img.src = look!.url;
      const state = p.attention ? "Needs you" : p.takeover ? "You have control" : p.shown ? "Open beside chat" : "Muse is browsing";
      const caption = el("span", "browser-state", state);
      if (img.hidden) window.append(el("span", "browser-host", hostOf(p) || nameOf(p)));
      window.append(img, caption);
      main.append(window);
    }
    const words = el("span", "page-words");
    const action = actionOf(p);
    const state = p.attention ? "Needs you" : p.takeover ? "You are driving" : action;
    words.append(el("b", "", nameOf(p)), el("small", p.attention ? "wait" : state ? "live" : "", state ?? hostOf(p)));
    const line = el("span", "page-line");
    line.append(icon(p), words);
    main.append(line);
    if (p.attention) main.append(el("span", "page-ask", p.attention));
    const close = el("button", "page-close", "✕");
    close.type = "button";
    close.title = "Close page";
    close.setAttribute("aria-label", `Close ${nameOf(p)}`);
    close.addEventListener("click", () => void invoke("chat_page_close", { tabId: p.tab_id }).catch(problem));
    node.append(main, close);
    return node;
  }

  /** The page worth a look: one that needs the user, else the one Muse is in. */
  const main = () => pages.find(p => p.attention) ?? pages.find(p => actionOf(p)) ?? pages.find(p => p.working || p.shown);

  function draw() {
    const key = JSON.stringify([pages, all, look?.url]);
    if (key === drawn) return;
    drawn = key;
    const first = main();
    const rest = pages.filter((p) => p !== first);
    const some = all || rest.length <= SHOWN + 1 ? rest : rest.slice(0, SHOWN);
    root.hidden = !pages.length;
    root.replaceChildren(...(first ? [card(first, true)] : []), ...some.map((p) => card(p, false)));
    if (some.length < rest.length) {
      const more = el("button", "page-more", `${rest.length - some.length} more`);
      more.type = "button";
      more.addEventListener("click", () => {
        all = true;
        draw();
      });
      root.append(more);
    }
    const label = document.getElementById("activity-label");
    if (label) label.textContent = first ? "Browser" : "Activity";
    badge.hidden = !first;
    badge.classList.toggle("wait", !!first?.attention);
  }

  /** A fresh picture of the page, while someone can see it. */
  async function peek() {
    const first = main();
    if (!first || first.shown || first.asleep || looking || document.hidden || !visible()) return;
    looking = true;
    try {
      const bytes = await invoke<ArrayBuffer>("chat_page_look", { tabId: first.tab_id });
      if (!bytes?.byteLength || main()?.tab_id !== first.tab_id) return;
      const old = look?.url;
      look = { tab: first.tab_id, url: URL.createObjectURL(new Blob([bytes])) };
      draw();
      if (old) window.setTimeout(() => URL.revokeObjectURL(old), 1000);
    } catch {
      // No picture here (loading, or not Linux): the card does without.
    } finally {
      looking = false;
    }
  }

  let reads = 0;
  async function read() {
    const mine = ++reads;
    const next = await invoke<TabStatus[] | null>("chat_pages").catch(() => null);
    if (mine !== reads || !next) return;
    // An empty new page is nothing to look at.
    pages = next.filter((p) => shortUrl(p.url) || p.shown);
    if (look && look.tab !== main()?.tab_id) {
      URL.revokeObjectURL(look.url);
      look = null;
    }
    draw();
    window.clearTimeout(timer);
    const left = pages.filter((p) => p.working_ms_left > 0).map((p) => p.working_ms_left);
    if (left.length) timer = window.setTimeout(() => void read(), Math.min(...left) + 50);
    if (main() && look?.tab !== main()!.tab_id) void peek();
  }
  void listen("tabs://changed", () => void read());
  setInterval(() => void peek(), LOOK_EVERY_MS);
  void read();
}
