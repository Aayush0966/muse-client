export type Account = { id: string; label: string };
export type AttachedFile = { path: string; name: string };
export type MuseActivity = { account_id: string; name: string | null; action: string | null };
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
  muses: MuseActivity[];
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

// What the shell reads from get_agent_config in src-tauri/src/agents.rs.
export type AgentConfig = { inbox: Record<string, number> };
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
  /** "Allow for this session" is offered; it is answered as `always`. */
  session: boolean;
  at: number;
};
export type Approvals = { pending: Approval[] };
export type Settings = {
  notify_approvals: boolean;
  notify_finished: boolean;
  keep_running: boolean;
  app_tools: boolean;
  ssh_access: boolean;
  allowed_folders: string[];
  desktop_access: boolean;
  shell_access: boolean;
};
// Mirrors View and Status in src-tauri/src/relay.rs.
export type RelayView = {
  paired: boolean;
  enabled: boolean;
  url: string;
  slot: string;
  revoked: boolean;
  /** Hashes only: safe to show and copy. */
  enroll: string;
  status: { state: "off" | "connecting" | "connected" | "disconnected"; since: number; error: string | null; calls: number };
};
export type View = "skills" | "shared" | "activity" | "workspace" | "playground" | "usage" | "settings" | "debug";
// Mirrors State in src-tauri/src/update.rs.
export type UpdateState = {
  phase: "idle" | "checking" | "confirm" | "downloading" | "installed" | "current" | "blocked" | "failed";
  message: string;
  detail: string;
  changes: string[];
  version: string;
};
// Mirrors Usage in src-tauri/src/gateway/usage.rs.
export type Meter = { label: string; value: string; percent: number | null };
export type Usage = { plan: string; main: Meter; extra: Meter | null; note: string | null };
