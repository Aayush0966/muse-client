import { invoke } from "@tauri-apps/api/core";
import { useState, type CSSProperties } from "react";
import { hueFor, museDisplayName } from "../storage";
import type { Account, TabStatus } from "../types";
import { Mark } from "./bits";

const PAGE_REQUESTS = [
  { label: "Summarise it", text: "Summarise this page. Lead with the answer, then the key points." },
  { label: "Pull out the facts", text: "List the key facts, numbers, dates and links on this page." },
  { label: "Fill in the form", text: "Fill in the form on this page with what you know about me. Do not submit; show me first." },
  { label: "Check for problems", text: "Check this page for mistakes, risks or anything misleading." },
  { label: "Compare options", text: "Compare the options on this page and recommend one." },
  { label: "Take it from here", text: "Look at this tab and carry on with the task. Ask me before anything that spends, sends or deletes." },
];
const CHAT_REQUESTS = [
  { label: "What are you doing?", text: "Give me a short status: what you are working on, what is done, and what you need from me." },
  { label: "Wrap up", text: "Finish what you are doing, then summarise the result." },
  { label: "Catch me up", text: "Summarise this conversation so far and list the open items." },
  { label: "Save to shared notes", text: "Save the important findings from this conversation to the shared notes." },
];

/** Hand a tab to a Muse by picking what you want done. */
export function AskMuse({
  accounts,
  tab,
  accountId,
  museNameOf,
  onClose,
}: {
  accounts: Account[];
  tab: TabStatus | undefined;
  accountId: string;
  museNameOf: (id: string) => string | null | undefined;
  onClose: () => void;
}) {
  const page = tab?.kind === "page";
  const requests = page ? PAGE_REQUESTS : CHAT_REQUESTS;
  const [who, setWho] = useState(tab?.muse_by ?? accountId);
  const [picked, setPicked] = useState<string[]>([]);
  const [note, setNote] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  // What the message is about, shown in the dialog and sent with it.
  const contextText = page
    ? [tab.title || "Untitled tab", tab.url].filter(Boolean).join(" — ")
    : `Chat with ${museNameOf(who) || accounts.find((a) => a.id === who)?.label || "Muse"}`;
  const nameOf = (id: string) => museDisplayName(accounts.find((a) => a.id === id)?.label ?? "Muse", museNameOf(id));
  const message = [...requests.filter((r) => picked.includes(r.label)).map((r) => r.text), note.trim()]
    .filter(Boolean)
    .join(" ");

  async function send() {
    if (sending || (!message && !page)) return;
    setSending(true);
    setError("");
    try {
      if (page) {
        const result = await invoke<{ delivered_to_chat: boolean; chat_error?: string }>("call_muse_to_tab", {
          tabId: tab.tab_id,
          accountId: who,
          message: message || null,
        });
        if (!result.delivered_to_chat) {
          setError(`${nameOf(who)} didn't get it: ${result.chat_error ?? "its chat is paused"}. Open that chat and try again.`);
          return;
        }
      } else {
        // Chats get the tab detail too: the message says which chat it is about.
        await invoke("send_to_chat", { accountId: who, text: `[About this chat: ${contextText}] ${message}`, submit: true });
      }
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="overlay" onClick={onClose}>
      <form
        className="dialog"
        role="dialog"
        aria-label="Ask Muse"
        onClick={(e) => e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault();
          void send();
        }}
        onKeyDown={(e) => e.key === "Escape" && onClose()}
      >
        <h2>Ask {museNameOf(who) || accounts.find((a) => a.id === who)?.label || "Muse"}</h2>
        <div className="tab-context">
          <span className="tab-context-label">{page ? "About this tab" : "About this chat"}</span>
          <span className="tab-context-text" title={contextText}>
            {contextText}
          </span>
        </div>
        <div className="who">
          {accounts.map((a) => (
            <button
              type="button"
              key={a.id}
              className={who === a.id ? "on" : ""}
              style={{ "--hue": hueFor(accounts, a.id) } as CSSProperties}
              onClick={() => setWho(a.id)}
              aria-pressed={who === a.id}
            >
              <Mark name={museNameOf(a.id) || a.label} hue={hueFor(accounts, a.id)} account={a.id} />
              {nameOf(a.id)}
            </button>
          ))}
        </div>
        <div className="chips">
          {requests.map((r) => {
            const on = picked.includes(r.label);
            return (
              <button
                type="button"
                key={r.label}
                className={on ? "on" : ""}
                aria-pressed={on}
                onClick={() => setPicked(on ? picked.filter((p) => p !== r.label) : [...picked, r.label])}
              >
                {r.label}
              </button>
            );
          })}
        </div>
        <input className="field" autoFocus value={note} onChange={(e) => setNote(e.target.value)} placeholder="Add a detail (optional)" />
        {error && <p className="error">{error}</p>}
        <div className="dialog-actions">
          <button type="button" className="button quiet" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="button primary" disabled={sending || (!message && !page)}>
            {sending ? "Sending…" : "Send"}
          </button>
        </div>
      </form>
    </div>
  );
}
