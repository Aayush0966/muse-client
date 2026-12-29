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

export function OpenChats({ accounts, show }: Destinations) {
  const [rows, setRows] = useState<Chats>();
  const [failure, setFailure] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let closed = false, busy = false, dirty = false;
    let timer: number | undefined;
    function schedule() {
      dirty = true;
      if (!closed && !busy && !document.hidden && timer === undefined) timer = window.setTimeout(refresh, 750);
    }
    async function refresh() {
      timer = undefined;
      if (closed || document.hidden || busy) return;
      busy = true;
      dirty = false;
      try {
        const next = await invoke<Chats>("desk_chats", { previews: false });
        if (!closed) { setRows(next); setError(""); }
      } catch { if (!closed) setError("Couldn’t refresh chats."); }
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
  const cards = accounts.flatMap(account => (rows?.[account.id] ?? []).filter(chat => chat.phase).map(chat => ({
    account, chat, key: JSON.stringify([account.id, chat.session])
  })));
  if (!cards.length && !error) return null;
  return <section className="today-chats">
    <h2>Open chats <small>{cards.length}</small></h2>
    {(error || failure) && <p role="alert">{error || failure}</p>}
    {cards.map(({ account, chat, key }) => (
      <button key={key} onClick={() => void openChat(account.id, chat.session, show).catch(() => setFailure("Couldn’t open that chat."))}>
        <Mark name={account.label} account={account.id} hue={hueFor(accounts, account.id)} size={22} />
        <span>{account.label}</span>
        <strong>{chat.title}</strong>
        <small className={chat.phase}>{chat.phase === "idle" ? chat.unread ? "New reply" : "Idle" : chat.phase}</small>
      </button>
    ))}
  </section>;
}
