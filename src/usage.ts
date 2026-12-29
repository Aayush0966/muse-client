import { invoke } from "@tauri-apps/api/core";
import { useEffect, useSyncExternalStore } from "react";
import type { TabStatus, Usage } from "./types";

type Sample = { usage?: Usage; error?: string; loading: boolean; at: number };
const samples = new Map<string, Sample>();
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
function publish(account: string, sample: Sample) {
  samples.set(account, sample);
  listeners.forEach(listener => listener());
}

export async function refreshUsage(account: string, maxAge = 0) {
  const last = samples.get(account);
  if (last?.loading || (last && Date.now() - last.at < maxAge &&
    new Date(last.at).toDateString() === new Date().toDateString())) return;
  const request = { usage: last?.usage, loading: true, at: Date.now() };
  publish(account, request);
  try {
    const usage = await invoke<Usage>("muse_usage", { account });
    if (samples.get(account) === request) publish(account, { usage, loading: false, at: Date.now() });
  } catch (error) {
    if (samples.get(account) === request) publish(account, { usage: last?.usage, error: String(error), loading: false, at: Date.now() });
  }
}

export function useUsage(account: string) {
  return useSyncExternalStore(subscribe, () => samples.get(account));
}

// Sample across screens. No timer per card, no repeated reads during streaming.
export function useUsageTracking(tabs: TabStatus[]) {
  const signedIn = tabs.filter(t => t.kind === "chat" && t.signed_in).map(t => t.account_id).sort().join(",");
  useEffect(() => {
    const accounts = signedIn.split(",").filter(Boolean);
    for (const id of samples.keys()) if (!accounts.includes(id)) samples.delete(id);
    listeners.forEach(listener => listener());
    if (!accounts.length) return;
    const sample = () => {
      if (!document.hidden) for (const id of accounts) void refreshUsage(id, 5 * 60_000);
    };
    sample();
    const timer = window.setInterval(sample, 60_000);
    document.addEventListener("visibilitychange", sample);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", sample);
    };
  }, [signedIn]);
}
