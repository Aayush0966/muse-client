// The pages Muse has open, at the top of the Activity panel: the one it is
// working in with a live look at it, the rest as rows. A click opens the page
// beside the chat; nothing opens by itself.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { faviconFor } from "../storage";
import type { TabStatus } from "../types";
import { actionOf, browserFocus, latestStep, locationOf, orderedPages, tabLabel } from "./browserActivity";
import { el } from "./markdown";

/** Rows before the rest fold away. */
const SHOWN = 4;
const LOOK_EVERY_MS = 4000;

const nameOf = (p: TabStatus) => p.title || locationOf(p);
const hostOf = (p: TabStatus) => locationOf(p).split("/")[0];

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
  const watch = document.getElementById("browser-watch")!;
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
    main.title = p.shown
      ? "Hide this page"
      : p.asleep
        ? `Wake and open beside the chat\n${locationOf(p)}`
        : `Open beside the chat\n${locationOf(p)}`;
    main.setAttribute("aria-pressed", String(p.shown));
    main.addEventListener("click", () => show(p.shown ? null : p.tab_id));
    if (featured) {
      const window = el("span", "page-look");
      const img = el("img");
      img.alt = "";
      img.hidden = look?.tab !== p.tab_id;
      if (!img.hidden) img.src = look!.url;
      const state = p.attention
        ? "Needs you"
        : p.takeover
          ? "You have control"
          : p.shown
            ? "Beside chat"
            : p.asleep
              ? "Sleeping"
              : p.acting
                ? "Muse is browsing"
                : "Last action";
      const caption = el("span", "browser-state", state);
      if (img.hidden) window.append(el("span", "browser-host", hostOf(p) || nameOf(p)));
      window.append(img, caption);
      main.append(window);
    }
    const words = el("span", "page-words");
    const action = actionOf(p);
    const detail = action ?? latestStep(p)?.[1] ?? hostOf(p);
    words.append(el("b", "", tabLabel(p) + " · " + nameOf(p)), el("small", p.attention ? "wait" : p.acting ? "live" : "", detail));
    const line = el("span", "page-line");
    line.append(icon(p), words);
    main.append(line);
    if (featured) {
      const location = el("span", "browser-location", locationOf(p));
      location.title = location.textContent ?? "";
      main.append(location);
      const steps = p.browser_steps ?? [];
      const end = latestStep(p)?.[1] === detail ? steps.length - 1 : steps.length;
      for (const [, step] of steps.slice(Math.max(0, end - 3), end)) {
        const line = el("span", "browser-step", step);
        line.title = step;
        main.append(line);
      }
    }
    if (p.attention) main.append(el("span", "page-ask", p.attention));
    const close = el("button", "page-close", "✕");
    close.type = "button";
    close.title = "Close page";
    close.setAttribute("aria-label", `Close ${nameOf(p)}`);
    close.addEventListener("click", () => void invoke("chat_page_close", { tabId: p.tab_id }).catch(problem));
    node.append(main, close);
    return node;
  }

  const main = () => browserFocus(pages);

  function drawWatch(first?: TabStatus) {
    watch.hidden = !first;
    if (!first) return;
    const location = locationOf(first);
    const action = actionOf(first) ?? "Open beside chat";
    watch.querySelector("strong")!.textContent = tabLabel(first) + " · " + location;
    const status = watch.querySelector(".watch-action")!;
    if (status.textContent !== action) status.textContent = action;
    watch.querySelector(".watch-open")!.textContent = first.shown ? "Hide" : "Watch ↗";
    watch.title = [tabLabel(first), nameOf(first), location, action].join(" · ");
    watch.classList.toggle("active", !!first.acting);
    watch.onclick = () => show(first.shown ? null : first.tab_id);
  }

  function draw() {
    const key = JSON.stringify([pages.map(({ working_ms_left: _left, ...page }) => page), all]);
    if (key === drawn) return;
    drawn = key;
    const first = main();
    drawWatch(first);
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
      if (!bytes?.byteLength || main()?.tab_id !== first.tab_id || !visible() || document.hidden) return;
      const old = look?.url;
      look = { tab: first.tab_id, url: URL.createObjectURL(new Blob([bytes])) };
      // Replace only the image. Rebuilding the card here would lose focus
      // and interrupt pointer clicks on the Watch button.
      const img = root.querySelector<HTMLImageElement>(".featured .page-look img");
      if (img) {
        img.src = look.url;
        img.hidden = false;
        img.parentElement?.querySelector(".browser-host")?.remove();
      }
      if (old) window.setTimeout(() => URL.revokeObjectURL(old), 1000);
    } catch {
      // No picture here (loading, or not Linux): the card does without.
    } finally {
      looking = false;
    }
  }

  let reads = 0;
  let wasActing = false;
  async function read() {
    const mine = ++reads;
    const next = await invoke<TabStatus[] | null>("chat_pages").catch(() => null);
    if (mine !== reads || !next) return;
    pages = orderedPages(next);
    const first = main();
    if (look && (look.tab !== first?.tab_id || first?.asleep)) {
      URL.revokeObjectURL(look.url);
      look = null;
    }
    draw();
    window.clearTimeout(timer);
    const left = pages.filter((p) => p.working_ms_left > 0).map((p) => p.working_ms_left);
    if (left.length) timer = window.setTimeout(() => void read(), Math.max(250, Math.min(...left) + 50));
    const actingNow = !!first?.acting;
    if (first && !first.asleep && (look?.tab !== first.tab_id || actingNow || wasActing)) {
      void peek();
    }
    wasActing = actingNow;
  }
  let frame = 0;
  let dirty = false;
  void listen("tabs://changed", () => {
    if (document.hidden) {
      dirty = true;
      return;
    }
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      void read();
    });
  });
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden && dirty) {
      dirty = false;
      void read();
    }
  });
  // Only snapshot on the periodic timer while visible and Muse is actively browsing a live tab;
  // idle, hidden, or sleeping tabs never burn main-thread/GPU work in the background.
  setInterval(() => {
    if (document.hidden || !visible()) return;
    const first = main();
    if (first?.acting && !first.asleep) void peek();
  }, LOOK_EVERY_MS);
  void read();
  function reset() {
    // Discard the old chat's snapshot before waiting for the new tab list.
    pages = [];
    all = false;
    if (look) URL.revokeObjectURL(look.url);
    look = null;
    window.clearTimeout(timer);
    draw();
    void read();
  }
  return { peek, reset };
}
