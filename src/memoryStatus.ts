// Pure, DOM/Tauri-free formatting and state helpers for Muse memory sync UI.
// Kept dependency-free so Node's native test runner exercises every branch.
import type { AccountMemoryStatus, MemorySyncState, ViewMemorySync } from "./types";

export type MemoryBadgeTone = "good" | "wait" | "bad" | "neutral";

export interface MemoryBadge {
  tone: MemoryBadgeTone;
  label: string;
}

export interface MemoryAction {
  label: string;
  disabled: boolean;
  primary: boolean;
  showReset: boolean;
}

export function memoryBadge(state: MemorySyncState): MemoryBadge {
  switch (state) {
    case "synced":
      return { tone: "good", label: "Updated" };
    case "syncing":
      return { tone: "wait", label: "Syncing…" };
    case "outdated":
      return { tone: "wait", label: "Update available" };
    case "failed":
      return { tone: "bad", label: "Sync failed" };
    case "not_synced":
    default:
      return { tone: "neutral", label: "Not updated" };
  }
}

export function formatMemoryTime(updatedAtMs: number, nowMs = Date.now()): string {
  const then = new Date(updatedAtMs);
  const now = new Date(nowMs);
  const sameDay =
    then.getFullYear() === now.getFullYear() &&
    then.getMonth() === now.getMonth() &&
    then.getDate() === now.getDate();
  if (sameDay) {
    const time = then.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
    return `Today, ${time}`;
  }
  return then.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

export function memorySubtitle(
  status: Pick<AccountMemoryStatus, "signed_in" | "state" | "updated_at_ms">,
  nowMs = Date.now(),
): string {
  if (!status.signed_in) return "Sign in to sync";
  switch (status.state) {
    case "syncing":
      return "Teaching Muse how this app works…";
    case "synced":
      return status.updated_at_ms ? `Updated · ${formatMemoryTime(status.updated_at_ms, nowMs)}` : "Updated";
    case "outdated":
      return "New app instructions ready — updates on next message";
    case "failed":
      return "Last sync could not be confirmed — try again";
    case "not_synced":
    default:
      return "Updates automatically on your first message";
  }
}

export function memoryAction(
  status: Pick<AccountMemoryStatus, "signed_in" | "state" | "updated" | "outdated" | "syncing">,
): MemoryAction {
  const syncing = status.syncing || status.state === "syncing";
  const disabled = !status.signed_in || syncing;
  const isSynced = status.state === "synced";
  const label = syncing ? "Syncing…" : isSynced ? "Re-sync" : "Sync now";
  const primary =
    status.signed_in &&
    !syncing &&
    (status.state === "not_synced" || status.state === "outdated" || status.state === "failed");
  const showReset = !syncing && (status.updated || status.outdated || isSynced || status.state === "outdated");
  return { label, disabled, primary, showReset };
}

export function memoryInlineError(
  status: Pick<AccountMemoryStatus, "signed_in" | "state" | "syncing" | "last_error">,
  localError: string | null | undefined,
  loading = false,
): string | null {
  if (loading || !status.signed_in || status.syncing || status.state === "syncing") return null;
  const msg = (localError || status.last_error || "").trim();
  return msg ? msg : null;
}

export function memoryFailureKey(sync: ViewMemorySync | null | undefined): string | null {
  if (!sync || sync.state !== "failed") return null;
  const trimmed = sync.error?.trim();
  return trimmed ? trimmed : "failed";
}

export function shouldShowMemoryBanner(
  sync: ViewMemorySync | null | undefined,
  dismissedKey: string | null,
): boolean {
  const key = memoryFailureKey(sync);
  return key !== null && key !== dismissedKey;
}

export function memoryBannerText(sync: ViewMemorySync | null | undefined): { message: string; detail: string } {
  return {
    message: "Couldn't confirm Muse updated its memory.",
    detail: sync?.error?.trim() ?? "",
  };
}
