// Pages Muse sends in a reply (a ```page block, or a whole HTML document in
// a ```html block): a card in the chat, the page itself in the panel beside
// it, every version kept by title. Like Claude's artifacts.
import { el } from "./markdown";
import { pageFrame } from "./sandbox";
import type { Page } from "./viewer";

/** An ```html block this big that is a whole document is a page, not a widget. */
const PAGE_SIZE = 2500;

export function isPage(lang: string, source: string): boolean {
  if (lang === "page") return true;
  return lang === "html" && source.length > PAGE_SIZE && /<!doctype html|<html[\s>]/i.test(source.slice(0, 400));
}

export function pageTitle(source: string): string {
  const found = /<title[^>]*>([\s\S]*?)<\/title>/i.exec(source) ?? /<h1[^>]*>([\s\S]*?)<\/h1>/i.exec(source);
  const text = found?.[1].replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim();
  return text ? text.slice(0, 80) : "Page";
}

const FENCE = /^ {0,3}```(page|html)[^\n]*\n([\s\S]*?)\n {0,3}```[ \t]*$/gm;

/** Every page in the conversation, by title, versions in order. */
export function collectPages(texts: string[]): Map<string, Page> {
  const pages = new Map<string, Page>();
  for (const text of texts) {
    FENCE.lastIndex = 0;
    for (let m = FENCE.exec(text); m; m = FENCE.exec(text)) {
      if (!isPage(m[1], m[2])) continue;
      const title = pageTitle(m[2]);
      const page = pages.get(title) ?? { title, versions: [] };
      if (page.versions[page.versions.length - 1] !== m[2]) page.versions.push(m[2]);
      pages.set(title, page);
    }
  }
  return pages;
}

/** What a page is about, in a line: its description, or its first words. */
function about(source: string): string {
  const meta = /<meta[^>]+name=["']description["'][^>]+content=["']([^"']+)/i.exec(source)?.[1];
  if (meta) return meta.slice(0, 120);
  const words = source
    .replace(/<(script|style|title|head)[\s\S]*?<\/\1>/gi, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/&[a-z]+;/gi, " ")
    .replace(/\s+/g, " ")
    .trim();
  return words.slice(0, 110) + (words.length > 110 ? "…" : "");
}

/** The card in the reply. `version` is 1-based among this title's versions. */
export function pageCard(source: string, version: number, onOpen: () => void): HTMLElement {
  const card = el("button", "page-card");
  card.type = "button";
  const thumb = el("div", "page-thumb");
  void pageFrame(source, pageTitle(source), true).then((frame) => {
    frame.tabIndex = -1;
    frame.setAttribute("aria-hidden", "true");
    frame.addEventListener("load", () => frame.classList.add("ready"), { once: true });
    setTimeout(() => frame.classList.add("ready"), 1500);
    thumb.append(frame);
  });
  const text = el("div", "page-text");
  text.append(el("b", "", pageTitle(source)));
  const line = about(source);
  if (line) text.append(el("span", "page-about", line));
  text.append(el("span", "page-kind", version > 1 ? `Page · version ${version}` : "Page"));
  card.append(thumb, text, el("span", "page-open", "Open"));
  card.addEventListener("click", (event) => event.isTrusted && onOpen());
  return card;
}

/** While Muse is still writing a page or widget. */
export function writing(kind: "page" | "widget" | "question"): HTMLElement {
  const node = el("div", `writing ${kind}`);
  node.append(el("span", "writing-bar"), el("span", "writing-text", kind === "page" ? "Writing a page…" : kind === "question" ? "Preparing a question…" : "Drawing…"));
  return node;
}
