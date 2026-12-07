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
  /** A chat tab's account has a login. */
  signed_in: boolean;
  /** Changes with the Muse's picture (chat tabs). */
  avatar: string | null;
};
export type LightStatus = {
  id: string;
  /** Another account showing the same Muse. */
  same_as: string | null;
  signed_in: boolean;
  source: string | null;
  sources: { id: string; label: string }[];
};

export type Permission = "allow" | "ask" | "off";
export type ToolInput = {
  name: string;
  label: string;
  type: "repo" | "folder" | "url" | "choice" | "text";
  options: { label: string; value: string }[];
};
// Mirrors get_agent_config in src-tauri/src/agents.rs.
export type Tool = {
  name: string;
  title: string;
  group: string;
  description: string;
  kind: "steps" | "command";
  inputs: ToolInput[];
  permissions: Record<string, Permission>;
};
export type AgentConfig = {
  plugins: Tool[];
  plugin_errors: string[];
  inbox: Record<string, number>;
};
export type Places = { repos: string[]; folders: string[] };
export type Skill = {
  name: string;
  title: string;
  description: string;
  enabled: boolean;
  content: string | null;
  /** GitHub repository, for the bundled ones that have one. */
  source: string | null;
  /** More files than the main one (a folder skill). */
  files: string[];
};
export type Note = { value: string; by: string | null; at: number };
export type Handoff = { id: number; from: string | null; to: string; message: string; at: number };
// Mirrors src-tauri/src/approvals.rs.
export type Approval = {
  id: number;
  account: string | null;
  title: string;
  detail: string;
  tool: string | null;
  always: boolean;
  at: number;
};
export type Activity = { account: string | null; text: string; outcome: string; at: number };
export type Approvals = { pending: Approval[]; history: Activity[] };
export type Settings = { notify_approvals: boolean; notify_finished: boolean; keep_running: boolean };
export type View = "tools" | "skills" | "shared" | "usage" | "settings";

// Mirrors Usage in src-tauri/src/gateway/usage.rs.
export type Meter = { label: string; value: string; percent: number | null };
export type Usage = { plan: string; main: Meter; extra: Meter | null; note: string | null };
