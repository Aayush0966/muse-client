import test from "node:test";
import assert from "node:assert/strict";
import {
  formatMemoryTime,
  memoryAction,
  memoryBadge,
  memoryBannerText,
  memoryFailureKey,
  memoryInlineError,
  memorySubtitle,
  shouldShowMemoryBanner,
} from "../src/memoryStatus.ts";
import { statusLine } from "../src/chat/working.ts";

test("memoryBadge maps every sync state to the expected tone and label", () => {
  assert.deepEqual(memoryBadge("synced"), { tone: "good", label: "Updated" });
  assert.deepEqual(memoryBadge("syncing"), { tone: "wait", label: "Syncing…" });
  assert.deepEqual(memoryBadge("outdated"), { tone: "wait", label: "Update available" });
  assert.deepEqual(memoryBadge("failed"), { tone: "bad", label: "Sync failed" });
  assert.deepEqual(memoryBadge("not_synced"), { tone: "neutral", label: "Not updated" });
});

test("memorySubtitle handles signed-out, synced timestamps, and all sync states", () => {
  assert.equal(
    memorySubtitle({ signed_in: false, state: "synced", updated_at_ms: Date.now() }),
    "Sign in to sync",
  );
  assert.equal(
    memorySubtitle({ signed_in: true, state: "syncing", updated_at_ms: null }),
    "Teaching Muse how this app works…",
  );
  assert.equal(
    memorySubtitle({ signed_in: true, state: "not_synced", updated_at_ms: null }),
    "Updates automatically on your first message",
  );
  assert.equal(
    memorySubtitle({ signed_in: true, state: "outdated", updated_at_ms: 1_700_000_000_000 }),
    "New app instructions ready — updates on next message",
  );
  assert.equal(
    memorySubtitle({ signed_in: true, state: "failed", updated_at_ms: null }),
    "Last sync could not be confirmed — try again",
  );
  assert.equal(
    memorySubtitle({ signed_in: true, state: "synced", updated_at_ms: null }),
    "Updated",
  );

  // Same-day vs earlier-day formatting
  const now = new Date(2026, 11, 29, 15, 30, 0).getTime();
  const earlierToday = new Date(2026, 11, 29, 10, 15, 0).getTime();
  const previousDay = new Date(2026, 11, 20, 9, 5, 0).getTime();

  const sameDaySub = memorySubtitle({ signed_in: true, state: "synced", updated_at_ms: earlierToday }, now);
  assert.ok(sameDaySub.startsWith("Updated · Today, "), `expected same-day prefix, got: ${sameDaySub}`);

  const olderSub = memorySubtitle({ signed_in: true, state: "synced", updated_at_ms: previousDay }, now);
  assert.ok(olderSub.startsWith("Updated · "), `expected Updated prefix, got: ${olderSub}`);
  assert.ok(!olderSub.includes("Today"), `earlier day should not say Today: ${olderSub}`);
  assert.equal(formatMemoryTime(earlierToday, now).startsWith("Today, "), true);
});

test("memoryAction computes label, disabled, primary, and reset visibility", () => {
  assert.deepEqual(
    memoryAction({ signed_in: true, state: "not_synced", updated: false, outdated: false, syncing: false }),
    { label: "Sync now", disabled: false, primary: true, showReset: false },
  );
  assert.deepEqual(
    memoryAction({ signed_in: true, state: "synced", updated: true, outdated: false, syncing: false }),
    { label: "Re-sync", disabled: false, primary: false, showReset: true },
  );
  assert.deepEqual(
    memoryAction({ signed_in: true, state: "outdated", updated: false, outdated: true, syncing: false }),
    { label: "Sync now", disabled: false, primary: true, showReset: true },
  );
  assert.deepEqual(
    memoryAction({ signed_in: true, state: "failed", updated: false, outdated: false, syncing: false }),
    { label: "Sync now", disabled: false, primary: true, showReset: false },
  );
  assert.deepEqual(
    memoryAction({ signed_in: true, state: "syncing", updated: false, outdated: false, syncing: true }),
    { label: "Syncing…", disabled: true, primary: false, showReset: false },
  );
  assert.deepEqual(
    memoryAction({ signed_in: false, state: "not_synced", updated: false, outdated: false, syncing: false }),
    { label: "Sync now", disabled: true, primary: false, showReset: false },
  );
});

