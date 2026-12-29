import { invoke } from "@tauri-apps/api/core";
import type { Account } from "../types";

type Row = { session: string | null; title: string; reply?: string; phase: string; unread: boolean; at?: number };
export type Chats = Record<string, Row[]>;
export type Destinations = { accounts: Account[]; show: (tab: string, account: string) => void };

export async function openChat(id: string, session: string | null, show: Destinations["show"]) {
  await invoke("desk_switch", { id, session });
  show(id, id);
}
