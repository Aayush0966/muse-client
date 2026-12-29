import type { Account, Finished } from "./types";

export const STORAGE_ACCOUNTS = "muse-client.accounts";
export const STORAGE_ACTIVE = "muse-client.activeId";
export const STORAGE_FINISHED = "muse-client.finished";
// Over page tabs only. Must match TOOLBAR_HEIGHT in src-tauri/src/lib.rs.
export const TOOLBAR_HEIGHT_PX = 48;
// A page opens beside the chat, with a gap to drag between them; in a window
// narrower than this it covers the chat. Must match GUTTER, BESIDE and SPLIT
// in src-tauri/src/lib.rs.
export const GUTTER_PX = 10;
export const BESIDE_PX = 900;
export const DEFAULT_SPLIT = 0.44;
const STORAGE_SPLIT = "muse-client.split";

/** The chat's part of the window while a page is open beside it. */
export function loadSplit(): number {
  const saved = Number(localStorage.getItem(STORAGE_SPLIT));
  return saved >= 0.28 && saved <= 0.72 ? saved : DEFAULT_SPLIT;
}
export function saveSplit(split: number) {
  localStorage.setItem(STORAGE_SPLIT, String(split));
}

export function loadAccounts(): Account[] {
  try {
    const raw = localStorage.getItem(STORAGE_ACCOUNTS);
    if (raw) {
      const parsed = JSON.parse(raw) as Account[];
      if (Array.isArray(parsed) && parsed.length > 0) {
        const clean = parsed.filter(
          (a) => a && typeof a.id === "string" && typeof a.label === "string",
        );
        if (clean.length > 0) return clean;
      }
    }
  } catch {
    // ignore and fall through to defaults
  }
  return [
    { id: crypto.randomUUID(), label: "Account 1" },
    { id: crypto.randomUUID(), label: "Account 2" },
  ];
}

/** What was finished lately, newest first. */
export function loadFinished(): Finished[] {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_FINISHED) ?? "[]") as Finished[];
    return Array.isArray(saved) ? saved.filter((f) => f && typeof f.account === "string" && typeof f.at === "number") : [];
  } catch {
    return [];
  }
}

export function isNewTabUrl(url: string): boolean {
  return (
    !url ||
    url.startsWith("tauri://") ||
    /^https?:\/\/localhost(?::\d+)?\/newtab\.html/i.test(url)
  );
}

// "github.com/user/repo" from a full URL, for a one-line row.
export function shortUrl(url: string): string {
  if (isNewTabUrl(url)) return "";
  try {
    const u = new URL(url);
    const rest = (u.pathname + u.search).replace(/\/$/, "");
    return u.host.replace(/^www\./, "") + rest;
  } catch {
    return url;
  }
}

export function museDisplayName(accountLabel: string, museName?: string | null): string {
  const clean = museName?.trim();
  if (!clean) return accountLabel;
  if (clean.toLowerCase() === accountLabel.trim().toLowerCase()) return accountLabel;
  return `${clean} (${accountLabel})`;
}

export function faviconFor(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:" ? `${u.origin}/favicon.ico` : null;
  } catch {
    return null;
  }
}

/** Each Muse keeps one colour everywhere, so you can tell whose work is whose. */
/** How many --muse-N colours tokens.css defines; each theme sets its own. */
const MUSE_HUES = 6;
export function hueFor(accounts: Account[], id: string): string {
  const at = accounts.findIndex((a) => a.id === id);
  return `var(--muse-${(Math.max(at, 0) % MUSE_HUES) + 1})`;
}

/** The gem that goes with a colour: the first Muse's, the second's, and so on
    in turn. Shown where a Muse has no picture of its own. */
export function gemFor(hue: string): string {
  return `var(--gem-${Number(hue.match(/\d+/)?.[0] ?? 1) % 2 ? 1 : 2})`;
}
