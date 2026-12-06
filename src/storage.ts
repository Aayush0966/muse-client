import type { Account, AttachedFile } from "./types";

export const STORAGE_ACCOUNTS = "muse-client.accounts";
export const STORAGE_ACTIVE = "muse-client.activeId";
export const STORAGE_SPLIT = "muse-client.split";
export const STORAGE_SKILL_LIST = "muse-client.skillList";
export const STORAGE_SKILLS = "muse-client.skills";
export const STORAGE_ATTACHED = "muse-client.attached";
// The GitHub repo to check for releases. Set this to the real repo once the
// project is published; until then the check reports "no releases found".
export const UPDATE_REPO = "Aayush0966/muse-client";
// Must match SIDEBAR_WIDTH in src-tauri/src/lib.rs.
export const SIDEBAR_WIDTH_PX = 220;
// Must match TABSTRIP_HEIGHT in src-tauri/src/lib.rs.
export const TABSTRIP_HEIGHT_PX = 34;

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

export function loadStringArray(key: string): string[] {
  try {
    const raw = localStorage.getItem(key);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (Array.isArray(parsed)) return parsed.filter((s) => typeof s === "string");
    }
  } catch {
    // ignore
  }
  return [];
}

export function loadSkillsByAccount(): Record<string, string[]> {
  try {
    const raw = localStorage.getItem(STORAGE_SKILLS);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object") {
        const out: Record<string, string[]> = {};
        for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
          if (Array.isArray(v)) out[k] = v.filter((s) => typeof s === "string");
        }
        return out;
      }
    }
  } catch {
    // ignore
  }
  return {};
}

export function loadAttached(): AttachedFile[] {
  try {
    const raw = localStorage.getItem(STORAGE_ATTACHED);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (Array.isArray(parsed)) {
        return parsed.filter(
          (f): f is AttachedFile =>
            !!f && typeof (f as AttachedFile).path === "string" && typeof (f as AttachedFile).name === "string",
        );
      }
    }
  } catch {
    // ignore
  }
  return [];
}

export function loadBool(key: string): boolean {
  try {
    return localStorage.getItem(key) === "true";
  } catch {
    return false;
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

export function fileName(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] || path;
}

