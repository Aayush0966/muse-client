import type { TabStatus } from "../types";
import { shortUrl } from "../storage.ts";

export const latestStep = (p: TabStatus) => p.browser_steps?.[p.browser_steps.length - 1];
export const tabLabel = (p: TabStatus) => p.tab_id.replace(/^page-(\d+)$/, "Tab $1");
export const locationOf = (p: TabStatus) => shortUrl(p.url).split(/[?#]/)[0].replace(/\/$/, "") || "New tab";

// A recent step stays visible for a few seconds after the operation ends.
// Only a currently executing action should displace another tab that needs help.
export function orderedPages(pages: TabStatus[]) {
  return pages.filter(p => shortUrl(p.url) || p.by_muse || p.shown || p.working || p.acting || p.attention)
    .sort((a, b) => (latestStep(b)?.[0] ?? 0) - (latestStep(a)?.[0] ?? 0));
}

export function browserFocus(pages: TabStatus[]) {
  return pages.find(p => p.acting && !p.takeover) ?? pages.find(p => p.attention)
    ?? pages.find(p => !p.takeover && (p.working || p.muses.some(m => m.action))) ?? pages.find(p => p.shown);
}

export function actionOf(p: TabStatus) {
  if (p.takeover) return "You have control";
  if (p.attention) return "Needs you";
  const action = p.muses.find(m => m.action)?.action;
  if (p.acting && action) return action;
  return action || p.working ? latestStep(p)?.[1] || action || "Working" : null;
}
