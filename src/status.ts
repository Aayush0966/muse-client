import type { TabStatus } from "./types";

/** Render the unified phase from Rust: never compute status here.
    Ready only when the backend says idle; unknown is Reconnecting. One short
    phrase, no timer: what Muse is doing, or simply "Working". */
export function museStatus(chat: TabStatus | undefined, busy: boolean, asking: boolean): { tone: "" | "wait" | "work" | "new"; text: string } {
  if (asking) return { tone: "wait", text: "Needs your OK" };
  if (chat && !chat.signed_in) return { tone: "", text: "Not signed in" };
  if (chat?.takeover) return { tone: "wait", text: "Paused by you" };
  const phase = (busy || chat?.working) && chat?.phase === "idle" ? "working" : chat?.phase;
  if (phase === "waiting") return { tone: "wait", text: "Waiting for you" };
  if (phase === "reconnecting") return { tone: "", text: "Reconnecting…" };
  if (phase === "working") return { tone: "work", text: activityPhrase(chat?.activity) ?? "Working" };
  if (phase === "error") return { tone: "wait", text: "Sign-in problem" };
  if (chat?.unread) return { tone: "new", text: "New reply" };
  if (!chat || phase === undefined) return { tone: "", text: "Reconnecting…" };
  return { tone: "", text: "Ready" };
}

/** A status line worth showing: real words, not a code or presence word. */
function activityPhrase(text: string | null | undefined): string | null {
  const words = text?.trim().replace(/[.…]+$/, "");
  if (!words || words.length < 3 || /^(working|online|busy|active|thinking|pending[ _-]init)$/i.test(words)) return null;
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** What one Muse is up to: its chat, its page tabs and its status. */
export function museOf(id: string, tabs: TabStatus[], asking: boolean) {
  const chat = tabs.find((t) => t.kind === "chat" && t.account_id === id);
  const pages = tabs.filter((t) => t.kind === "page" && t.account_id === id);
  /** The page tab it is acting in right now, whoever's tab that is. */
  const acting = tabs.find((t) => t.kind === "page" && t.muses.some((m) => m.account_id === id && m.action));
  const waiting = tabs.find((t) => t.account_id === id && t.attention);
  return { chat, pages, acting, waiting, status: museStatus(chat, !!acting, asking) };
}
