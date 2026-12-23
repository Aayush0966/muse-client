// Pages Muse sends in a reply (a ```page block, or a whole HTML document in
// a ```html block). They run in the reply; every version is kept by title for
// the panel beside the chat.
import { el } from "./markdown";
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

/** While Muse is still writing a question. */
export function writing(): HTMLElement {
  const node = el("div", "writing question");
  node.append(el("span", "writing-bar"), el("span", "writing-text", "Preparing a question…"));
  return node;
}
