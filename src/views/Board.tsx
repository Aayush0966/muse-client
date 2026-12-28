import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Account } from "../types";
import { hueFor } from "../storage";
import { Mark } from "../components/bits";

type Row = { session: string | null; title: string; reply?: string; phase: string; unread: boolean; at?: number };
export type Chats = Record<string, Row[]>;
export type Destinations = { accounts: Account[]; show: (tab: string, account: string) => void };

export async function openChat(id: string, session: string | null, show: Destinations["show"]) {
  await invoke("desk_switch", { id, session });
  show(id, id);
}

type PinState = { pins: string[]; setPins: React.Dispatch<React.SetStateAction<string[]>> };

export function Board({ accounts, show, pins, setPins }: Destinations & PinState) {
  const [rows, setRows] = useState<Chats>();
  const [failure, setFailure] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let closed = false, busy = false, dirty = false;
    let timer: number | undefined;
    function schedule() {
      dirty = true;
      if (!closed && !busy && !document.hidden && timer === undefined) timer = window.setTimeout(refresh, 150);
    }
    async function refresh() {
      timer = undefined;
      if (closed || document.hidden || busy) return;
      busy = true;
      dirty = false;
      try {
        const next = await invoke<Chats>("desk_chats", { previews: true });
        if (!closed) { setRows(next); setError(""); }
      } catch { if (!closed) setError("Couldn’t update the board."); }
      finally {
        busy = false;
        if (dirty) schedule();
      }
    }
    const stop = listen("desk://changed", schedule).then(unlisten => {
      if (closed) unlisten();
      else { void refresh(); return unlisten; }
    }).catch(() => setError("Live updates unavailable."));
    document.addEventListener("visibilitychange", schedule);
    return () => {
      closed = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
      void stop.then(fn => fn?.());
    };
  }, []);
  const cards = accounts.flatMap(account => (rows?.[account.id] ?? []).map(chat => ({
    account, chat, key: JSON.stringify([account.id, chat.session])
  })));
  // Never move a card while a reply streams in.
  cards.sort((a,b) => Number(pins.includes(b.key)) - Number(pins.includes(a.key)));
  return <section className="chat-board">
    <header><h1>Board</h1><span>{cards.length} open · {cards.filter(c => c.chat.unread).length} unread</span></header>
    {(error || failure) && <p role="alert">{error || failure}</p>}
    {!cards.length && !error && <p className="empty">{rows ? "Open chats to see their replies here. Temporary chats stay private." : "Loading chats…"}</p>}
    <div className="board-grid">{cards.map(({ account, chat, key }) => {
      const pinned = pins.includes(key);
      return <article key={key} className={chat.unread ? "unread" : ""}>
        <header><Mark name={account.label} account={account.id} hue={hueFor(accounts, account.id)} size={24} />
          <strong>{account.label}</strong>
          <span>{chat.unread && "Unread · "}{chat.phase === "idle" ? (chat.reply ? "Replied" : "Idle") : chat.phase}</span>
          <button aria-pressed={pinned} onClick={() => setPins(old => pinned ? old.filter(k => k !== key) : [...old,key])}>{pinned ? "Unpin" : "Pin"}</button>
        </header>
        <button className="board-chat" onClick={() => void openChat(account.id,chat.session,show).catch(() => setFailure("Couldn’t open that chat."))}>
          <b>{chat.title}</b>
          <span>{chat.reply || "Waiting for a reply…"}</span>
          <small>{chat.at ? new Date(chat.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : ""}{chat.at ? " · " : ""}Open chat ↗</small>
        </button>
      </article>;
    })}</div>
  </section>;
}
