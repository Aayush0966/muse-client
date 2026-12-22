import type { Account } from "./types";

export const STORAGE_ACCOUNTS = "muse-client.accounts";
export const STORAGE_ACTIVE = "muse-client.activeId";
// Must match SIDEBAR_WIDTH and bounded() in src-tauri/src/agents.rs.
export const SIDEBAR = { usual: 256, min: 200, max: 420 };
export const STORAGE_SIDEBAR = "muse-client.sidebar";
// Over page tabs only. Must match TOOLBAR_HEIGHT in src-tauri/src/lib.rs.
export const TOOLBAR_HEIGHT_PX = 48;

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
