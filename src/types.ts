export type Account = { id: string; label: string };
export type AttachedFile = { path: string; name: string };
// Mirrors TabStatus in src-tauri/src/tabs.rs.
export type TabStatus = {
  tab_id: string;
  kind: "chat" | "page";
  account_id: string;
  url: string;
  title: string | null;
  working: boolean;
  working_ms_left: number;
  takeover: boolean;
  muse_here: boolean;
  muse_by: string | null;
  muse_name: string | null;
  shown: boolean;
  by_muse: boolean;
  unseen: boolean;
  attention: string | null;
  /** A page tab sleeping to save memory; it wakes when opened. */
  asleep: boolean;
  /** The chat changed while you weren't looking. */
  unread: boolean;
  /** The agent (account id) that claimed this tab. */
  claimed_by: string | null;
};
export type QuickItem = { key: string; label: string; sub: string; pick: () => void };
// Mirrors get_agent_config in src-tauri/src/agents.rs.
export type AgentConfig = {
  plugins: { name: string; description: string; kind: "steps" | "command"; params: Record<string, string> }[];
  plugin_errors: string[];
  plugins_off: Record<string, string[]>;
  inbox: Record<string, number>;
  plugins_dir: string;
  skills_dir: string;
};
export type Note = { value: string; by: string | null; at: number };