test("memoryInlineError suppresses stale errors while loading, signed out, or syncing", () => {
  const failed = { signed_in: true, state: "failed", syncing: false, last_error: "No ADDED token" };
  assert.equal(memoryInlineError(failed, undefined, false), "No ADDED token");
  assert.equal(memoryInlineError(failed, "Local error", false), "Local error");
  assert.equal(memoryInlineError(failed, "Local error", true), null);
  assert.equal(memoryInlineError({ ...failed, signed_in: false }, "Local error", false), null);
  assert.equal(memoryInlineError({ ...failed, syncing: true }, "Local error", false), null);
  assert.equal(memoryInlineError({ ...failed, state: "syncing" }, "Local error", false), null);
  assert.equal(memoryInlineError({ signed_in: true, state: "synced", syncing: false, last_error: null }, undefined, false), null);
});

test("memory failure banner shows only on undismissed failed state and reacts to new errors", () => {
  assert.equal(memoryFailureKey(undefined), null);
  assert.equal(memoryFailureKey({ state: "synced", updated: true, updated_at_ms: 1, error: null }), null);
  assert.equal(memoryFailureKey({ state: "failed", updated: false, updated_at_ms: null, error: "  " }), "failed");
  assert.equal(memoryFailureKey({ state: "failed", updated: false, updated_at_ms: null, error: "Timed out" }), "Timed out");

  const failedTimeout = { state: "failed", updated: false, updated_at_ms: null, error: "Timed out" };
  const failedMissing = { state: "failed", updated: false, updated_at_ms: null, error: "Missing ADDED" };
  const synced = { state: "synced", updated: true, updated_at_ms: 100, error: null };

  assert.equal(shouldShowMemoryBanner(synced, null), false);
  assert.equal(shouldShowMemoryBanner(failedTimeout, null), true);
  assert.equal(shouldShowMemoryBanner(failedTimeout, "Timed out"), false);
  assert.equal(shouldShowMemoryBanner(failedMissing, "Timed out"), true);

  assert.deepEqual(memoryBannerText(failedTimeout), {
    message: "Couldn't confirm Muse updated its memory.",
    detail: "Timed out",
  });
  assert.deepEqual(memoryBannerText({ state: "failed", updated: false, updated_at_ms: null, error: null }), {
    message: "Couldn't confirm Muse updated its memory.",
    detail: "",
  });
});

test("working.ts statusLine reports Updating Muse memory while syncing and respects connection/approval precedence", () => {
  const base = {
    connection: "online",
    busy: false,
    asking: false,
    status: null,
    tool: null,
    reconnecting: false,
  };

  assert.deepEqual(statusLine({ ...base, syncingMemory: true }), {
    tone: "work",
    text: "Updating Muse memory…",
    detail: "One-time app setup before sending",
  });

  // Still shows during first-prompt sync when busy is true
  assert.deepEqual(statusLine({ ...base, busy: true, syncingMemory: true }), {
    tone: "work",
    text: "Updating Muse memory…",
    detail: "One-time app setup before sending",
  });

  // Normal idle returns null when not syncing memory
  assert.equal(statusLine({ ...base, syncingMemory: false }), null);

  // Approvals and offline/signed_out states take precedence
  assert.equal(statusLine({ ...base, asking: true, syncingMemory: true })?.text, "Needs your OK");
  assert.equal(statusLine({ ...base, connection: "offline", syncingMemory: true })?.text, "Offline");
  assert.equal(statusLine({ ...base, connection: "signed_out", syncingMemory: true }), null);
});
