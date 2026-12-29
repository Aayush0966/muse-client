export type Account = { id: string; label: string };
export type MuseActivity = { account_id: string; name: string | null; action: string | null };
// Mirrors TabStatus in src-tauri/src/tabs.rs.
export type TabStatus = {
  browser_steps?: [number, string][];
  acting?: boolean;
  tab_id: string;
  kind: "chat" | "page";
  account_id: string;
  url: string;
  title: string | null;
  working: boolean;
  /** Unified phase from Rust: idle/working/waiting/reconnecting/error. */
  phase: "idle" | "working" | "waiting" | "reconnecting" | "error";
  working_since_ms: number | null;
  activity: string | null;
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
  /** A workflow stopped here for a yes (approvals.rs). */
  gate: boolean;
  at: number;
  /** Seconds; when it stops waiting. */
  expires_at: number | null;
};
/** `in_pill`: the ones the pill is asking right now. */
export type Approvals = { pending: Approval[]; in_pill?: number[] };
export type MemorySyncState = "not_synced" | "syncing" | "synced" | "outdated" | "failed";

// Mirrors MemoryStatus in src-tauri/src/gateway/service.rs.
export interface AccountMemoryStatus {
  account: string;
  signed_in: boolean;
  state: MemorySyncState;
  updated: boolean;
  outdated: boolean;
  syncing: boolean;
  spec_version: number;
  current_spec_version: number;
  updated_at_ms: number | null;
  last_error: string | null;
}

// Mirrors ViewMemorySync in src-tauri/src/gateway/service.rs.
export interface ViewMemorySync {
  state: MemorySyncState;
  updated: boolean;
  updated_at_ms: number | null;
  error: string | null;
}

export type Settings = {
  notify_approvals: boolean;
  notify_finished: boolean;
  keep_running: boolean;
  app_tools: boolean;
  allowed_folders: string[];
  desktop_access: boolean;
  shell_access: boolean;
  theme: string;
  /** Percent. */
  text_size: number;
  compact: boolean;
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
/** `chat` is the open Muse's chat or page tab; the rest are drawn here. */
export type View = "now" | "chat" | "meetings" | "workflows" | "settings" | "debug";
/** A longer task a Muse finished (tabs.rs). */
export type Finished = { account: string; title: string | null; at: number };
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
export type Usage = { plan: string; main: Meter; extra: Meter | null; note: string | null; history: { today: string; daily: Record<string, number>; month: number } | null };

/** A Muse silently listening to a Google Meet call (src-tauri/src/meet/mod.rs). */
export type Meeting = {
  id: number;
  account: string;
  muse: string;
  /** The name people in the call see. */
  shown: string;
  link: string;
  title: string;
  phase: "opening" | "lobby" | "waiting" | "hand" | "in" | "summary" | "over" | "failed";
  note: string;
  since: number;
  hear: boolean;
  thinking: boolean;
  /** Live words being spoken in the call right now. */
  now: string;
  /** Live streaming reply from Muse to your private question. */
  reply_now: string;
  lines: { who: "call"; text: string; at: number }[];
  chat: { who: "you" | "muse"; text: string; at: number }[];
  summary: string;
  session: string | null;
};

// Mirrors src-tauri/src/pill.rs.
export type PillVoice = "Heart" | "Michael";
export type PillPace = 0 | 1 | 2;
export type PillConfig = {
  enabled: boolean;
  voice_enabled: boolean;
  auto_hide: boolean;
  awake_secs: number;
  voice: PillVoice;
  pace: PillPace;
  reduced_motion: boolean;
};
export type KwsDownload = {
  status: string;
  progress: number | null;
  error: string | null;
};
export type PillStatus = {
  supported: boolean;
  platform: string;
  wayland: boolean;
  python3: string | null;
  layer_shell: string | null;
  ears_path: string | null;
  voice_path: string | null;
  ears_ready: boolean;
  ears_reason: string | null;
  voice_ready: boolean;
  voice_reason: string | null;
  echo_cancel_ready: boolean;
  kws_ready: boolean;
  kws_path: string | null;
  kws_downloading: KwsDownload | null;
  running: boolean;
  visible: boolean;
  muted: boolean;
  snooze_until_ms: number | null;
  last_error: string | null;
  config: PillConfig;
};
