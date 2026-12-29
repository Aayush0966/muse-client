// The light chat inside the app. Each signed-in account has one connection and
// one watcher task: it reads history (the source of truth) and approvals,
// tells the account's chat page what changed, and feeds the same "working",
// unread and notification signals the website view produced. Several chats of
// one account can be open at once: the one on screen lives in `Track`'s own
// fields (the view the page draws), the others keep their state in
// `Track::chats` and are refreshed and answered in the background, so a chat
// the user left keeps working — and its app-tool requests are still run —
// while another chat is on screen.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, EventTarget, Manager};
use tokio::sync::Notify;

use crate::approvals::ApprovalMode;

use super::apptools::{self, Mention, Memory, Outcome};
use super::chat::{self, Approval, Message};
use super::conn::{Call, Gateway};
use super::error::{Error, Kind, Result};
use super::progress::{self, Activity, Effect};
use super::{login, ops, routes};

const PAGE_SIZE: u32 = 40;
const MAX_PAGE: u32 = 200;
/// Muse often adds files a while after its text.
const SETTLE: Duration = Duration::from_secs(8);
const MAX_AVATAR: usize = 25 * 1024 * 1024;
/// A status not repeated for this long is stale.
/// A busy status stands until an idle status replaces it; this only
/// guards a missed idle event. Ten minutes hid long subagent runs:
/// the status expired, the working bar vanished, work looked stopped.
const STATUS_MS: i64 = 2 * 60 * 60 * 1000;
/// A silent "is responding" status (with no active draft or tool) expires
/// quickly so a missed/reordered idle event never leaves "Working / is
/// responding" stuck underneath a finished reply.
const RESPONDING_MS: i64 = 20_000;
/// After Stop, Muse's own wind-down can still report "busy" or start a tool
/// for a few seconds. None of that is work the user asked for: Stop means
/// the status clears at once and stays clear.
const STOP_GRACE_MS: i64 = 20_000;
/// Tool entries the page is given.
const SHOWN_ACTIVITY: usize = 120;
/// Bounded in-memory LRU cache for media files so scrolling never re-fetches
/// images over the tunnel while keeping RAM strictly capped.
const MEDIA_CACHE_MAX_BYTES: usize = 12 * 1024 * 1024;
const MEDIA_CACHE_MAX_ITEM: usize = 6 * 1024 * 1024;
/// Minimum interval between streaming `delta.text_append` UI snapshots (~35 fps).
const STREAM_PUBLISH_MS: u64 = 28;
/// Event emitted to `main` whenever any account's Muse memory sync status changes.
const MEMORY_CHANGED_EVENT: &str = "memory://changed";
/// Maximum wait for Muse to confirm the one-time curated memory bootstrap.
const MEMORY_SYNC_TIMEOUT: Duration = Duration::from_secs(120);
/// Cooldown after a failed automatic memory bootstrap before auto-retrying on send.
const MEMORY_AUTO_RETRY_COOLDOWN_MS: i64 = 10 * 60 * 1000;

#[derive(Default)]
struct MediaCache {
    entries: VecDeque<(String, String, Arc<[u8]>)>,
    total_bytes: usize,
}

impl MediaCache {
    fn get(&mut self, account: &str, route: &str) -> Option<Arc<[u8]>> {
        let pos = self.entries.iter().position(|(a, r, _)| a == account && r == route)?;
        let entry = self.entries.remove(pos)?;
        let bytes = Arc::clone(&entry.2);
        self.entries.push_back(entry);
        Some(bytes)
    }

    fn put(&mut self, account: &str, route: String, bytes: Arc<[u8]>) {
        if bytes.is_empty() || bytes.len() > MEDIA_CACHE_MAX_ITEM {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(a, r, _)| a == account && r == &route) {
            if let Some((_, _, old)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old.len());
            }
        }
        while self.total_bytes + bytes.len() > MEDIA_CACHE_MAX_BYTES {
            let Some((_, _, evicted)) = self.entries.pop_front() else {
                self.total_bytes = 0;
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted.len());
        }
        self.total_bytes += bytes.len();
        self.entries.push_back((account.to_string(), route, bytes));
    }

    fn clear_account(&mut self, account: &str) {
        self.entries.retain(|(a, _, bytes)| {
            if a == account {
                self.total_bytes = self.total_bytes.saturating_sub(bytes.len());
                false
            } else {
                true
            }
        });
    }
}

fn media_cache() -> &'static Mutex<MediaCache> {
    static CACHE: OnceLock<Mutex<MediaCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(MediaCache::default()))
}

#[derive(PartialEq, Clone, Copy)]
struct Observed {
    effect: Effect,
    stream_dirty: bool,
}

/// What the account remembers besides the login itself.
#[derive(Serialize, Deserialize, Default, Clone)]
struct Saved {
    source: String,
    source_label: String,
    node_id: String,
    /// The Muse computer the login opens, once it has connected.
    #[serde(default)]
    vm: String,
}

/// One open chat, for the tab strip over the conversation.
#[derive(Serialize, Clone, Default, PartialEq)]
pub(crate) struct ChatTab {
    /// None is the main chat.
    session: Option<String>,
    title: String,
    working: bool,
    /// Unified phase (progress::Phase): idle/working/waiting/reconnecting/error.
    phase: &'static str,
    working_since_ms: Option<i64>,
    unread: bool,
    active: bool,
    /// A temporary chat: deleted when closed, never saved here.
    temporary: bool,
}

/// Compact Muse memory bootstrap state included on `View` (`chat://state`).
#[derive(Serialize, Clone, PartialEq, Debug)]
pub(crate) struct ViewMemorySync {
    pub state: &'static str,
    pub updated: bool,
    pub updated_at_ms: Option<i64>,
    pub error: Option<String>,
}

impl Default for ViewMemorySync {
    fn default() -> Self {
        Self { state: "not_synced", updated: false, updated_at_ms: None, error: None }
    }
}

/// Full per-account Muse memory bootstrap status for Settings & chat controls.
#[derive(Serialize, Clone, PartialEq, Debug)]
pub(crate) struct MemoryStatus {
    pub account: String,
    pub signed_in: bool,
    /// "syncing" | "synced" | "outdated" | "failed" | "not_synced"
    pub state: &'static str,
    pub updated: bool,
    pub outdated: bool,
    pub syncing: bool,
    pub spec_version: u32,
    pub current_spec_version: u32,
    pub updated_at_ms: Option<i64>,
    pub last_error: Option<String>,
}

/// Everything the chat page draws.
#[derive(Serialize, Clone, Default, PartialEq)]
pub(crate) struct View {
    account: String,
    /// None is the main chat.
    session: Option<String>,
    messages: Vec<Message>,
    /// Count, sequence and ID of the last unchanged row, only for streaming frames.
    #[serde(skip_serializing_if = "Option::is_none")]
    prefix: Option<(usize, i64, String)>,
    approvals: Vec<Approval>,
    approval_mode: ApprovalMode,
    /// Work mode: app browser, the other Muse, skills, interactive replies.
    /// Chat mode: discussion and research.
    work_mode: bool,
    app_tools: bool,
    /// "connecting", "online", "offline", "expired" or "signed_out".
    connection: &'static str,
    error: Option<String>,
    name: Option<String>,
    /// Changes with the Muse's picture.
    avatar: Option<String>,
    working: bool,
    /// Unified phase for this chat; every surface renders this, none
    /// computes its own status.
    phase: &'static str,
    working_since_ms: Option<i64>,
    more: bool,
    // Filled in when the view is handed out.
    /// What Muse is doing right now.
    status: Option<progress::Status>,
    /// Tools it used in this chat.
    activity: Vec<Activity>,
    /// Questions from tools on this computer.
    local: Vec<crate::approvals::Request>,
    /// Every chat open in this account, in the order opened.
    tabs: Vec<ChatTab>,
    /// This chat is temporary: nothing of it is kept, and closing deletes it.
    temporary: bool,
    /// Curated Muse memory bootstrap status for this account.
    memory_sync: ViewMemorySync,
}

#[cfg(test)]
impl View {
    /// Drafts can overlap. Include the whole mutable tail so a skipped
    /// intermediate frame never loses a chunk or changes message order.
    fn stream_frame(mut self) -> Self {
        let count = self.messages.iter().take_while(|m| m.done).count();
        if count > 0 {
            let last = &self.messages[count - 1];
            self.prefix = Some((count, last.seq, last.id.clone()));
            self.messages.drain(..count);
        }
        self
    }
}

/// One chat's own state while it is not on screen. The chat on screen keeps
/// the same fields on `Track` itself; switching stashes and restores them, so
/// nothing about a chat is lost by looking at another one.
#[derive(Default, Clone)]
struct ChatState {
    messages: Vec<Message>,
    limit: u32,
    newest: i64,
    primed: bool,
    baseline: Option<i64>,
    sent: Option<Instant>,
    replied: Option<Instant>,
    /// Tool rounds since the user last spoke in this chat.
    rounds: u32,
    /// Running what Muse asked for in this chat.
    acting: bool,
    /// Raised by Stop in this chat, so a running request is not answered.
    halts: u64,
    /// Muse said something here while another chat was on screen.
    unread: bool,
}

impl ChatState {
    fn fresh() -> Self {
        Self { limit: PAGE_SIZE, ..Self::default() }
    }
}

#[derive(Default)]
struct Track {
    view: View,
    published_session: Option<String>,
    limit: u32,
    newest: i64,
    /// Old messages are not news.
    primed: bool,
    baseline: Option<i64>,
    sent: Option<Instant>,
    replied: Option<Instant>,
    approvals_read: Option<Instant>,
    approval_modes: HashMap<Option<String>, ApprovalMode>,
    main_session_id: Option<String>,
    /// Whether `sessions.list` has populated `main_session_id` and thread titles.
    sessions_primed: bool,
    layout: super::open_tabs::Layout,
    /// Whether an automatic decision succeeded, until Muse drops the approval.
    approval_attempts: HashMap<String, bool>,
    /// Text waiting to appear in the message box.
    draft: Option<String>,
    /// Status of each chat.
    statuses: HashMap<String, progress::Status>,
    /// When each chat's current run started (ms), for elapsed labels.
    working_since: HashMap<String, i64>,
    /// When the user last pressed Stop in each chat (ms), until they send
    /// again. Work reported from before it (and its short wind-down) is over.
    stopped: HashMap<String, i64>,
    /// Sending again clears the stop grace period, but must not revive earlier task reports.
    task_cutoff: HashMap<String, i64>,
    log: Vec<Activity>,
    log_dirty: bool,
    memory: Memory,
    /// Tool rounds since the user last spoke.
    rounds: u32,
    /// Running what Muse asked for.
    acting: bool,
    /// Raised by Stop, so a running request is not answered.
    halts: u64,
    /// The instructions on the Muse computer are up to date.
    context_checked: bool,
    context_retry: Option<Instant>,
    /// `memory` changed and is not saved yet.
    memory_dirty: bool,
    /// Open chats that are not on screen, by session (None is the main chat).
    chats: HashMap<Option<String>, ChatState>,
    /// Every open chat, in the order opened; the one on screen is in here too.
    open: Vec<Option<String>>,
    /// Chat names, as the session list last gave them.
    titles: HashMap<Option<String>, String>,
    /// Temporary chats: kept out of every file this app writes, and deleted
    /// when closed (or at the next start, if the app quit first).
    temp: HashSet<String>,
    /// Live assistant replies streaming over `chat.subscribe`.
    drafts: Vec<progress::LiveDraft>,
    /// Per-stream sequence cursors for the current `chat.subscribe` connection.
    seqs: progress::SeqCursors,
    /// Chats currently running a voice-originated pill turn: ApprovalMode::All
    /// is capped via the voice seatbelt so destructive/desktop actions ask.
    voice_turns: HashSet<Option<String>>,
    /// Cached VM id for this account (mirrors `chat.json` / `gateway.vm`).
    vm: String,
    /// True while a one-time curated Muse memory bootstrap turn is in flight.
    syncing_memory: bool,
}

pub(crate) struct Account {
    id: String,
    gateway: tokio::sync::Mutex<Option<Gateway>>,
    deciding: tokio::sync::Mutex<()>,
    memory_sync_lock: tokio::sync::Mutex<()>,
    track: Mutex<Track>,
    wake: Notify,
    stopped: AtomicBool,
}

#[derive(Default)]
pub(crate) struct Light(Mutex<HashMap<String, Arc<Account>>>);

pub(crate) fn dir(id: &str) -> PathBuf {
    login::config_dir().join("accounts").join(crate::sanitize_id(id))
}

fn cookie_file(id: &str) -> PathBuf {
    dir(id).join("cookies.txt")
}

fn saved(id: &str) -> Saved {
    std::fs::read_to_string(dir(id).join("chat.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn store(id: &str, saved: &Saved) -> Result<()> {
    let text = serde_json::to_string_pretty(saved).map_err(|e| Error::failed("save", e))?;
    login::write_private(&dir(id).join("chat.json"), &text).map_err(|e| Error::failed("save", e))
}

/// The WebKit cookie jar of the account's website view.
fn app_jar(app: &AppHandle, id: &str) -> PathBuf {
    crate::profile_dir(app, id).map(|d| d.join("cookies")).unwrap_or_default()
}

/// Whether this account has a login.
pub(crate) fn signed_in(id: &str) -> bool {
    cookie_file(id).is_file()
}

fn avatar_file(id: &str) -> PathBuf {
    dir(id).join("avatar")
}

/// Changes when the account's Muse gets a new picture; None without one.
fn avatar_revision(id: &str) -> Option<String> {
    let modified = std::fs::metadata(avatar_file(id)).ok()?.modified().ok()?;
    Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis().to_string())
}

/// Keep a copy of the Muse's picture, fetched again when it changes.
async fn keep_avatar(gateway: &Gateway, id: &str, identity: &Value) {
    let Some(path) = identity["avatar"]["image_path"].as_str() else { return };
    let version = format!("{path} {}", identity["avatar"]["assets_revision"]);
    let marker = dir(id).join("avatar.from");
    if avatar_file(id).is_file() && std::fs::read_to_string(&marker).is_ok_and(|v| v == version) {
        return;
    }
    let Some(route) = chat::media_path(path) else { return };
    if let Ok(bytes) = gateway.media(route).await {
        if bytes.len() <= MAX_AVATAR && login::write_private(&avatar_file(id), bytes).is_ok() {
            let _ = login::write_private(&marker, version);
        }
    }
}

fn kept<T: serde::de::DeserializeOwned + Default>(id: &str, name: &str) -> T {
    std::fs::read_to_string(dir(id).join(name))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn keep<T: Serialize>(id: &str, name: &str, value: &T) {
    match serde_json::to_string(value) {
        Ok(text) => {
            if let Err(e) = login::write_private(&dir(id).join(name), text) {
                crate::debug::error(&format!("Muse light chat: could not save {name}: {e}"));
            }
        }
        Err(e) => crate::debug::error(&format!("Muse light chat: could not save {name}: {e}")),
    }
}

/// The tool list as saved, with nothing left "running" from before.
fn saved_activity(id: &str) -> Vec<Activity> {
    let mut log: Vec<Activity> = kept(id, "activity.json");
    for entry in log.iter_mut().filter(|a| a.state == "running") {
        entry.state = "failed".into();
        entry.output = "the app closed before this finished".into();
    }
    log
}

fn existing(app: &AppHandle, id: &str) -> Option<Arc<Account>> {
    app.state::<Light>().0.lock().ok()?.get(id).cloned()
}

/// The account's state, starting its watcher the first time.
fn account(app: &AppHandle, id: &str) -> Result<Arc<Account>> {
    if !signed_in(id) {
        return Err(Error::new("chat", Kind::Auth, "this Muse is not signed in"));
    }
    let state = app.state::<Light>();
    let mut accounts = state.0.lock().map_err(|e| Error::failed("chat", e))?;
    if let Some(found) = accounts.get(id) {
        return Ok(found.clone());
    }
    let memory: Memory = kept(id, "app.json");
    let vm = saved(id).vm;
    let work_mode = apptools::work_mode(&memory, "main");
    // Presets picked before the last restart still hold.
    let approval_modes: HashMap<Option<String>, ApprovalMode> = memory
        .approvals
        .iter()
        .map(|(key, mode)| ((key != "main").then(|| key.clone()), *mode))
        .collect();
    let approval_mode = approval_modes.get(&None).copied().unwrap_or_default();
    let created = Arc::new(Account {
        id: id.to_string(),
        gateway: Default::default(),
        deciding: Default::default(),
        memory_sync_lock: Default::default(),
        track: Mutex::new(Track {
            view: View { account: id.to_string(), connection: "connecting", work_mode, approval_mode, ..View::default() },
            open: vec![None],
            layout: kept(id, "open-tabs.json"),
            limit: PAGE_SIZE,
            log: saved_activity(id),
            memory,
            approval_modes,
            vm,
            ..Track::default()
        }),
        wake: Notify::new(),
        stopped: AtomicBool::new(false),
    });
    accounts.insert(id.to_string(), created.clone());
    tauri::async_runtime::spawn(clear_temp(app.clone(), created.clone()));
    tauri::async_runtime::spawn(watch(app.clone(), created.clone()));
    Ok(created)
}

/// Stop an account's watcher and drop its connection.
fn stop(app: &AppHandle, id: &str) {
    let removed = app.state::<Light>().0.lock().ok().and_then(|mut a| a.remove(id));
    if let Some(account) = removed {
        account.stopped.store(true, Ordering::Relaxed);
        account.wake.notify_one();
    }
    if let Ok(mut cache) = media_cache().lock() {
        cache.clear_account(id);
    }
    crate::approvals::sync_muse(app, id, &[]);
}

/// The user removed the account: its saved login goes too.
pub(crate) fn forget(app: &AppHandle, id: &str) {
    // Or a sign-in still open would save a login for it afterwards.
    super::signin::close(app, Some(id));
    super::call::stop_if(app, Some(id));
    stop(app, id);
    let _ = std::fs::remove_dir_all(dir(id));
}

/// Called with the account list: watch the signed-in ones, even unopened, so
/// approvals and replies reach the user.
pub(crate) fn sync(app: &AppHandle, ids: &HashSet<String>) {
    let running: Vec<String> = app
        .state::<Light>()
        .0
        .lock()
        .map(|a| a.keys().cloned().collect())
        .unwrap_or_default();
    for id in running.iter().filter(|id| !ids.contains(*id)) {
        stop(app, id);
    }
    for id in ids.iter().filter(|id| signed_in(id)) {
        let _ = account(app, id);
    }
    crate::pill::sync_accounts(app);
}

impl Account {
    /// Drop the cached connection so the next use reconnects (and wakes the
    /// Muse computer). A 502 from the computer does not close the tunnel, so
    /// without this a sleeping computer would fail every read on the same
    /// connection forever.
    async fn drop_gateway(&self) {
        let mut slot = self.gateway.lock().await;
        *slot = None;
    }

    /// The open connection, making one if needed.
    async fn gateway(&self, app: &AppHandle) -> Result<Gateway> {
        let mut slot = self.gateway.lock().await;
        if let Some(gateway) = slot.as_ref().filter(|g| !g.is_closed()) {
            return Ok(gateway.clone());
        }
        let jar = login::load(&cookie_file(&self.id))?;
        let gateway = match Gateway::connect(&login::header(&jar)).await {
            // The browser may hold a newer login than the copy.
            Err(error) if error.kind == Kind::Auth => {
                let source = login::Source { id: saved(&self.id).source, label: String::new() };
                match login::read(&source, &app_jar(app, &self.id)) {
                    Ok(fresh) if fresh != jar => {
                        let gateway = Gateway::connect(&login::header(&fresh)).await?;
                        // The browser may have switched to someone else.
                        let before = saved(&self.id).vm;
                        if !before.is_empty() && before != gateway.vm {
                            return Err(error);
                        }
                        login::save(&cookie_file(&self.id), &fresh)?;
                        gateway
                    }
                    _ => return Err(error),
                }
            }
            other => other?,
        };
        let mut kept = saved(&self.id);
        if kept.vm != gateway.vm {
            kept.vm = gateway.vm.clone();
            store(&self.id, &kept)?;
        }
        let vm_changed = self
            .change(|t| {
                let changed = t.vm != gateway.vm;
                if changed {
                    t.vm = gateway.vm.clone();
                }
                changed
            })
            .unwrap_or(false);
        if vm_changed {
            emit_memory_changed(app);
        }
        *slot = Some(gateway.clone());
        Ok(gateway)
    }

    fn change<T>(&self, f: impl FnOnce(&mut Track) -> T) -> Option<T> {
        self.track.lock().ok().map(|mut t| f(&mut t))
    }

    fn view(&self) -> View {
        self.change(|t| t.view.clone()).unwrap_or_default()
    }

    fn approval_mode(&self, session: &Option<String>) -> ApprovalMode {
        self.change(|t| {
            let raw = t.approval_modes.get(session).copied().unwrap_or_default();
            crate::pill::cap_for_voice(raw, t.voice_turns.contains(session))
        })
        .unwrap_or_default()
    }

    /// The view with the live extras. When `stream_only` is true, skips cloning
    /// the immutable `done` message prefix so 35fps streaming frames only clone
    /// the active tail.
    fn snapshot_inner(&self, app: &AppHandle, stream_only: bool) -> View {
        let mut view = self
            .change(|t| {
                let prefix_len = if stream_only {
                    t.view.messages.iter().take_while(|m| m.done).count()
                } else {
                    0
                };
                let mut view = if stream_only {
                    let prefix = if prefix_len > 0 {
                        let last = &t.view.messages[prefix_len - 1];
                        Some((prefix_len, last.seq, last.id.clone()))
                    } else {
                        None
                    };
                    View {
                        account: t.view.account.clone(),
                        session: t.view.session.clone(),
                        messages: t.view.messages[prefix_len..].to_vec(),
                        prefix,
                        approvals: t.view.approvals.clone(),
                        approval_mode: t.view.approval_mode,
                        work_mode: t.view.work_mode,
                        app_tools: t.view.app_tools,
                        connection: t.view.connection,
                        error: t.view.error.clone(),
                        name: t.view.name.clone(),
                        avatar: t.view.avatar.clone(),
                        working: t.view.working,
                        phase: t.view.phase,
                        working_since_ms: t.view.working_since_ms,
                        more: t.view.more,
                        status: None,
                        activity: Vec::new(),
                        local: Vec::new(),
                        tabs: Vec::new(),
                        temporary: false,
                        memory_sync: ViewMemorySync::default(),
                    }
                } else {
                    t.view.clone()
                };
                let key = apptools::key(view.session.as_deref());
                let now = Instant::now();
                let now_ms = ops::now_ms();
                progress::merge_drafts_with_prefix(
                    &t.view.messages[..prefix_len],
                    &mut view.messages,
                    &t.drafts,
                    &view.session,
                    |at| before_stop(t, &key, at),
                );
                let mine: Vec<&Activity> = t.log.iter().filter(|a| a.session == view.session).collect();
                view.activity = mine[mine.len().saturating_sub(SHOWN_ACTIVITY)..].iter().map(|a| (*a).clone()).collect();
                view.tabs = tabs(t, now);
                let (phase, since) = phase_of(t, &view.session.clone(), now);
                view.phase = phase.as_str();
                view.working_since_ms = since;
                view.working = phase.active();
                // Prefer an active running tool's exact redacted command/action over
                // generic server status text, and ensure a busy status is always
                // present whenever the chat phase is Working (e.g. mid-turn switch).
                let tool_label = active_tool_pill_label(&t.log, &view.session);
                view.status = if let Some(label) = tool_label {
                    Some(progress::Status {
                        busy: true,
                        text: label,
                        emoji: None,
                        at_ms: now_ms,
                        code: "tool".into(),
                        session: view.session.clone(),
                    })
                } else {
                    t.statuses
                        .get(&key)
                        .filter(|s| live_busy(t, &key, s))
                        .cloned()
                        .or_else(|| {
                            (phase == progress::Phase::Working).then(|| progress::Status {
                                busy: true,
                                text: "Thinking…".into(),
                                emoji: None,
                                at_ms: since.unwrap_or(now_ms),
                                code: "working".into(),
                                session: view.session.clone(),
                            })
                        })
                };
                view.temporary = view.session.as_ref().is_some_and(|s| t.temp.contains(s));
                let mem_status = memory_status_from(&self.id, true, &t.vm, &t.memory.memory_sync, t.syncing_memory);
                view.memory_sync = view_memory_sync(&mem_status);
                view
            })
            .unwrap_or_default();
        view.app_tools = crate::agents::settings(app).app_tools;
        view.local = crate::approvals::local_for(app, &self.id);
        view
    }

    /// The view with the live extras.
    fn snapshot(&self, app: &AppHandle) -> View {
        self.snapshot_inner(app, false)
    }

    fn publish(&self, app: &AppHandle) {
        // Serialize changes in tab order. Never overwrite the saved workspace
        // with the initial main-only view while the gateway reconnects.
        let switched = self.change(|t| {
            if t.sessions_primed && !self.stopped.load(Ordering::Relaxed) {
                let next = super::open_tabs::Layout::capture(t.layout.vm(), &t.open, &t.view.session, &t.temp);
                if next != t.layout {
                    keep(&self.id, "open-tabs.json", &next);
                    t.layout = next;
                }
            }
            let switched = t.published_session != t.view.session;
            if switched {
                t.published_session.clone_from(&t.view.session);
            }
            switched
        }).unwrap_or(false);
        if switched {
            let _ = crate::layout_visible(app);
            crate::tabs::changed(app);
        }
        // Only invalidate. Reply text stays inside the main window's on-demand snapshot.
        let _ = app.emit_to(EventTarget::webview("main"), "desk://changed", ());
        let label = crate::webview_label(&self.id);
        if app.get_webview(&label).is_some() {
            let _ = app.emit_to(EventTarget::webview(label), "chat://state", self.snapshot(app));
        }
        if let Some((phase, since, activity, name)) = self.change(|t| account_status(t, Instant::now())) {
            crate::tabs::sync_account_status(app, &self.id, phase, since, activity, name);
        }
    }

    /// Lightweight coalesced frame push for `delta.text_append` streaming chunks:
    /// updates the open chat webview without spamming `desk://changed`, disk
    /// writes, or Wayland pill account syncs on every token.
    fn publish_stream(&self, app: &AppHandle) {
        // Keep receiving tokens, but don't clone and serialize history for a
        // webview hidden behind Settings or another account.
        let shell = app.state::<crate::AppState>();
        if shell.covered.load(Ordering::Relaxed)
            || !shell.visible_ids.lock().is_ok_and(|ids| ids.contains(&self.id))
        {
            return;
        }
        let label = crate::webview_label(&self.id);
        if app.get_webview(&label).is_some() {
            let view = self.snapshot_inner(app, true);
            let _ = app.emit_to(EventTarget::webview(label), "chat://state", view);
        }
    }

    /// Write the tool list and the app's memory of this Muse.
    fn persist(&self) {
        let hidden = |t: &Track, s: &Option<String>| s.as_ref().is_some_and(|s| t.temp.contains(s));
        if let Some((log, memory)) = self.change(|t| {
            let log = std::mem::take(&mut t.log_dirty).then(|| t.log.iter().filter(|a| !hidden(t, &a.session)).cloned().collect::<Vec<_>>());
            let mut memory = t.memory.clone();
            for s in &t.temp {
                memory.marks.remove(s);
                memory.modes.remove(s);
                memory.approvals.remove(s);
            }
            (log, memory)
        }) {
            if let Some(log) = log {
                keep(&self.id, "activity.json", &log);
            }
            keep(&self.id, "app.json", &memory);
        }
    }

    fn persist_log(&self) {
        if self.change(|t| t.log_dirty) == Some(true) {
            self.persist();
        }
    }

    /// A tool of this app changed state.
    fn log(&self, app: &AppHandle, entry: Activity) {
        self.change(|t| {
            progress::upsert(&mut t.log, entry);
            t.log_dirty = true;
        });
        self.publish(app);
    }

    /// A record from the live subscription.
    fn observe(&self, app: &AppHandle, record: &Value) -> Observed {
        let is_text_append = record["event"].as_str() == Some("delta.text_append");
        let (effect, show, pill_status) = self
            .change(|t| {
                if t.main_session_id.is_none() {
                    if let Some(main_id) = progress::main_session_hint(record) {
                        learn_main_session(t, main_id);
                    }
                }
                let session = progress::resolve_session(record, t.main_session_id.as_deref(), |id| {
                    let s = Some(id.to_string());
                    t.view.session == s
                        || t.open.contains(&s)
                        || t.chats.contains_key(&s)
                        || t.titles.contains_key(&s)
                        || t.temp.contains(id)
                        || t.statuses.contains_key(id)
                });
                if !t.seqs.accept(&session, record) {
                    return (Effect::Nothing, false, None);
                }
                let now_ms = ops::now_ms();
                if record["event"].as_str().is_some_and(|e| e.starts_with("approvals.")) {
                    t.approvals_read = None;
                }
                if let Some(effect) = progress::apply_delta_in(record, session.clone(), now_ms, &mut t.drafts) {
                    let key = apptools::key(session.as_deref());
                    match record["event"].as_str() {
                        Some("delta.message_start" | "delta.text_append") => {
                            // Keep an active "is responding" status fresh while
                            // text chunks are genuinely streaming in.
                            if let Some(s) = t.statuses.get_mut(&key).filter(|s| s.busy && s.is_responding()) {
                                s.at_ms = now_ms;
                            }
                        }
                        Some("delta.message_done") => {
                            let still_drafting =
                                t.drafts.iter().any(|d| d.session == session && progress::draft_live(d, now_ms));
                            let tool_running = t.log.iter().any(|a| a.session == session && tool_live(t, a));
                            if !still_drafting && !tool_running && t.statuses.get(&key).is_some_and(|s| s.busy && s.is_responding()) {
                                t.statuses.remove(&key);
                            }
                        }
                        _ => {}
                    }
                    t.view.working = is_working(t, Instant::now());
                    return (effect, effect == Effect::Show, None);
                }
                let log_before = t.log.len();
                let mut status = None;
                let effect = progress::apply_in(record, session.clone(), now_ms, &mut status, &mut t.log);
                // A background chat starting or stopping moves its tab dot,
                // even when nothing on screen changed.
                let mut show = false;
                let mut pill_status: Option<(Option<String>, String)> = None;
                if matches!(record["event"].as_str(), Some("delta.tool_start" | "delta.tool_done")) {
                    show = t.open.contains(&session);
                    if record["event"].as_str() == Some("delta.tool_start") {
                        if let Some(label) = active_tool_pill_label(&t.log, &session) {
                            pill_status = Some((session.clone(), label));
                        }
                    }
                }
                if let Some(status) = status {
                    show = show || t.open.contains(&status.session);
                    let key = apptools::key(status.session.as_deref());
                    let was_busy = t.statuses.get(&key).is_some_and(|s| s.busy);
                    if status.busy && !status.text.trim().is_empty() {
                        // Prefer an active running tool's exact command/detail over generic
                        // server activity labels like "Running shell commands".
                        let label = active_tool_pill_label(&t.log, &status.session)
                            .unwrap_or_else(|| status.text.clone());
                        pill_status = Some((status.session.clone(), label));
                    }
                    if !status.busy {
                        if progress::settle(&mut t.log, &status.session, now_ms) {
                            t.log_dirty = true;
                        }
                        t.drafts.retain(|d| d.session != status.session);
                        // A genuine busy -> idle transition completes any pending
                        // send wait ONLY when no app tool is running or pending for
                        // that chat (otherwise a ```muse-app turn would flash idle).
                        if was_busy {
                            let now = Instant::now();
                            let mark = t.memory.marks.get(&key).copied();
                            if t.view.session == status.session {
                                let has_due = !apptools::due(mark, &t.view.messages, t.newest, now_ms).0.is_empty();
                                if !t.acting && !has_due && t.sent.is_some() && t.replied.is_none() {
                                    t.replied = Some(now);
                                }
                            } else if let Some(state) = t.chats.get_mut(&status.session) {
                                let has_due = !apptools::due(mark, &state.messages, state.newest, now_ms).0.is_empty();
                                if !state.acting && !has_due && state.sent.is_some() && state.replied.is_none() {
                                    state.replied = Some(now);
                                }
                            }
                        }
                    }
                    if t.log.len() != log_before {
                        t.log_dirty = true;
                    }
                    t.statuses.insert(key, status);
                } else if effect == Effect::Show {
                    t.log_dirty = true;
                }
                t.view.working = is_working(t, Instant::now());
                (effect, show, pill_status)
            })
            .unwrap_or((Effect::Nothing, false, None));
        if let Some((session, label)) = pill_status {
            crate::pill::on_live_status(app, &self.id, session.as_deref(), &label);
        }
        if is_text_append && (effect == Effect::Show || show) {
            return Observed { effect, stream_dirty: true };
        }
        if effect == Effect::Show || show {
            self.publish(app);
            crate::pill::sync_accounts(app);
        }
        Observed { effect, stream_dirty: false }
    }
}

/// Catch up a newly visible chat in one snapshot, including a partial reply.
pub(crate) fn resume_chat(app: &AppHandle) {
    let shell = app.state::<crate::AppState>();
    if shell.covered.load(Ordering::Relaxed) {
        return;
    }
    let id = shell.visible_ids.lock().ok().and_then(|ids| ids.first().cloned());
    if let Some(account) = id.and_then(|id| existing(app, &id)) {
        let target = EventTarget::webview(crate::webview_label(&account.id));
        let _ = app.emit_to(target, "chat://state", account.snapshot(app));
    }
}

/// Something shown beside the messages changed.
pub(crate) fn publish_all(app: &AppHandle) {
    let accounts: Vec<Arc<Account>> =
        app.state::<Light>().0.lock().map(|a| a.values().cloned().collect()).unwrap_or_default();
    for account in accounts {
        account.publish(app);
    }
}

pub(crate) fn current_session(app: &AppHandle, id: &str) -> Option<String> {
    existing(app, id)?.change(|t| t.view.session.clone()).flatten()
}

// Relay requests have no conversation ID. Capture the only working chat
// before queuing, or require a chat-scoped action when ambiguous.
fn relay_owner(track: &Track) -> Option<Option<String>> {
    let now = Instant::now();
    let visible = (!track.open.contains(&track.view.session)).then_some(&track.view.session);
    let mut working = track.open.iter().chain(visible).filter(|s| chat_working(track, s, now));
    let owner = working.next().unwrap_or(&track.view.session);
    working.next().is_none().then(|| owner.clone())
}

pub(crate) fn relay_session(app: &AppHandle, id: &str) -> Option<Option<String>> {
    match existing(app, id) {
        Some(account) => account.change(|t| relay_owner(t)).flatten(),
        None => Some(None),
    }
}

/// Unscoped relay calls are allowed only if all working chats are in Work
/// mode. Mixed sessions can still use chat-scoped muse-app blocks.
/// Checking working chats first lets a background Work-mode pill session use
/// relay/shell tools even when the main window is displaying a Chat-mode tab.
fn work_mode_of(track: &Track) -> bool {
    let now = Instant::now();
    let mut chats = track.open.clone();
    if !chats.contains(&track.view.session) {
        chats.push(track.view.session.clone());
    }
    let working: Vec<bool> = chats
        .iter()
        .filter(|s| chat_working(track, s, now))
        .map(|s| apptools::work_mode(&track.memory, &apptools::key(s.as_deref())))
        .collect();
    if !working.is_empty() {
        return working.iter().all(|w| *w);
    }
    track.view.work_mode
}

/// Is this account's active/working chat in Work mode? An account not loaded
/// yet opens on its main chat.
pub(crate) fn work_mode_now(app: &AppHandle, id: &str) -> bool {
    match existing(app, id) {
        Some(account) => account.change(|t| work_mode_of(t)).unwrap_or(false),
        None => apptools::work_mode(&kept(id, "app.json"), "main"),
    }
}

/// The preset for a call that names no chat (the relay): the chats that are
/// working decide, the strictest one winning, else the open chat. An account
/// not loaded yet goes by what was picked in its main chat.
pub(crate) fn approval_mode_now(app: &AppHandle, id: &str) -> ApprovalMode {
    match existing(app, id) {
        Some(account) => account.change(|t| mode_of_work(t)).unwrap_or_default(),
        None => kept::<apptools::Memory>(id, "app.json").approvals.get("main").copied().unwrap_or_default(),
    }
}

/// Each loaded account's chat state for the Debugger (debug.rs). No
/// message text, no login: connection, open chat, modes, usage.
pub(crate) fn debug_state(app: &AppHandle) -> Vec<Value> {
    let accounts: Vec<Arc<Account>> =
        app.state::<Light>().0.lock().map(|a| a.values().cloned().collect()).unwrap_or_default();
    accounts
        .iter()
        .filter_map(|account| {
            account.change(|t| {
                json!({
                    "account": account.id,
                    "connection": t.view.connection,
                    "error": t.view.error,
                    "session": t.view.session,
                    "open": t.open,
                    "tabs": tabs(t, Instant::now()),
                    "work_mode": t.view.work_mode,
                    "modes": t.memory.modes,
                })
            })
        })
        .collect()
}

/// Settings or skills changed: write the instructions on each Muse again.
pub(crate) fn context_changed(app: &AppHandle) {
    let accounts: Vec<Arc<Account>> =
        app.state::<Light>().0.lock().map(|a| a.values().cloned().collect()).unwrap_or_default();
    for account in accounts {
        account.change(|t| {
            t.context_checked = false;
            t.context_retry = None;
        });
        account.wake.notify_one();
    }
}

/// Record the account's main session id and fold any status or live draft
/// that arrived under its raw id before it was recognized as the main chat.
fn learn_main_session(track: &mut Track, main_id: String) {
    track.main_session_id = Some(main_id.clone());
    let main_key = apptools::key(None);
    if let Some(mut migrated) = track.statuses.remove(&main_id) {
        migrated.session = None;
        let newer = track.statuses.get(&main_key).is_none_or(|cur| migrated.at_ms >= cur.at_ms);
        if newer {
            track.statuses.insert(main_key, migrated);
        }
    }
    for draft in &mut track.drafts {
        if draft.session.as_deref() == Some(main_id.as_str()) {
            draft.session = None;
        }
    }
}

/// Account-level status roll-up: worst open or busy chat wins, subject to
/// the account's actual connection state.
fn account_status(track: &mut Track, now: Instant) -> (progress::Phase, Option<i64>, Option<String>, Option<String>) {
    let mut sessions = track.open.clone();
    if !sessions.contains(&track.view.session) {
        sessions.push(track.view.session.clone());
    }
    // Chats not open here still count while they report busy,
    // subject to the account's actual connection state.
    let mut phases: Vec<progress::Phase> =
        sessions.iter().map(|s| phase_of(track, s, now).0).collect();
    if track.statuses.iter().any(|(k, s)| live_busy(track, k, s)) {
        let extra = progress::derive(track.view.connection, true, false);
        if !phases.contains(&extra) {
            phases.push(extra);
        }
    }
    let phase = progress::Phase::worst(phases);
    let since = if phase.active() || phase == progress::Phase::Reconnecting {
        track.working_since.values().min().copied()
    } else {
        None
    };
    let activity = if phase == progress::Phase::Working {
        sessions
            .iter()
            .rev()
            .find_map(|s| active_tool_pill_label(&track.log, s))
            .or_else(|| {
                track
                    .statuses
                    .iter()
                    .filter(|(k, s)| live_busy(track, k, s))
                    .map(|(_, s)| s)
                    .max_by_key(|s| s.at_ms)
                    .map(|s| s.text.clone())
            })
    } else {
        None
    };
    (phase, since, activity, track.view.name.clone())
}

/// For the tab monitor: this account's unified phase (worst chat wins),
/// when its current run started, activity text, and what it is called.
/// One derivation feeds sidebar card, header, tab dots and working bar.
pub(crate) fn status(app: &AppHandle, id: &str) -> (progress::Phase, Option<i64>, Option<String>, Option<String>) {
    if !signed_in(id) {
        return (progress::Phase::Idle, None, None, None);
    }
    existing(app, id)
        .and_then(|a| a.change(|t| account_status(t, Instant::now())))
        .unwrap_or((progress::Phase::Reconnecting, None, None, None))
}

/// Between tool calls a finished message can itself be a progress report.
/// Only use these reports for display. They never authorize or start a tool.
fn reported_phase(messages: &[Message], cutoff: i64) -> progress::Phase {
    let mut seen = HashSet::new();
    let mut phase = progress::Phase::Idle;
    for message in messages.iter().rev() {
        if message.role != "assistant" || message.at_ms <= cutoff {
            continue;
        }
        for update in message.task_updates.iter().rev() {
            if !seen.insert(update.id) {
                continue;
            }
            match update.state.as_str() {
                "working" | "queued" => return progress::Phase::Working,
                "blocked" => phase = progress::Phase::WaitingInput,
                _ => {}
            }
        }
    }
    phase
}

/// One chat's unified phase + run start. Updates working_since on
/// transitions so elapsed covers the whole run, subagents included.
fn phase_of(track: &mut Track, session: &Option<String>, now: Instant) -> (progress::Phase, Option<i64>) {
    let working = chat_working(track, session, now);
    let waiting = *session == track.view.session && !track.view.approvals.is_empty();
    let mut phase = progress::derive(track.view.connection, working, waiting);
    let key = apptools::key(session.as_deref());
    if phase == progress::Phase::Idle && !track.stopped.contains_key(&key) {
        let messages = if session == &track.view.session {
            track.view.messages.as_slice()
        } else {
            track.chats.get(session).map_or(&[][..], |chat| chat.messages.as_slice())
        };
        let cutoff = (ops::now_ms() - STATUS_MS).max(track.task_cutoff.get(&key).copied().unwrap_or(0));
        phase = reported_phase(messages, cutoff);
    }
    match phase {
        progress::Phase::Working | progress::Phase::WaitingInput => {
            let since = *track.working_since.entry(key).or_insert_with(ops::now_ms);
            (phase, Some(since))
        }
        // Keep an existing run timer across a brief disconnect, but never
        // start a fake run timer just because the app is connecting.
        progress::Phase::Reconnecting => (phase, track.working_since.get(&key).copied()),
        progress::Phase::Idle | progress::Phase::Error => {
            track.working_since.remove(&key);
            (phase, None)
        }
    }
}

pub(crate) fn avatar(id: &str) -> Option<String> {
    avatar_revision(id)
}

/// Stopped at `stop_ms`: anything from then until the wind-down ends is over.
fn before_stop(track: &Track, key: &str, at_ms: i64) -> bool {
    track.stopped.get(key).is_some_and(|stop| at_ms <= stop + STOP_GRACE_MS)
}

/// A live "busy" status that still means work: recent, and not from a run
/// the user stopped. Silent "is responding" expires much sooner than tool or
/// subagent work so a missed idle event cannot stick for hours after a reply.
fn live_busy(track: &Track, key: &str, status: &progress::Status) -> bool {
    let limit = if status.is_responding() { RESPONDING_MS } else { STATUS_MS };
    status.busy && ops::now_ms() - status.at_ms < limit && !before_stop(track, key, status.at_ms)
}

/// A tool (Muse-side or local app tool) still running, recent, and not stopped.
fn tool_live(track: &Track, entry: &Activity) -> bool {
    matches!(entry.source.as_str(), "muse" | "app")
        && entry.state == "running"
        && (entry.at_ms == 0 || ops::now_ms() - entry.at_ms < STATUS_MS)
        && !before_stop(track, &apptools::key(entry.session.as_deref()), entry.at_ms)
}

fn is_working(track: &Track, now: Instant) -> bool {
    working_now(
        track,
        &track.view.session,
        &track.view.messages,
        track.newest,
        track.sent,
        track.replied,
        track.acting,
        now,
    )
}

/// Is this chat working, on screen or not?
fn chat_working(track: &Track, session: &Option<String>, now: Instant) -> bool {
    if *session == track.view.session {
        return is_working(track, now);
    }
    match track.chats.get(session) {
        Some(state) => working_now(
            track,
            session,
            &state.messages,
            state.newest,
            state.sent,
            state.replied,
            state.acting,
            now,
        ),
        // Not opened yet: only a live status can say.
        None => {
            let key = apptools::key(session.as_deref());
            track.statuses.get(&key).is_some_and(|s| live_busy(track, &key, s))
        }
    }
}

/// Any open chat working keeps the watcher on its fast cadence.
fn any_working(track: &Track, now: Instant) -> bool {
    is_working(track, now)
        || track.open.iter().any(|s| chat_working(track, s, now))
        // A chat not open here (a second task) still counts while it reports busy or runs a tool.
        || track.statuses.iter().any(|(k, s)| live_busy(track, k, s))
        || track.log.iter().any(|a| tool_live(track, a) && ops::now_ms() - a.at_ms < STATUS_MS)
}

/// The tab strip: every open chat with its unified phase.
fn open_tab_at(track: &Track, index: usize) -> Option<Option<String>> {
    let mut sessions = track.open.clone();
    if !sessions.contains(&track.view.session) {
        sessions.push(track.view.session.clone());
    }
    sessions.get(index).cloned()
}

/// Switch to the `index`-th open chat tab (0-based, matching `#chat-tabs`) of
/// `id`. Returns true if an open chat tab exists at that position.
#[cfg(target_os = "linux")]
pub(crate) fn switch_tab(app: &AppHandle, id: &str, index: usize) -> bool {
    let Some(account) = existing(app, id) else { return false };
    let (exists, changed) = account
        .change(|t| {
            let Some(target) = open_tab_at(t, index) else {
                return (false, false);
            };
            if target == t.view.session {
                return (true, false);
            }
            switch(t, target);
            (true, true)
        })
        .unwrap_or((false, false));
    if changed {
        account.publish(app);
        account.wake.notify_one();
    }
    exists
}

fn tabs(track: &mut Track, now: Instant) -> Vec<ChatTab> {
    let mut sessions = track.open.clone();
    if !sessions.contains(&track.view.session) {
        sessions.push(track.view.session.clone());
    }
    let mut out = Vec::new();
    for session in sessions {
        let active = session == track.view.session;
        let temporary = session.as_ref().is_some_and(|s| track.temp.contains(s));
        let title = if temporary {
            "Temporary chat".into()
        } else {
            track
                .titles
                .get(&session)
                .cloned()
                .unwrap_or_else(|| if session.is_none() { "Main chat".into() } else { "New chat".into() })
        };
        let (phase, since) = phase_of(track, &session, now);
        out.push(ChatTab {
            temporary,
            title,
            working: phase.active(),
            phase: phase.as_str(),
            working_since_ms: since,
            unread: !active && track.chats.get(&session).is_some_and(|c| c.unread),
            active,
            session,
        });
    }
    out
}

fn working_now(
    track: &Track,
    session: &Option<String>,
    messages: &[Message],
    newest: i64,
    sent: Option<Instant>,
    replied: Option<Instant>,
    acting: bool,
    now: Instant,
) -> bool {
    let recent = |at: Option<Instant>, span: Duration| at.is_some_and(|at| now.duration_since(at) < span);
    let key = apptools::key(session.as_deref());
    let now_ms = ops::now_ms();
    let status = track.statuses.get(&key);
    let busy = status.is_some_and(|s| live_busy(track, &key, s));
    // Muse said it is idle: the reply is complete, so no settle time.
    let said_idle = status.is_some_and(|s| !s.busy);
    // A draft cut off by Stop, or an older unfinished history row after Muse
    // explicitly reported idle, is not active work.
    let drafting = messages.last().is_some_and(|m| {
        !m.done
            && now_ms - m.at_ms < STATUS_MS
            && !before_stop(track, &key, m.at_ms)
            && !status.is_some_and(|s| !s.busy && s.at_ms >= m.at_ms + 5_000)
    }) || track.drafts.iter().any(|d| {
        &d.session == session && progress::draft_live(d, now_ms) && !before_stop(track, &key, d.at_ms)
    });
    // A send with no reply yet is still working, however long the answer
    // takes: the old five-minute cap flipped the status to "Ready" with no
    // reply and no message, so a stalled run looked finished.
    let awaiting = replied.is_none() && sent.is_some();
    // A Muse or app tool started but not finished yet, or unhandled app-tool
    // requests waiting for pick_up: keep working active continuously with zero
    // mid-turn flash to Idle.
    let tool_running = track.log.iter().any(|a| &a.session == session && tool_live(track, a));
    let mark = track.memory.marks.get(&key).copied();
    let pending_tools = !apptools::due(mark, messages, newest, now_ms).0.is_empty();
    drafting || awaiting || busy || tool_running || acting || pending_tools || (recent(replied, SETTLE) && !said_idle)
}

/// The messages in a history read that are news.
fn fresh_messages(old: &[Message], primed: bool, newest: i64, messages: &[Message]) -> Vec<Message> {
    if !primed {
        return Vec::new();
    }
    // A draft becomes news once it is finished.
    let unfinished: HashSet<i64> = old.iter().filter(|m| !m.done).map(|m| m.seq).collect();
    messages
        .iter()
        .filter(|m| m.done && (m.seq > newest || unfinished.contains(&m.seq)))
        .cloned()
        .collect()
}

/// Clear a lingering busy status once a finished assistant reply has landed
/// in history and nothing else is still running for this chat: no live
/// draft, no running tool, no app-tool round acting or waiting. A composing
/// status ("thinking"/"is responding") always clears — the reply it was
/// composing is here. Any other busy status clears only when it predates
/// the reply (small clock skew allowed): a busy status newer than the reply
/// is background work that outlived it and must keep showing Working. Only
/// this chat's status clears; another chat still working stays Working.
fn clear_responding_if_replied(track: &mut Track, session: &Option<String>, fresh: &[Message], now_ms: i64) {
    let Some(reply_at) = fresh
        .iter()
        .filter(|m| m.done && m.requests.is_empty() && chat::visible_reply(m))
        .map(|m| m.at_ms)
        .max()
    else {
        return;
    };
    let key = apptools::key(session.as_deref());
    let still_drafting = track.drafts.iter().any(|d| &d.session == session && progress::draft_live(d, now_ms));
    let tool_running = track.log.iter().any(|a| &a.session == session && tool_live(track, a));
    let (acting, pending_tools) = if *session == track.view.session {
        let mark = track.memory.marks.get(&key).copied();
        (track.acting, !apptools::due(mark, &track.view.messages, track.newest, now_ms).0.is_empty())
    } else {
        match track.chats.get(session) {
            Some(state) => {
                let mark = track.memory.marks.get(&key).copied();
                (state.acting, !apptools::due(mark, &state.messages, state.newest, now_ms).0.is_empty())
            }
            None => (false, false),
        }
    };
    if still_drafting || tool_running || acting || pending_tools {
        return;
    }
    if track
        .statuses
        .get(&key)
        .is_some_and(|s| s.busy && (s.is_responding() || s.at_ms <= reply_at + 5_000))
    {
        track.statuses.remove(&key);
    }
}

/// Fold a history read into the state; returns the messages that are new.
fn absorb(track: &mut Track, messages: Vec<Message>, newest: i64, now: Instant) -> Vec<Message> {
    let fresh = fresh_messages(&track.view.messages, track.primed, track.newest, &messages);
    if let Some(baseline) = track.baseline {
        if track.replied.is_none()
            && messages.iter().any(|m| chat::has_reply(m, baseline) && m.requests.is_empty())
        {
            track.replied = Some(now);
        }
    }
    track.newest = track.newest.max(newest);
    track.primed = true;
    track.view.more = messages.len() >= (track.limit / 2) as usize && track.limit < MAX_PAGE;
    track.view.messages = messages;
    track.view.connection = "online";
    track.view.error = None;
    fresh
}

/// The same fold for a chat that is not on screen.
fn absorb_state(state: &mut ChatState, messages: Vec<Message>, newest: i64, now: Instant) -> Vec<Message> {
    let fresh = fresh_messages(&state.messages, state.primed, state.newest, &messages);
    if let Some(baseline) = state.baseline {
        if state.replied.is_none()
            && messages.iter().any(|m| chat::has_reply(m, baseline) && m.requests.is_empty())
        {
            state.replied = Some(now);
        }
    }
    state.newest = state.newest.max(newest);
    state.primed = true;
    state.messages = messages;
    fresh
}

/// Refresh every open chat that is not on screen. The watcher runs this on
/// its normal cadence — fast while any chat works, and at once when a live
/// event says something changed — so a background chat's history, unread
/// flag and app-tool requests never wait for the user to come back to it.
/// Connection trouble is the on-screen refresh's to report; here it just
/// leaves the chat as it was.
async fn refresh_background(app: &AppHandle, account: &Account) {
    let sessions: Vec<Option<String>> = account
        .change(|t| t.open.iter().filter(|s| **s != t.view.session).cloned().collect())
        .unwrap_or_default();
    if sessions.is_empty() {
        return;
    }
    let Ok(gateway) = account.gateway(app).await else { return };
    for session in sessions {
        if account.stopped.load(Ordering::Relaxed) {
            return;
        }
        let limit = account
            .change(|t| t.chats.get(&session).map(|c| c.limit).unwrap_or(PAGE_SIZE))
            .unwrap_or(PAGE_SIZE);
        match ops::history(&gateway, session.as_deref(), limit).await {
            Ok((messages, newest)) => {
                let (fresh, status_flipped) = account
                    .change(|t| {
                        // The user switched to it while this was loading; the
                        // on-screen refresh owns it now.
                        if t.view.session == session {
                            return (Vec::new(), false);
                        }
                        let now = Instant::now();
                        let now_ms = ops::now_ms();
                        let was_working = chat_working(t, &session, now);
                        let state = t.chats.entry(session.clone()).or_insert_with(ChatState::fresh);
                        let fresh = absorb_state(state, messages, newest, now);
                        if fresh.iter().any(chat::visible_reply) {
                            state.unread = true;
                        }
                        if fresh.iter().any(|m| m.role == "user" && m.tool_result.is_none()) {
                            state.rounds = 0;
                        }
                        if let Some(state) = t.chats.get(&session) {
                            progress::prune_drafts(&mut t.drafts, &session, &state.messages, now_ms);
                        }
                        clear_responding_if_replied(t, &session, &fresh, now_ms);
                        let now_working = chat_working(t, &session, now);
                        (fresh, was_working != now_working)
                    })
                    .unwrap_or_default();
                if account.change(|t| std::mem::take(&mut t.memory_dirty)) == Some(true) {
                    account.persist();
                }
                announce_background(app, account, &fresh);
                if fresh.is_empty() && status_flipped {
                    account.publish(app);
                }
            }
            // The side chat was deleted somewhere else: close its tab.
            Err(e) if e.kind == Kind::Status(404) && session.is_some() => {
                account.change(|t| {
                    t.open.retain(|s| s != &session);
                    t.chats.remove(&session);
                    t.titles.remove(&session);
                });
                account.publish(app);
            }
            Err(_) => {}
        }
    }
}

async fn refresh(app: &AppHandle, account: &Account) -> Result<()> {
    let mut gateway = account.gateway(app).await?;
    // Resolve the saved selection before loading history, including untitled
    // chats. A failed listing is retried and leaves the on-disk layout intact.
    if account.change(|t| !t.sessions_primed) == Some(true) {
        if let Ok(reply) = gateway.call("sessions.list", json!({})).await {
            if let Some(sessions) = reply["sessions"].as_array() {
                account.change(|t| {
                    if t.sessions_primed || account.stopped.load(Ordering::Relaxed) { return; }
                    let mut available = HashSet::new();
                    for entry in sessions {
                        let Some(id) = entry["session_id"].as_str() else { continue };
                        if entry["is_thread"] == false {
                            learn_main_session(t, id.to_string());
                        } else if entry["is_thread"] == true && entry["archived"] != true {
                            available.insert(id.to_string());
                            if let Some(title) = entry["title"].as_str().filter(|s| !s.is_empty()) {
                                t.titles.insert(Some(id.to_string()), title.to_string());
                            }
                        }
                    }
                    let layout = t.layout.restore(&gateway.vm, &available, &t.temp);
                    // A deep link or an explicit switch during startup wins.
                    if t.open == [None] && t.view.session.is_none() && t.sent.is_none() {
                        switch(t, layout.active.clone());
                        t.open = layout.open.clone();
                        t.chats.retain(|id, _| t.open.contains(id));
                    }
                    if layout != t.layout {
                        keep(&account.id, "open-tabs.json", &layout);
                    }
                    t.layout = layout;
                    t.sessions_primed = true;
                });
                account.publish(app);
            }
        }
    }
    let (mut session, limit, named) = account
        .change(|t| (t.view.session.clone(), t.limit, t.view.name.is_some()))
        .ok_or_else(|| Error::failed("chat", "state unavailable"))?;
    let (messages, newest) = match ops::history(&gateway, session.as_deref(), limit).await {
        // The side chat was deleted somewhere else.
        Err(e) if e.kind == Kind::Status(404) && session.is_some() => {
            if let Some(deleted) = session.take() {
                account.change(|t| remove_deleted_session(t, &deleted));
                account.publish(app);
            }
            ops::history(&gateway, None, limit).await?
        }
        // The Muse computer is asleep or restarting: the tunnel stays open
        // but answers 502, so reconnect (which wakes it) and try once more
        // instead of failing on the same connection forever.
        Err(e) if e.kind.is_transient() => {
            account.drop_gateway().await;
            gateway = account.gateway(app).await?;
            ops::history(&gateway, session.as_deref(), limit).await?
        }
        other => other?,
    };
    let name = if named {
        None
    } else {
        match gateway.call("identity", json!({})).await {
            Ok(identity) => {
                keep_avatar(&gateway, &account.id, &identity).await;
                identity["name"].as_str().map(String::from)
            }
            Err(_) => None,
        }
    };
    let fresh = account
        .change(|t| {
            // The user switched chats while this was loading.
            if t.view.session != session {
                return Vec::new();
            }
            let before = t.view.clone();
            let now = Instant::now();
            let now_ms = ops::now_ms();
            let fresh = absorb(t, messages, newest, now);
            progress::prune_drafts(&mut t.drafts, &session, &t.view.messages, now_ms);
            clear_responding_if_replied(t, &session, &fresh, now_ms);
            if let Some(name) = name {
                t.view.name = Some(name);
                t.view.avatar = avatar_revision(&account.id);
            }
            t.view.working = is_working(t, now);
            if before == t.view { Vec::new() } else { fresh_or_marker(fresh) }
        })
        .unwrap_or_default();
    if account.change(|t| std::mem::take(&mut t.memory_dirty)) == Some(true) {
        account.persist();
    }
    announce(app, account, &fresh);
    if fresh.iter().any(|m| m.role == "user" && m.tool_result.is_none()) {
        account.change(|t| t.rounds = 0);
    }
    refresh_approvals(app, account, &gateway).await;
    Ok(())
}

async fn refresh_approvals(app: &AppHandle, account: &Account, gateway: &Gateway) {
    let _deciding = account.deciding.lock().await;
    let due = account.change(|t| {
        let delay = Duration::from_secs(if t.view.working { 3 } else { 9 });
        let due = t.approvals_read.is_none_or(|at| at.elapsed() > delay);
        if due {
            t.approvals_read = Some(Instant::now());
        }
        due
    });
    if due != Some(true) {
        return;
    }
    let Ok(waiting) = ops::approvals(gateway).await else { return };
    let rules = super::rules::all();
    account.change(|t| t.approval_attempts.retain(|id, _| waiting.iter().any(|a| &a.id == id)));
    let mut manual = Vec::new();
    for approval in waiting {
        if account.stopped.load(Ordering::Relaxed) {
            return;
        }
        let attempt = account.change(|t| t.approval_attempts.get(&approval.id).copied()).flatten();
        if attempt == Some(true) {
            continue;
        }
        let mode = account.change(|t| approval_mode_for(t, &approval)).unwrap_or_default();
        // "Approve all in chat", an "always allow" rule, or pill full access
        // (for non-destructive approvals) uses any allow the server offers; a
        // failed auto-decide is retried instead of leaving the card up.
        let ruled = super::rules::covers(&rules, &account.id, &approval);
        let auto_by_mode = match mode {
            ApprovalMode::All => true,
            ApprovalMode::NonDestructive => !crate::pill::is_destructive_muse_approval(&approval),
            ApprovalMode::Routine | ApprovalMode::Ask => false,
        };
        if let Some(option) = approval.allow_option().filter(|_| attempt != Some(true) && (auto_by_mode || ruled)) {
            let result = ops::decide(gateway, &approval, &option.kind, option.scope.as_deref()).await;
            account.change(|t| t.approval_attempts.insert(approval.id.clone(), result.is_ok()));
            match result {
                Ok(()) => continue,
                Err(error) => crate::debug::error(&format!("Muse automatic approval: {error}")),
            }
        }
        manual.push(approval);
    }
    let changed = account.change(|t| {
        if t.view.approvals == manual {
            return false;
        }
        t.view.approvals = manual.clone();
        true
    });
    crate::approvals::sync_muse(app, &account.id, &manual);
    if changed == Some(true) {
        account.publish(app);
    }
}

fn approval_mode_for(track: &Track, approval: &Approval) -> ApprovalMode {
    let session = approval.session.as_ref().or_else(|| {
        let id = approval.message_id.as_deref()?;
        if track.view.messages.iter().any(|m| m.id == id) {
            return Some(&track.view.session);
        }
        track.chats.iter().find(|(_, c)| c.messages.iter().any(|m| m.id == id)).map(|(s, _)| s)
    });
    // A question with no session anywhere is shown in the open chat, so the
    // open chat's preset decides — it is not "Ask" by default.
    let Some(session) = session else {
        return crate::pill::cap_for_voice(
            track.view.approval_mode,
            track.voice_turns.contains(&track.view.session),
        );
    };
    let main = session.is_some() && session == &track.main_session_id;
    let session: &Option<String> = if main { &None } else { session };
    if let Some(mode) = track.approval_modes.get(session) {
        return crate::pill::cap_for_voice(*mode, track.voice_turns.contains(session));
    }
    let known = session.is_none()
        || track.open.contains(session)
        || track.chats.contains_key(session)
        || track.titles.contains_key(session)
        || session.as_ref().is_some_and(|s| track.temp.contains(s));
    if known {
        return ApprovalMode::Ask;
    }
    // A session this app has never seen is a thread Muse started itself (a
    // subagent, a connector action such as GitHub) for one of its chats.
    // Reading it as "Ask" made "Approve all in chat" ask anyway. It belongs to
    // the chat that is working.
    mode_of_work(track)
}

/// The preset of the chat that is working; with several working, the
/// strictest wins, so one chat's "Approve all" never covers another's work.
/// With none, the open chat's.
fn mode_of_work(track: &Track) -> ApprovalMode {
    let now = Instant::now();
    let mut chats = track.open.clone();
    if !chats.contains(&track.view.session) {
        chats.push(track.view.session.clone());
    }
    let working: Vec<ApprovalMode> = chats
        .iter()
        .filter(|s| chat_working(track, s, now))
        .map(|s| {
            let raw = track.approval_modes.get(s).copied().unwrap_or_default();
            crate::pill::cap_for_voice(raw, track.voice_turns.contains(s))
        })
        .collect();
    if working.is_empty() {
        return crate::pill::cap_for_voice(
            track.view.approval_mode,
            track.voice_turns.contains(&track.view.session),
        );
    }
    strictest(&working)
}

fn strictest(modes: &[ApprovalMode]) -> ApprovalMode {
    if modes.contains(&ApprovalMode::Ask) {
        ApprovalMode::Ask
    } else if modes.contains(&ApprovalMode::Routine) {
        ApprovalMode::Routine
    } else if modes.contains(&ApprovalMode::NonDestructive) {
        ApprovalMode::NonDestructive
    } else {
        ApprovalMode::All
    }
}

/// Start whatever Muse newly asked the app to do, in every open chat: a
/// background chat's tool requests run now, not when the user returns to it.
/// Each chat waits only for its own last lot to be answered.
fn pick_up(app: &AppHandle, account: &Arc<Account>) {
    let found = account.change(|t| {
        let mut moved = false;
        let mut jobs: Vec<(Option<String>, Vec<Value>, u64)> = Vec::new();
        if t.primed && !t.acting {
            let session = t.view.session.clone();
            let key = apptools::key(session.as_deref());
            let mark = t.memory.marks.get(&key).copied();
            let (requests, next) = apptools::due(mark, &t.view.messages, t.newest, ops::now_ms());
            moved |= mark != Some(next);
            t.memory.marks.insert(key, next);
            t.acting = !requests.is_empty();
            if !requests.is_empty() {
                jobs.push((session, requests, t.halts));
            }
        }
        let background: Vec<Option<String>> =
            t.open.iter().filter(|s| **s != t.view.session).cloned().collect();
        for session in background {
            let Some(state) = t.chats.get_mut(&session) else { continue };
            if state.acting || !state.primed {
                continue;
            }
            let key = apptools::key(session.as_deref());
            let mark = t.memory.marks.get(&key).copied();
            let (requests, next) = apptools::due(mark, &state.messages, state.newest, ops::now_ms());
            moved |= mark != Some(next);
            t.memory.marks.insert(key, next);
            state.acting = !requests.is_empty();
            if !requests.is_empty() {
                jobs.push((session, requests, state.halts));
            }
        }
        (moved, jobs)
    });
    let Some((moved, jobs)) = found else { return };
    // Saved before running, so a request is never run twice.
    if moved {
        account.persist();
    }
    for (session, requests, halts) in jobs {
        tauri::async_runtime::spawn(act(app.clone(), account.clone(), session, requests, halts));
    }
}

/// Run what Muse asked for and tell it how that went.
async fn act(app: AppHandle, account: Arc<Account>, session: Option<String>, requests: Vec<Value>, halts: u64) {
    let rounds = account
        .change(|t| {
            if t.view.session == session {
                t.rounds += 1;
                t.view.working = true;
                t.rounds
            } else if let Some(state) = t.chats.get_mut(&session) {
                state.rounds += 1;
                state.rounds
            } else {
                u32::MAX
            }
        })
        .unwrap_or(u32::MAX);
    // Stop is per chat: stopping the chat on screen does not abandon a
    // background chat's request, and the other way round.
    let stopped = |account: &Account| {
        account.stopped.load(Ordering::Relaxed)
            || account
                .change(|t| {
                    if t.view.session == session {
                        t.halts != halts
                    } else {
                        t.chats.get(&session).is_none_or(|state| state.halts != halts)
                    }
                })
                .unwrap_or(true)
    };
    let mut results = Vec::new();
    let mut images = Vec::new();
    // One note that it went too far, then silence ends the loop.
    for request in requests.into_iter().take(if rounds > apptools::MOST_ROUNDS + 1 { 0 } else { usize::MAX }) {
        if stopped(&account) {
            break;
        }
        let mut request = request;
        let task = apptools::take_task(&mut request);
        let (title, detail) = apptools::describe(Some(&app), &request);
        let mut entry = Activity {
            id: format!("app-{}", &super::conn::request_id()[..12]),
            session: session.clone(),
            at_ms: ops::now_ms(),
            source: "app".into(),
            muse_task: task,
            name: request["tool"].as_str().unwrap_or_default().to_string(),
            title: title.clone(),
            detail,
            state: "running".into(),
            ..Activity::default()
        };
        account.log(&app, entry.clone());
        crate::pill::on_tool_step(&app, &account.id, &apptools::pill_step(&request));
        let outcome = if rounds > apptools::MOST_ROUNDS {
            let text = "Stopped: too many steps without the user. Tell them where you are and wait.".to_string();
            Outcome { ok: false, text, image: None }
        } else {
            let (app, account, session) = (app.clone(), account.clone(), session.clone());
            let work = account.change(|t| apptools::work_mode(&t.memory, &apptools::key(session.as_deref()))).unwrap_or(false);
            tauri::async_runtime::spawn_blocking(move || {
                apptools::run(&app, &account.id, Some(session.as_deref()), &request, account.approval_mode(&session), work)
            })
                .await
                .unwrap_or_else(|e| Outcome { ok: false, text: e.to_string(), image: None })
        };
        if !outcome.ok {
            crate::debug::error(&format!("Muse app tool {}: {}", entry.name, progress::short(&outcome.text)));
        }
        entry.done_ms = Some(ops::now_ms());
        if stopped(&account) {
            // Stop already closed this step; a late result must not reopen it.
            entry.state = "failed".into();
            entry.output = "Stopped by you".into();
            account.log(&app, entry);
            break;
        }
        entry.state = if outcome.ok { "done" } else { "failed" }.into();
        // The other Muse's answer is shown as a card in the chat: keep it whole.
        entry.output = progress::short_to(&outcome.text, if entry.name == "ask_muse" { 12_000 } else { 2000 });
        account.log(&app, entry);
        if let Some(data) = outcome.image {
            if images.len() < 2 {
                images.push(ops::Upload { name: "screenshot.png".into(), mime: "image/png".into(), data });
            }
        }
        results.push((title, outcome.ok, outcome.text));
    }
    if !results.is_empty() && !stopped(&account) {
        let answer = apptools::answer(&results);
        let image_b64s: Vec<&str> = images.iter().map(|u| u.data.as_str()).collect();
        crate::pill::record_tool_outcome(
            &app,
            &account.id,
            session.as_deref(),
            &answer,
            &image_b64s,
            results.len() as u64,
        );
        let sent = async {
            let gateway = account.gateway(&app).await?;
            let items = ops::items(&gateway, &answer, &images).await?;
            ops::send(&gateway, &saved(&account.id).node_id, session.as_deref(), items, None).await
        }
        .await;
        match sent {
            Ok(baseline) => {
                account.change(|t| {
                    if t.view.session == session {
                        t.baseline = Some(baseline);
                        t.sent = Some(Instant::now());
                        t.replied = None;
                    } else if let Some(state) = t.chats.get_mut(&session) {
                        state.baseline = Some(baseline);
                        state.sent = Some(Instant::now());
                        state.replied = None;
                    }
                });
            }
            Err(error) => {
                crate::debug::error(&format!("Muse app tools: could not answer: {error}"));
                account.log(&app, Activity {
                    id: format!("app-{}", &super::conn::request_id()[..12]),
                    session: session.clone(),
                    at_ms: ops::now_ms(),
                    source: "app".into(),
                    title: "Could not tell Muse the result".into(),
                    state: "failed".into(),
                    output: error.to_string(),
                    ..Activity::default()
                });
            }
        }
    }
    account.change(|t| {
        if t.view.session == session {
            t.acting = false;
        } else if let Some(state) = t.chats.get_mut(&session) {
            state.acting = false;
        }
    });
    account.publish(&app);
    account.persist();
    account.wake.notify_one();
}

/// Keep the instructions on the Muse computer matching this app.
async fn sync_context(app: &AppHandle, account: &Account) {
    if account.change(|t| {
        if t.context_checked || t.context_retry.is_some_and(|at| at > Instant::now()) {
            return false;
        }
        t.context_checked = true;
        t.context_retry = None;
        true
    }) != Some(true) {
        return;
    }
    let wanted = crate::agents::settings(app).app_tools;
    let had = account.change(|t| t.memory.context.clone()).unwrap_or_default();
    if !wanted && had.is_empty() {
        return;
    }
    let result = async {
        let gateway = account.gateway(app).await?;
        if !wanted {
            ops::remove_skill(&gateway, apptools::SKILL).await?;
            return Ok(String::new());
        }
        let installed = ops::installed_skills(&gateway).await?;
        let skills: Vec<(String, String, String)> = crate::agents::skill_list(app)
            .into_iter()
            .filter(|(folder, ..)| installed.contains(folder))
            .map(|(folder, _, title, about)| (folder, title, about))
            .collect();
        let file = apptools::skill_file(&skills, crate::relay::skill_url(&account.id).as_deref().map(|url| (url, crate::agents::settings(app).shell_access)));
        let mark = apptools::fingerprint(&file);
        if had != mark || !installed.iter().any(|n| n == apptools::SKILL) {
            ops::install_skill(&gateway, apptools::SKILL, &[("SKILL.md".to_string(), file)]).await?;
        }
        Ok::<_, Error>(mark)
    }
    .await;
    match result {
        Ok(mark) => {
            account.change(|t| t.memory.context = mark);
            account.persist();
        }
        Err(error) => {
            account.change(|t| {
                t.context_checked = false;
                t.context_retry = Some(Instant::now() + Duration::from_secs(30));
            });
            crate::debug::error(&format!("Muse app instructions: {error}"));
        }
    }
}

fn emit_memory_changed(app: &AppHandle) {
    let _ = app.emit_to(EventTarget::webview("main"), MEMORY_CHANGED_EVENT, ());
}

fn memory_status_from(
    account: &str,
    is_signed_in: bool,
    vm: &str,
    sync: &apptools::MemorySync,
    syncing: bool,
) -> MemoryStatus {
    let syncing = is_signed_in && syncing;
    let updated = is_signed_in && sync.is_current(vm);
    let outdated = is_signed_in && sync.is_outdated(vm);
    let last_error = if is_signed_in { sync.last_error.clone() } else { None };
    let state = if syncing {
        "syncing"
    } else if updated {
        "synced"
    } else if outdated {
        "outdated"
    } else if last_error.is_some() {
        "failed"
    } else {
        "not_synced"
    };
    MemoryStatus {
        account: account.to_string(),
        signed_in: is_signed_in,
        state,
        updated,
        outdated,
        syncing,
        spec_version: sync.spec_version,
        current_spec_version: apptools::MEMORY_SPEC_VERSION,
        updated_at_ms: sync.updated_at_ms,
        last_error,
    }
}

fn view_memory_sync(status: &MemoryStatus) -> ViewMemorySync {
    ViewMemorySync {
        state: status.state,
        updated: status.updated,
        updated_at_ms: status.updated_at_ms,
        error: status.last_error.clone(),
    }
}

fn account_memory_status(account: &Account) -> MemoryStatus {
    let signed = signed_in(&account.id);
    account
        .change(|t| {
            let vm = if t.vm.is_empty() { saved(&account.id).vm } else { t.vm.clone() };
            memory_status_from(&account.id, signed, &vm, &t.memory.memory_sync, t.syncing_memory)
        })
        .unwrap_or_else(|| {
            let mem: Memory = kept(&account.id, "app.json");
            let vm = saved(&account.id).vm;
            memory_status_from(&account.id, signed, &vm, &mem.memory_sync, false)
        })
}

fn memory_status_of(app: &AppHandle, id: &str) -> MemoryStatus {
    let id = crate::sanitize_id(id);
    if let Some(acct) = existing(app, &id) {
        return account_memory_status(&acct);
    }
    let signed = signed_in(&id);
    let mem: Memory = kept(&id, "app.json");
    let vm = saved(&id).vm;
    memory_status_from(&id, signed, &vm, &mem.memory_sync, false)
}

fn auto_sync_due(sync: &apptools::MemorySync, current_vm: &str, now_ms: i64) -> bool {
    if sync.is_current(current_vm) {
        return false;
    }
    sync.last_attempt_ms
        .is_none_or(|at| now_ms.saturating_sub(at) >= MEMORY_AUTO_RETRY_COOLDOWN_MS)
}

/// Send the curated memory bootstrap prompt to an ephemeral side chat and wait
/// for Muse to finish saving to memory and reply. Fast-paths immediately once
/// a finalized reply confirms `ADDED`; otherwise waits through internal tool
/// calls and settles briefly after Muse goes idle.
async fn await_memory_sync_reply(
    gateway: &Gateway,
    node_id: &str,
    session: &str,
    prompt: &str,
    wait: Duration,
) -> std::result::Result<String, String> {
    let mut live = gateway
        .open("chat.subscribe", &json!({"capabilities": ["chat_cancel", "delta_stream"]}))
        .ok();
    let items = ops::items(gateway, prompt, &[]).await.map_err(text)?;
    let baseline = ops::send(gateway, node_id, Some(session), items, None)
        .await
        .map_err(text)?;
    let end = Instant::now() + wait;
    let mut next_poll = tokio::time::Instant::now() + Duration::from_millis(600);
    let mut agent_busy = false;
    let mut running_tools: HashSet<String> = HashSet::new();
    let mut settled: Option<(usize, Instant)> = None;

    while Instant::now() < end {
        let mut check_now = false;
        tokio::select! {
            biased;
            record = next_live(&mut live) => match record {
                Ok(Some(record)) => {
                    let payload = &record["payload"];
                    let ev = record["event"].as_str().unwrap_or("");
                    let for_me = payload["session_id"].as_str() == Some(session)
                        || record["session_id"].as_str() == Some(session);
                    if for_me {
                        match ev {
                            "agent.status" | "task.status" => {
                                let mut st = None;
                                let mut dummy = Vec::new();
                                progress::apply_in(&record, Some(session.to_string()), ops::now_ms(), &mut st, &mut dummy);
                                if let Some(status) = st {
                                    agent_busy = status.busy;
                                    if !status.busy {
                                        running_tools.clear();
                                        check_now = true;
                                    }
                                }
                            }
                            "delta.tool_start" => {
                                if let Some(tid) = payload["tool_id"].as_str().or_else(|| payload["message_id"].as_str()) {
                                    running_tools.insert(tid.to_string());
                                }
                                settled = None;
                            }
                            "delta.tool_done" => {
                                if let Some(tid) = payload["tool_id"].as_str().or_else(|| payload["message_id"].as_str()) {
                                    running_tools.remove(tid);
                                }
                            }
                            "delta.message_done" | "message.assistant" => {
                                check_now = true;
                            }
                            _ => {}
                        }
                    } else if ev == "sessions.updated" {
                        check_now = true;
                    }
                }
                _ => {
                    live = None;
                }
            },
            _ = tokio::time::sleep_until(next_poll) => {
                check_now = true;
            }
        }
        if !check_now {
            continue;
        }
        next_poll = tokio::time::Instant::now() + Duration::from_millis(800);
        let (messages, _) = ops::history(gateway, Some(session), 15).await.map_err(text)?;
        let replies: Vec<&str> = messages
            .iter()
            .filter(|m| chat::is_reply(m, baseline))
            .map(|m| m.text.as_str())
            .collect();
        if !replies.is_empty() {
            let joined = replies.join("\n\n");
            if apptools::is_memory_confirmed(&joined) {
                return Ok(joined);
            }
        }
        let writing = messages
            .iter()
            .any(|m| m.role == "assistant" && m.seq > baseline && !m.done);
        if !replies.is_empty() && !writing && !agent_busy && running_tools.is_empty() {
            match settled {
                Some((count, since)) if count == replies.len() && since.elapsed() >= Duration::from_secs(5) => {
                    return Ok(replies.join("\n\n"));
                }
                Some((count, _)) if count == replies.len() => {}
                _ => settled = Some((replies.len(), Instant::now())),
            }
        } else {
            settled = None;
        }
    }
    Err(format!("Muse did not confirm memory update within {} seconds", wait.as_secs()))
}

/// Run the curated one-time Muse memory bootstrap in an ephemeral setup chat.
/// Serialized per account via `memory_sync_lock`. Always deletes the ephemeral
/// session on every exit path and broadcasts status updates to Settings & chat.
async fn sync_memory_now(
    app: &AppHandle,
    account: &Account,
    force: bool,
) -> std::result::Result<MemoryStatus, String> {
    let _guard = account.memory_sync_lock.lock().await;
    if !force {
        let already = account
            .change(|t| t.memory.memory_sync.is_current(&t.vm))
            .unwrap_or(false);
        if already {
            return Ok(account_memory_status(account));
        }
    }

    account.change(|t| {
        t.syncing_memory = true;
    });
    emit_memory_changed(app);
    account.publish(app);

    let outcome: std::result::Result<(), String> = async {
        let gateway = account.gateway(app).await.map_err(text)?;
        let vm = gateway.vm.clone();
        if !force {
            let already = account
                .change(|t| t.memory.memory_sync.is_current(&vm))
                .unwrap_or(false);
            if already {
                return Ok(());
            }
        }
        if crate::agents::settings(app).app_tools {
            sync_context(app, account).await;
        }

        let sid = ops::new_session(&gateway).await.map_err(text)?;
        let _ = ops::rename_session(&gateway, &sid, "Muse client setup").await;

        // Track immediately in temp.json so a crash mid-sync cleans it up on next start.
        let temp_list = account
            .change(|t| {
                t.temp.insert(sid.clone());
                t.temp.iter().cloned().collect::<Vec<_>>()
            })
            .unwrap_or_default();
        keep(&account.id, "temp.json", &temp_list);

        let has_relay = crate::relay::skill_url(&account.id).is_some();
        let prompt = apptools::memory_bootstrap_prompt(has_relay);
        let prompt_hash = apptools::fingerprint(&prompt);
        let node_id = saved(&account.id).node_id;

        let reply_result =
            await_memory_sync_reply(&gateway, &node_id, &sid, &prompt, MEMORY_SYNC_TIMEOUT).await;

        // Always delete the ephemeral setup session and clear all transient traces.
        // If remote deletion fails, retain `sid` in `temp.json` so next startup retries cleanup.
        let deleted = ops::delete_session(&gateway, &sid).await.is_ok();
        let mut temp_after = account
            .change(|t| {
                let key = apptools::key(Some(&sid));
                t.temp.remove(&sid);
                t.statuses.remove(&key);
                t.working_since.remove(&key);
                t.drafts.retain(|d| d.session.as_deref() != Some(sid.as_str()));
                t.log.retain(|a| a.session.as_deref() != Some(sid.as_str()));
                t.temp.iter().cloned().collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !deleted && !temp_after.contains(&sid) {
            temp_after.push(sid.clone());
        }
        if !account.stopped.load(Ordering::Relaxed) {
            keep(&account.id, "temp.json", &temp_after);
        }

        if account.stopped.load(Ordering::Relaxed) {
            return Err("Account stopped during memory sync".into());
        }

        let now_ms = ops::now_ms();
        match reply_result {
            Ok(reply) if apptools::is_memory_confirmed(&reply) => {
                account.change(|t| {
                    t.memory.memory_sync = apptools::MemorySync {
                        updated: true,
                        spec_version: apptools::MEMORY_SPEC_VERSION,
                        prompt_hash,
                        vm,
                        updated_at_ms: Some(now_ms),
                        last_error: None,
                        last_attempt_ms: None,
                    };
                });
                Ok(())
            }
            Ok(reply) => {
                let preview = progress::short_to(&reply, 120);
                let reason = if preview.is_empty() {
                    format!("Muse did not confirm with {}", apptools::MEMORY_CONFIRM_TOKEN)
                } else {
                    format!("Muse did not confirm with {} (replied: {preview})", apptools::MEMORY_CONFIRM_TOKEN)
                };
                account.change(|t| {
                    if !t.memory.memory_sync.is_current(&vm) {
                        t.memory.memory_sync.updated = false;
                    }
                    t.memory.memory_sync.last_error = Some(reason.clone());
                    t.memory.memory_sync.last_attempt_ms = Some(now_ms);
                });
                Err(reason)
            }
            Err(reason) => {
                account.change(|t| {
                    if !t.memory.memory_sync.is_current(&vm) {
                        t.memory.memory_sync.updated = false;
                    }
                    t.memory.memory_sync.last_error = Some(reason.clone());
                    t.memory.memory_sync.last_attempt_ms = Some(now_ms);
                });
                Err(reason)
            }
        }
    }
    .await;

    let stopped = account.stopped.load(Ordering::Relaxed);
    if !stopped {
        if let Err(ref reason) = outcome {
            // Record gateway/session setup errors that happened before reply evaluation.
            let now_ms = ops::now_ms();
            account.change(|t| {
                if t.memory.memory_sync.last_error.as_deref() != Some(reason.as_str()) {
                    if !t.memory.memory_sync.is_current(&t.vm) {
                        t.memory.memory_sync.updated = false;
                    }
                    t.memory.memory_sync.last_error = Some(reason.clone());
                    t.memory.memory_sync.last_attempt_ms = Some(now_ms);
                }
            });
        }
    }

    account.change(|t| {
        t.syncing_memory = false;
    });
    if !stopped {
        account.persist();
        emit_memory_changed(app);
        account.publish(app);
    }

    outcome.map(|()| account_memory_status(account))
}

/// Auto-trigger the one-time curated memory bootstrap before sending a user
/// message when needed (respecting failure cooldown). Always fails open so
/// the user is never blocked from chatting.
async fn ensure_memory_synced_before_send(app: &AppHandle, account: &Account) {
    let should_sync = account
        .change(|t| auto_sync_due(&t.memory.memory_sync, &t.vm, ops::now_ms()))
        .unwrap_or(false);
    if !should_sync {
        return;
    }
    if let Err(err) = sync_memory_now(app, account, false).await {
        crate::debug::error(&format!("Muse memory auto-sync failed (continuing send): {err}"));
    }
}

/// Keep "something changed" even when no message is new.
fn fresh_or_marker(fresh: Vec<Message>) -> Vec<Message> {
    if fresh.is_empty() { vec![Message::default()] } else { fresh }
}

/// Tell the page, and the user when they are not looking.
fn announce(app: &AppHandle, account: &Account, changed: &[Message]) {
    if changed.is_empty() {
        return;
    }
    account.publish(app);
    // A bare tool request is not something to read.
    let from_muse: Vec<&Message> =
        changed.iter().filter(|m| chat::visible_reply(m)).collect();
    if from_muse.is_empty() || crate::tabs::watching(app, &account.id) {
        return;
    }
    crate::tabs::mark_unread(app, &account.id);
    // Replies to the user are announced by the "finished" notification; a
    // message Muse sends on its own needs its own.
    if let Some(push) = from_muse.iter().find(|m| m.push) {
        if crate::agents::settings(app).notify_finished {
            let who = account.view().name.unwrap_or_else(|| crate::account_label(app, &account.id));
            let preview: String = push.text.chars().take(200).collect();
            crate::notify::tab(app, &format!("{who} sent a message"), &preview, &account.id);
        }
    }
}

/// A background chat said something: light its tab, and tell the user the
/// same way the on-screen chat would if they were not looking at it.
fn announce_background(app: &AppHandle, account: &Account, changed: &[Message]) {
    if changed.is_empty() {
        return;
    }
    account.publish(app);
    let from_muse: Vec<&Message> =
        changed.iter().filter(|m| chat::visible_reply(m)).collect();
    if from_muse.is_empty() {
        return;
    }
    crate::tabs::mark_unread(app, &account.id);
    if let Some(push) = from_muse.iter().find(|m| m.push) {
        if crate::agents::settings(app).notify_finished {
            let who = account.view().name.unwrap_or_else(|| crate::account_label(app, &account.id));
            let preview: String = push.text.chars().take(200).collect();
            crate::notify::tab(app, &format!("{who} sent a message"), &preview, &account.id);
        }
    }
}

async fn next_live(live: &mut Option<Call>) -> Result<Option<Value>> {
    match live {
        Some(call) => call.record().await,
        None => std::future::pending().await,
    }
}

/// Require 2 consecutive auth failures before marking a login expired so a
/// transient proxy/WAF blip reconnects instead of flashing "Sign in again".
fn connection_after_error(kind: &Kind, auth_failures: &mut u32) -> (&'static str, bool) {
    if *kind == Kind::Auth {
        *auth_failures = auth_failures.saturating_add(1);
        if *auth_failures >= 2 {
            return ("expired", true);
        }
    } else {
        *auth_failures = 0;
    }
    ("offline", false)
}

async fn watch(app: AppHandle, account: Arc<Account>) {
    let mut live: Option<Call> = None;
    let mut failures = 0u32;
    let mut auth_failures = 0u32;
    // Last live record; a working chat silent this long has a stalled
    // stream, so drop it and let the loop re-subscribe (history polling
    // already resyncs content as a fallback while working).
    let mut last_live = Instant::now();
    while !account.stopped.load(Ordering::Relaxed) {
        let delay = match refresh(&app, &account).await {
            Ok(()) => {
                failures = 0;
                auth_failures = 0;
                refresh_background(&app, &account).await;
                pick_up(&app, &account);
                sync_context(&app, &account).await;
                account.persist_log();
                if live.is_some()
                    && account.change(|t| any_working(t, Instant::now())).unwrap_or(false)
                    && last_live.elapsed() > Duration::from_secs(60)
                {
                    live = None;
                }
                if live.is_none() {
                    // Live deltas stream text directly; history resyncs final
                    // messages, widgets, files, and missed events.
                    if let Ok(gateway) = account.gateway(&app).await {
                        live = gateway
                            .open("chat.subscribe", &json!({"capabilities": ["chat_cancel", "delta_stream"]}))
                            .ok();
                        if live.is_some() {
                            account.change(|t| t.seqs = progress::SeqCursors::default());
                            last_live = Instant::now();
                        }
                    }
                }
                let working = account.change(|t| any_working(t, Instant::now())).unwrap_or(false);
                let has_live = live.is_some();
                if working {
                    Duration::from_millis(if has_live { 4_000 } else { 1_500 })
                } else if crate::tabs::watching(&app, &account.id) {
                    Duration::from_secs(if has_live { 10 } else { 5 })
                } else {
                    Duration::from_secs(if has_live { 20 } else { 15 })
                }
            }
            Err(error) => {
                failures += 1;
                live = None;
                let (connection, expired) = connection_after_error(&error.kind, &mut auth_failures);
                // A 502 or first auth blip drops the cached connection so the
                // next refresh reconnects (and wakes or reloads fresh cookies).
                if error.kind.is_transient() || (error.kind == Kind::Auth && !expired) {
                    account.drop_gateway().await;
                }
                let changed = account
                    .change(|t| {
                        // A waking computer is a wait, not a failure: say so
                        // instead of the raw method error.
                        let message = Some(if error.kind.is_transient() {
                            "Muse's computer is waking up \u{2014} retrying\u{2026}".to_string()
                        } else if error.kind == Kind::Auth && !expired {
                            "Checking login\u{2026}".to_string()
                        } else {
                            error.to_string()
                        });
                        let changed = t.view.error != message || t.view.connection != connection;
                        t.view.error = message;
                        t.view.connection = connection;
                        // A failed refresh is a reconnect, not a finish:
                        // keep the working indicator until real completion.
                        t.view.working = is_working(t, Instant::now());
                        changed
                    })
                    .unwrap_or(false);
                if changed {
                    crate::debug::error(&format!("Muse light chat: {error}"));
                    account.publish(&app);
                }
                // First auth miss retries promptly; confirmed expiry waits for the user.
                let slow = if expired {
                    300
                } else if error.kind == Kind::Auth {
                    2
                } else {
                    3 * u64::from(failures.min(20))
                };
                Duration::from_secs(slow)
            }
        };
        let until = tokio::time::Instant::now() + delay;
        // Status and tools are shown at once; streaming text deltas coalesce at
        // ~35 fps; history-changing events end the wait after a short batch drain.
        let mut read = false;
        let mut stream_flush_at: Option<tokio::time::Instant> = None;
        while !read {
            tokio::select! {
                _ = tokio::time::sleep_until(until) => break,
                _ = account.wake.notified() => break,
                _ = async {
                    match stream_flush_at {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    stream_flush_at = None;
                    account.publish_stream(&app);
                },
                record = next_live(&mut live) => match record {
                    Ok(Some(record)) => {
                        last_live = Instant::now();
                        let obs = account.observe(&app, &record);
                        if obs.stream_dirty {
                            if stream_flush_at.is_none() {
                                stream_flush_at = Some(tokio::time::Instant::now() + Duration::from_millis(STREAM_PUBLISH_MS));
                            }
                        } else if obs.effect == Effect::Show {
                            stream_flush_at = None;
                        }
                        read = obs.effect == Effect::Read;
                    }
                    _ => {
                        live = None;
                        read = true;
                    }
                },
            }
        }
        if read {
            // Many events arrive together; read once for all of them.
            let until = tokio::time::Instant::now() + Duration::from_millis(250);
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(until) => break,
                    record = next_live(&mut live) => match record {
                        Ok(Some(record)) => {
                            last_live = Instant::now();
                            let obs = account.observe(&app, &record);
                            if obs.stream_dirty && stream_flush_at.is_none() {
                                stream_flush_at = Some(tokio::time::Instant::now() + Duration::from_millis(STREAM_PUBLISH_MS));
                            } else if !obs.stream_dirty && obs.effect == Effect::Show {
                                stream_flush_at = None;
                            }
                        }
                        _ => live = None,
                    },
                }
            }
        }
        if stream_flush_at.take().is_some() {
            account.publish_stream(&app);
        }
    }
}

/// Put the chat on screen away, whole, so coming back to it loses nothing
/// and its work carries on meanwhile.
fn stash(track: &mut Track) {
    let session = track.view.session.clone();
    if !track.open.contains(&session) {
        track.open.push(session.clone());
    }
    track.chats.insert(
        session,
        ChatState {
            messages: std::mem::take(&mut track.view.messages),
            limit: track.limit,
            newest: track.newest,
            primed: track.primed,
            baseline: track.baseline,
            sent: track.sent,
            replied: track.replied,
            rounds: track.rounds,
            acting: track.acting,
            halts: track.halts,
            unread: false,
        },
    );
}

/// Show a chat, opening it if it was not open. The chat left behind stays
/// open in the background; switching never stops its stream or its tools.
fn switch(track: &mut Track, session: Option<String>) {
    if track.view.session == session {
        if !track.open.contains(&session) {
            track.open.push(session);
        }
        track.view.approval_mode = track.approval_modes.get(&track.view.session).copied().unwrap_or_default();
        track.view.work_mode = apptools::work_mode(&track.memory, &apptools::key(track.view.session.as_deref()));
        return;
    }
    stash(track);
    if !track.open.contains(&session) {
        track.open.push(session.clone());
    }
    // A chat opened before comes back exactly as it was left, messages and
    // all; a new one starts empty and unprimed, as it always did.
    let state = track.chats.remove(&session).unwrap_or_else(ChatState::fresh);
    track.view.messages = state.messages;
    track.limit = state.limit;
    track.newest = state.newest;
    track.primed = state.primed;
    track.baseline = state.baseline;
    track.sent = state.sent;
    track.replied = state.replied;
    track.rounds = state.rounds;
    track.acting = state.acting;
    track.halts = state.halts;
    track.view.approval_mode = track.approval_modes.get(&session).copied().unwrap_or_default();
    track.view.work_mode = apptools::work_mode(&track.memory, &apptools::key(session.as_deref()));
    track.view.session = session;
    track.view.working = is_working(track, Instant::now());
}

/// Close a chat tab: it leaves the open set (the chat itself is not
/// deleted). Closing the shown chat shows the next open one; the last
/// open chat stays.
fn close(track: &mut Track, session: &Option<String>) {
    if track.open.len() < 2 || !track.open.contains(session) {
        return;
    }
    track.open.retain(|s| s != session);
    track.chats.remove(session);
    if &track.view.session == session {
        let next = track.open.first().cloned().unwrap_or(None);
        // Force the restore path: pretend we are leaving a different chat.
        track.view.session = Some("\u{0}closing".into());
        switch(track, next);
        track.open.retain(|s| s.as_deref() != Some("\u{0}closing"));
        track.chats.remove(&Some("\u{0}closing".to_string()));
    }
}

/// Send `text` as the user.
pub(crate) async fn send(app: &AppHandle, id: &str, text: &str, in_reply_to: Option<&str>) -> Result<()> {
    send_with(app, id, text, in_reply_to, &[], &[]).await
}

/// Mentioned skills must be on the Muse computer before it is told to use them.
async fn install_mentioned(app: &AppHandle, account: &Account, gateway: &Gateway, mentions: &[Mention]) -> Result<()> {
    let wanted: Vec<&Mention> = mentions.iter().filter(|m| m.kind == "skill").collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let installed = ops::installed_skills(gateway).await?;
    for mention in wanted {
        if installed.contains(&crate::agents::skill_folder(&mention.name)) {
            continue;
        }
        let (folder, files) = crate::agents::skill_package(app, &mention.name).map_err(|e| Error::failed("skill", e))?;
        ops::install_skill(gateway, &folder, &files).await?;
        let _ = crate::agents::set_skill_enabled(app.clone(), account.id.clone(), mention.name.clone(), true);
        account.change(|t| {
            t.context_checked = false;
            t.context_retry = None;
        });
    }
    Ok(())
}

async fn send_with(
    app: &AppHandle,
    id: &str,
    text: &str,
    in_reply_to: Option<&str>,
    uploads: &[ops::Upload],
    mentions: &[Mention],
) -> Result<()> {
    send_with_opts(app, id, text, in_reply_to, uploads, mentions, false, false).await.map(|_| ())
}

async fn send_with_opts(
    app: &AppHandle,
    id: &str,
    text: &str,
    in_reply_to: Option<&str>,
    uploads: &[ops::Upload],
    mentions: &[Mention],
    force_work: bool,
    from_voice: bool,
) -> Result<(Option<String>, i64, i64)> {
    let mut full = text.trim().to_string();
    if full.is_empty() && uploads.is_empty() && mentions.is_empty() {
        return Err(Error::failed("chat.stream", "nothing to send"));
    }
    let account = account(app, id)?;
    let session = account.view().session;
    let gateway = account.gateway(app).await?;
    ensure_memory_synced_before_send(app, &account).await;
    install_mentioned(app, &account, &gateway, mentions).await?;
    let add = |full: &mut String, block: &str| {
        if !block.is_empty() {
            if !full.is_empty() {
                full.push_str("\n\n");
            }
            full.push_str(block);
        }
    };
    add(&mut full, &apptools::mentions(mentions));
    // Instructions live in Muse's persistent memory (bootstrapped once) and
    // `.agents/skills/muse-client-app/SKILL.md`. Send ONLY `[W]` or `[C]` per turn.
    let key = apptools::key(session.as_deref());
    let work = if force_work {
        account.change(|t| {
            t.memory.modes.insert(key.clone(), "work".to_string());
            if t.view.session == session {
                t.view.work_mode = true;
            }
        });
        true
    } else {
        account.change(|t| apptools::work_mode(&t.memory, &key)).unwrap_or(false)
    };
    let effective_work = work && crate::agents::settings(app).app_tools;
    add(&mut full, apptools::marker(effective_work));
    let started_ms = ops::now_ms();
    let items = ops::items(&gateway, &full, uploads).await?;
    let baseline = ops::send(&gateway, &saved(id).node_id, session.as_deref(), items, in_reply_to).await?;
    account.change(|t| {
        t.memory_dirty = false;
        t.rounds = 0;
        t.baseline = Some(baseline);
        t.sent = Some(Instant::now());
        t.replied = None;
        let key = apptools::key(session.as_deref());
        t.stopped.remove(&key);
        if from_voice {
            t.voice_turns.insert(session.clone());
        } else {
            t.voice_turns.remove(&session);
        }
        if t.statuses.get(&key).is_some_and(|s| !s.busy) || !t.statuses.contains_key(&key) {
            t.statuses.insert(
                key.clone(),
                progress::Status {
                    busy: true,
                    text: "Thinking…".into(),
                    emoji: None,
                    at_ms: started_ms,
                    code: "working".into(),
                    session: session.clone(),
                },
            );
        }
        t.working_since.entry(key).or_insert(started_ms);
        t.view.connection = "online";
        t.view.error = None;
        t.view.working = true;
    });
    account.persist();
    account.publish(app);
    crate::pill::sync_accounts(app);
    account.wake.notify_one();
    Ok((session, baseline, started_ms))
}

/// Put text in the message box without sending it.
pub(crate) fn compose(app: &AppHandle, id: &str, text: &str) -> Result<()> {
    let account = account(app, id)?;
    account.change(|t| t.draft = Some(text.to_string()));
    let _ = app.emit_to(EventTarget::webview(crate::webview_label(id)), "chat://compose", ());
    Ok(())
}

/// Answer a Muse approval with one of the options it offered.
pub(crate) async fn decide(
    app: &AppHandle,
    id: &str,
    approval: &str,
    kind: &str,
    scope: Option<&str>,
    expected: Option<&Approval>,
) -> Result<()> {
    let account = account(app, id)?;
    let _deciding = account.deciding.lock().await;
    let found = account
        .view()
        .approvals
        .into_iter()
        .find(|a| a.id == approval)
        .ok_or_else(|| Error::failed("egress.approval.decide", "that request is no longer waiting"))?;
    if expected.is_some_and(|shown| shown != &found) {
        return Err(Error::failed("egress.approval.decide", "that request changed; review it again"));
    }
    let gateway = account.gateway(app).await?;
    ops::decide(&gateway, &found, kind, scope).await?;
    account.change(|t| {
        t.view.approvals.retain(|a| a.id != approval);
        t.approval_attempts.insert(approval.to_string(), true);
        t.approvals_read = None;
    });
    crate::approvals::sync_muse(app, id, &account.view().approvals);
    account.publish(app);
    account.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) fn chat_approval_mode(
    app: AppHandle,
    webview: tauri::Webview,
    session: Option<String>,
    mode: ApprovalMode,
) -> std::result::Result<(), String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let (saved, voice_active) = account
        .change(|t| {
            if t.view.session != session {
                return (false, false);
            }
            let voice_active = t.voice_turns.contains(&session);
            t.memory.approvals.insert(apptools::key(session.as_deref()), mode);
            t.approval_modes.insert(session, mode);
            t.view.approval_mode = mode;
            t.approvals_read = None;
            (true, voice_active)
        })
        .unwrap_or((false, false));
    if !saved {
        return Err("The active chat changed. Choose a preset in the current chat.".into());
    }
    account.persist();
    if mode == ApprovalMode::All && !voice_active {
        crate::approvals::approve_pending_local(&app, &account.id);
    }
    account.publish(&app);
    account.wake.notify_one();
    Ok(())
}

/// Switch this chat between Work and Chat. Remembered per chat.
#[tauri::command]
pub(crate) fn chat_work_mode(
    app: AppHandle,
    webview: tauri::Webview,
    session: Option<String>,
    work: bool,
) -> std::result::Result<(), String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let saved = account.change(|t| {
        if t.view.session != session {
            return false;
        }
        let key = apptools::key(session.as_deref());
        t.memory.modes.insert(key, if work { "work" } else { "chat" }.to_string());
        t.view.work_mode = work;
        true
    });
    if saved != Some(true) {
        return Err("The active chat changed. Switch mode in the current chat.".into());
    }
    account.persist();
    account.publish(&app);
    Ok(())
}

/// ask_cosmo (relay, limited secret): send `text` into the dedicated
/// Discord side chat for this account and wait for Cosmo's reply.
/// Session id is kept in the relay pairing file by relay.rs helpers.
pub(crate) async fn ask_cosmo(app: &AppHandle, id: &str, question: &str) -> std::result::Result<String, String> {
    let gateway = connected(app, id).await.map_err(text)?;
    let mut session = crate::relay::ask_session(id);
    if session.is_empty() {
        session = ops::new_session(&gateway).await.map_err(text)?;
        let _ = ops::rename_session(&gateway, &session, "Discord /ask").await;
        crate::relay::store_ask_session(id, &session)?;
    }
    let full = format!("[Discord /ask] {question}\n\n(Answer for Discord: short, plain text, boss register. This chat is the Discord bridge.)");
    let items = ops::items(&gateway, &full, &[]).await.map_err(text)?;
    let baseline = ops::send(&gateway, &saved(id).node_id, Some(&session), items, None).await.map_err(text)?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(100);
    while std::time::Instant::now() < end {
        let (messages, _) = ops::history(&gateway, Some(&session), 15).await.map_err(text)?;
        let replies: Vec<&str> = messages.iter().filter(|m| chat::is_reply(m, baseline)).map(|m| m.text.as_str()).collect();
        if !replies.is_empty() {
            // Give a multi-part reply a moment to finish landing.
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let (messages, _) = ops::history(&gateway, Some(&session), 15).await.map_err(text)?;
            let replies: Vec<&str> = messages.iter().filter(|m| chat::is_reply(m, baseline)).map(|m| m.text.as_str()).collect();
            return Ok(replies.join("\n\n"));
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    Err("no reply in time".into())
}

/// Accounts answering a question from another Muse right now. One of them
/// may not ask back while it answers, so two Muses can never wait on each
/// other, and each answers one question at a time.
static ANSWERING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// How long `ask_muse` waits for the answer. Below the relay's call timeout.
const ASK_WAIT: Duration = Duration::from_secs(100);

/// The Muse `to` names: an account id, its label or its Muse's name. With
/// no name, the one other signed-in account, if there is exactly one. A name
/// that matches nobody still reaches the only other Muse: Muse often names
/// it by a name this app has not loaded yet (the other account asleep), and
/// refusing that was the main reason "ask the other Muse" failed.
fn other_muse(app: &AppHandle, from: &str, to: Option<&str>) -> std::result::Result<String, String> {
    let others: Vec<String> = account_ids(app).into_iter().filter(|id| id != from && signed_in(id)).collect();
    let name = |id: &str| status(app, id).3.unwrap_or_else(|| crate::account_label(app, id));
    let squash = |t: &str| t.trim().trim_start_matches('@').to_lowercase().replace([' ', '_', '-'], "");
    let wanted = to.map(squash).filter(|t| !t.is_empty());
    let matches = |id: &String, w: &str| {
        [id.clone(), crate::account_label(app, id), name(id)].iter().any(|candidate| {
            let c = squash(candidate);
            !c.is_empty() && (c == w || c.starts_with(w) || w.starts_with(&c))
        })
    };
    let found: Vec<&String> = match &wanted {
        Some(w) => others.iter().filter(|id| matches(id, w)).collect(),
        None => others.iter().collect(),
    };
    match (found.as_slice(), others.as_slice()) {
        ([one], _) => Ok((*one).clone()),
        (_, []) => Err("the user has no other signed-in Muse in this app".into()),
        ([], [only]) => Ok(only.clone()),
        _ => Err(format!(
            "say which Muse with \"to\": {}",
            others.iter().map(|id| name(id)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The replies after the last question asked in `session`.
fn answer_in(messages: &[Message]) -> Option<String> {
    let asked = messages.iter().rposition(|m| m.role == "user")?;
    let replies: Vec<&str> = messages[asked..].iter().filter(|m| chat::is_reply(m, i64::MIN)).map(|m| m.text.as_str()).collect();
    (!replies.is_empty() && messages[asked..].iter().all(|m| m.role != "assistant" || m.done)).then(|| replies.join("\n\n"))
}

/// One Muse asks another (the `ask_muse` tool). The question goes into a
/// side chat of the other account, "Asked by <name>", and its answer comes
/// back as the tool result. With `check`, only the latest answer there is
/// read, for a question that took longer than the wait.
pub(crate) async fn ask_muse(
    app: &AppHandle,
    from: &str,
    to: Option<&str>,
    question: &str,
    check: bool,
) -> std::result::Result<String, String> {
    let to = other_muse(app, from, to)?;
    let from_name = status(app, from).3.unwrap_or_else(|| crate::account_label(app, from));
    let to_name = status(app, &to).3.unwrap_or_else(|| crate::account_label(app, &to));
    let gateway = connected(app, &to).await.map_err(text)?;
    let mut sessions: HashMap<String, String> = kept(&to, "asked.json");
    if check {
        let session = sessions.get(from).ok_or_else(|| format!("you have not asked {to_name} anything yet"))?;
        let (messages, _) = ops::history(&gateway, Some(session), 15).await.map_err(text)?;
        return answer_in(&messages).ok_or_else(|| format!("{to_name} has not finished answering yet"));
    }
    let question = question.trim();
    if question.is_empty() {
        return Err("give a \"question\"".into());
    }
    {
        let mut answering = ANSWERING.lock().map_err(|e| e.to_string())?;
        if answering.iter().any(|a| a == from) {
            return Err("you are answering a question from another Muse: answer it yourself instead of asking back".into());
        }
        if answering.iter().any(|a| *a == to) {
            return Err(format!("{to_name} is already answering a question; try again in a minute"));
        }
        answering.push(to.clone());
    }
    // Stop in the asking Muse's chats ends the wait too (and frees the
    // other Muse for the next question).
    let asked_at = ops::now_ms();
    let halted = || {
        existing(app, from)
            .and_then(|a| a.change(|t| t.stopped.values().any(|at| *at >= asked_at)))
            .unwrap_or(false)
    };
    let result = async {
        let full = format!(
            "[Question from {from_name}, the user's other Muse, through the Muse desktop app]\n{question}\n\n(Answer here. Your reply goes back to {from_name} as written: complete and to the point, plain text or markdown, no option buttons, widgets or muse-app tool blocks.)"
        );
        let items = ops::items(&gateway, &full, &[]).await.map_err(text)?;
        let node = saved(&to).node_id;
        // The side chat is reused; if it was deleted on the other side, start
        // a new one instead of failing every time from then on.
        let mut session = sessions.get(from).cloned();
        let mut sent = None;
        for _ in 0..2 {
            let current = match session.clone() {
                Some(session) => session,
                None => {
                    let fresh = ops::new_session(&gateway).await.map_err(text)?;
                    let _ = ops::rename_session(&gateway, &fresh, &format!("Asked by {from_name}")).await;
                    sessions.insert(from.to_string(), fresh.clone());
                    keep(&to, "asked.json", &sessions);
                    fresh
                }
            };
            match ops::send(&gateway, &node, Some(&current), items.clone(), None).await {
                Ok(baseline) => {
                    sent = Some((current, baseline));
                    break;
                }
                Err(error) if session.is_some() => {
                    crate::debug::error(&format!("ask_muse: side chat refused ({error}); starting a new one"));
                    sessions.remove(from);
                    session = None;
                }
                Err(error) => return Err(text(error)),
            }
        }
        let (session, baseline) = sent.ok_or_else(|| format!("could not reach {to_name}"))?;
        let end = Instant::now() + ASK_WAIT;
        let mut settled: Option<(usize, Instant)> = None;
        while Instant::now() < end {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if halted() {
                return Err("stopped by the user".into());
            }
            let (messages, _) = ops::history(&gateway, Some(&session), 15).await.map_err(text)?;
            let replies: Vec<&Message> = messages.iter().filter(|m| chat::is_reply(m, baseline)).collect();
            // A draft that stopped changing long ago is not still being written.
            let writing = messages
                .iter()
                .any(|m| m.role == "assistant" && m.seq > baseline && !m.done && ops::now_ms() - m.at_ms < 90_000);
            if replies.is_empty() || writing {
                settled = None;
                continue;
            }
            // A reply in several parts: wait until no new part came for a few seconds.
            match settled {
                Some((count, since)) if count == replies.len() && since.elapsed() >= Duration::from_secs(4) => {
                    let answer: Vec<&str> = replies.iter().map(|m| m.text.as_str()).collect();
                    return Ok(format!("{to_name} answered:\n\n{}", answer.join("\n\n")));
                }
                Some((count, _)) if count == replies.len() => {}
                _ => settled = Some((replies.len(), Instant::now())),
            }
        }
        Err(format!(
            "{to_name} has not answered within {} s; it is still working in its chat \"Asked by {from_name}\". Call ask_muse again with \"check\": true for the answer.",
            ASK_WAIT.as_secs()
        ))
    }
    .await;
    if let Ok(mut answering) = ANSWERING.lock() {
        answering.retain(|a| *a != to);
    }
    result
}

/// A chat beside the user's own, for one purpose. The app runs no tools for
/// it: only chats the user opened are watched for requests.
pub(crate) async fn side_chat(app: &AppHandle, id: &str, title: &str) -> std::result::Result<String, String> {
    let gateway = connected(app, id).await.map_err(text)?;
    let session = ops::new_session(&gateway).await.map_err(text)?;
    let _ = ops::rename_session(&gateway, &session, title).await;
    Ok(session)
}

/// A side chat that has served its purpose.
pub(crate) async fn side_close(app: &AppHandle, id: &str, session: &str) {
    if let Ok(gateway) = connected(app, id).await {
        let _ = ops::delete_session(&gateway, session).await;
    }
}

/// Send `question` to a side chat and stream the reply as fast as it arrives.
/// Races live `chat.subscribe` deltas/session updates against a crisp history
/// check so answers land immediately without waiting for double polls.
pub(crate) async fn side_ask_stream(
    app: &AppHandle,
    id: &str,
    session: &str,
    question: &str,
    wait: Duration,
    mut on_draft: impl FnMut(&str) + Send,
) -> std::result::Result<String, String> {
    let gateway = connected(app, id).await.map_err(text)?;
    let mut live = gateway
        .open("chat.subscribe", &json!({"capabilities": ["chat_cancel", "delta_stream"]}))
        .ok();
    let items = ops::items(&gateway, question, &[]).await.map_err(text)?;
    let baseline = ops::send(&gateway, &saved(id).node_id, Some(session), items, None).await.map_err(text)?;
    let end = Instant::now() + wait;
    let mut streamed = String::new();
    let mut last_sent = String::new();
    let mut next_poll = tokio::time::Instant::now() + Duration::from_millis(350);

    while Instant::now() < end {
        let mut check_now = false;
        tokio::select! {
            biased;
            record = next_live(&mut live) => match record {
                Ok(Some(record)) => {
                    let payload = &record["payload"];
                    let ev = record["event"].as_str().unwrap_or("");
                    let for_me = payload["session_id"].as_str() == Some(session)
                        || record["session_id"].as_str() == Some(session);
                    if for_me && ev == "delta.text_append" {
                        if let Some(chunk) = payload["text"].as_str() {
                            streamed.push_str(chunk);
                            if streamed != last_sent {
                                last_sent = streamed.clone();
                                on_draft(&streamed);
                            }
                        }
                    } else if for_me && matches!(ev, "delta.message_done" | "message.assistant") {
                        check_now = true;
                    } else if ev == "sessions.updated" {
                        check_now = true;
                    }
                }
                _ => {
                    live = None;
                }
            },
            _ = tokio::time::sleep_until(next_poll) => {
                check_now = true;
            }
        }
        if !check_now {
            continue;
        }
        next_poll = tokio::time::Instant::now() + Duration::from_millis(450);
        let (messages, _) = ops::history(&gateway, Some(session), 15).await.map_err(text)?;
        if let Some(draft) = messages.iter().rev().find(|m| m.role == "assistant" && m.seq > baseline && !m.done && !m.text.is_empty()) {
            if draft.text.len() > last_sent.len() {
                last_sent = draft.text.clone();
                on_draft(&last_sent);
            }
        }
        let replies: Vec<&str> = messages.iter().filter(|m| chat::is_reply(m, baseline)).map(|m| m.text.as_str()).collect();
        let writing = messages.iter().any(|m| m.role == "assistant" && m.seq > baseline && !m.done);
        if !writing && !replies.is_empty() {
            return Ok(replies.join("\n\n"));
        }
    }
    Err(format!("no reply within {} seconds", wait.as_secs()))
}

/// Write speech down with Meta's speech service, as dictation does.
pub(crate) async fn write_down(
    id: &str,
    audio: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    heard: impl FnMut(&str),
) -> std::result::Result<String, String> {
    let cookies = login::header(&login::load(&cookie_file(id)).map_err(text)?);
    super::dictation::transcribe(&cookies, audio, heard).await.map_err(text)
}

pub(crate) async fn connected(app: &AppHandle, id: &str) -> Result<Gateway> {
    account(app, id)?.gateway(app).await
}

// ---- Commands for the chat page. The account is the page's own, taken from
// its webview label, so one chat can never act as another. ----

pub(crate) fn own(webview: &tauri::Webview) -> std::result::Result<String, String> {
    let local = webview.url().is_ok_and(|u| u.path() == "/chat.html" && u.scheme() != "https");
    webview
        .label()
        .strip_prefix("muse-")
        .filter(|id| local && !crate::pages::is_page_id(id))
        .map(String::from)
        .ok_or_else(|| "only the chat page may do this".to_string())
}

fn text(error: Error) -> String {
    error.to_string()
}

#[derive(Serialize)]
pub(crate) struct Subscription {
    view: View,
    draft: Option<String>,
    /// Logins on this computer that could be used.
    sources: Vec<login::Source>,
}

async fn sources(app: &AppHandle, id: &str) -> Vec<login::Source> {
    let jar = app_jar(app, id);
    tauri::async_runtime::spawn_blocking(move || login::sources(&jar)).await.unwrap_or_default()
}

/// Start (or rejoin) this chat's updates; they arrive as `chat://state`.
#[tauri::command]
pub(crate) async fn subscribe(app: AppHandle, webview: tauri::Webview) -> std::result::Result<Subscription, String> {
    let id = own(&webview)?;
    if !signed_in(&id) {
        let view = View { account: id.clone(), connection: "signed_out", ..View::default() };
        return Ok(Subscription { view, draft: None, sources: sources(&app, &id).await });
    }
    let account = account(&app, &id).map_err(text)?;
    account.wake.notify_one();
    let draft = account.change(|t| t.draft.take()).flatten();
    let view = account.snapshot(&app);
    let sources = if view.connection == "expired" { sources(&app, &id).await } else { Vec::new() };
    Ok(Subscription { view, draft, sources })
}

/// Use a login already on this computer, from the chat's sign-in screen.
#[tauri::command]
pub(crate) async fn chat_sign_in(app: AppHandle, webview: tauri::Webview, source: String) -> std::result::Result<(), String> {
    light_sign_in(app, own(&webview)?, source).await
}

/// Open the muse.ai sign-in window for this chat.
#[tauri::command]
pub(crate) async fn chat_sign_in_web(app: AppHandle, webview: tauri::Webview) -> std::result::Result<(), String> {
    super::signin::open(&app, &own(&webview)?).await
}

#[tauri::command]
pub(crate) async fn send_message(
    app: AppHandle,
    webview: tauri::Webview,
    message: String,
    in_reply_to: Option<String>,
    files: Option<Vec<ops::Upload>>,
    mentions: Option<Vec<Mention>>,
) -> std::result::Result<(), String> {
    send_with(
        &app,
        &own(&webview)?,
        &message,
        in_reply_to.as_deref(),
        &files.unwrap_or_default(),
        &mentions.unwrap_or_default(),
    )
    .await
    .map_err(text)
}

/// The Now screen: give a Muse something to do, in the chat it has open. Only
/// the interface may call this (capabilities/default.json).
#[tauri::command]
pub(crate) async fn start_task(app: AppHandle, account: String, text: String) -> std::result::Result<(), String> {
    if !signed_in(&account) {
        return Err("That Muse is not signed in.".into());
    }
    send_with(&app, &account, &text, None, &[], &[]).await.map_err(self::text)
}

/// The start of the last thing the user asked for in the open chat.
pub(crate) fn last_request(app: &AppHandle, id: &str) -> Option<String> {
    let view = account(app, id).ok()?.view();
    // Nothing from a temporary chat is kept anywhere.
    if view.temporary {
        return None;
    }
    let asked = view.messages.iter().rev().find(|m| m.role == "user")?;
    let line = asked.text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(90).collect())
}

/// Save one widget's state to the backend store the agent reads, with
/// optimistic-concurrency base_version (retry once on conflict with the
/// version the backend reports). On submit, notify the agent with a
/// structured widget_ref item — never a fake visible user message.
/// Returns {version, applied} so the page tracks the next base_version.
/// Failures return Err and the page shows them; nothing is silent.
#[tauri::command]
pub(crate) async fn widget_state_backend(
    app: AppHandle,
    webview: tauri::Webview,
    widget_id: String,
    state: Value,
    base_version: i64,
    submit: bool,
    in_reply_to: Option<String>,
) -> std::result::Result<Value, String> {
    if widget_id.is_empty() || widget_id.len() > 200 {
        return Err("bad widget id".into());
    }
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let gateway = account.gateway(&app).await.map_err(text)?;
    let session = account.view().session;
    let mut reply = ops::widget_state_set(&gateway, &widget_id, &state, base_version).await.map_err(text)?;
    if reply["applied"] != true {
        let current = reply["state"]["version"].as_i64().unwrap_or(0);
        reply = ops::widget_state_set(&gateway, &widget_id, &state, current).await.map_err(text)?;
        if reply["applied"] != true {
            return Err(format!("widget state conflict at version {current}"));
        }
    }
    let version = reply["state"]["version"].as_i64().unwrap_or(base_version + 1);
    if submit {
        let node_id = saved(&account.id).node_id;
        ops::send_widget_ref(&gateway, &node_id, session.as_deref(), &widget_id, in_reply_to.as_deref())
            .await
            .map_err(text)?;
        // The agent is now working on the input: status must say so.
        account.change(|t| {
            t.sent = Some(Instant::now());
            t.replied = None;
            t.stopped.remove(&apptools::key(session.as_deref()));
            t.view.working = true;
        });
        account.publish(&app);
        account.wake.notify_one();
    }
    Ok(serde_json::json!({"version": version, "applied": true}))
}

/// Stop EVERYTHING in `id`'s active chat (or a specific `session`): the turn,
/// its subagents and browser tasks (backend cancel), app-tool rounds (halts),
/// shell jobs and the mic on this computer. Status clears even if the cancel
/// call fails, and halted rounds never send late results.
pub(crate) async fn stop_session(
    app: &AppHandle,
    id: &str,
    session: Option<String>,
) -> std::result::Result<(), String> {
    let account = account(app, id).map_err(text)?;
    account.change(|t| {
        if t.view.session == session {
            t.halts += 1;
            t.sent = None;
            t.replied = None;
            t.view.working = false;
            t.acting = false;
        }
        if let Some(state) = t.chats.get_mut(&session) {
            state.halts += 1;
            state.acting = false;
            state.sent = None;
            state.replied = None;
        }
        let key = apptools::key(session.as_deref());
        t.statuses.remove(&key);
        t.drafts.retain(|d| d.session != session);
        let stopped = ops::now_ms();
        t.stopped.insert(key.clone(), stopped);
        t.task_cutoff.insert(key.clone(), stopped);
        t.voice_turns.remove(&session);
        t.working_since.remove(&key);
        progress::settle(&mut t.log, &session, ops::now_ms());
        // The app's own steps (ask_muse, a page action) end here too.
        for entry in t.log.iter_mut().filter(|a| a.source == "app" && a.state == "running" && a.session == session) {
            entry.state = "failed".into();
            entry.done_ms = Some(ops::now_ms());
            entry.output = "Stopped by you".into();
        }
        t.log_dirty = true;
    });
    crate::tabs::cancel_completion(app, id);
    account.publish(app);
    crate::pill::sync_accounts(app);
    account.wake.notify_one();
    stop_mic_for_call(app);
    crate::workflows::stop_for(app, id);
    let shell_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = shell_app;
        crate::shell::stop_all("stopped from chat");
    });
    let gateway = account.gateway(app).await.map_err(text)?;
    ops::cancel(&gateway, session.as_deref()).await.map_err(text)?;
    account.publish(app);
    account.wake.notify_one();
    Ok(())
}

pub(crate) async fn stop_account(app: &AppHandle, id: &str) -> std::result::Result<(), String> {
    let account = account(app, id).map_err(text)?;
    let session = account.view().session;
    stop_session(app, id, session).await
}

#[tauri::command]
pub(crate) async fn chat_stop(app: AppHandle, webview: tauri::Webview) -> std::result::Result<(), String> {
    stop_account(&app, &own(&webview)?).await
}

fn go_to(app: &AppHandle, account: &Account, session: Option<String>) {
    account.change(|t| switch(t, session));
    account.publish(app);
    account.wake.notify_one();
}

#[tauri::command]
pub(crate) async fn chat_new(app: AppHandle, webview: tauri::Webview) -> std::result::Result<String, String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let session = ops::new_session(&account.gateway(&app).await.map_err(text)?).await.map_err(text)?;
    // Nothing is in it yet, so the first request in it is new.
    account.change(|t| t.memory.marks.insert(apptools::key(Some(&session)), 0));
    go_to(&app, &account, Some(session.clone()));
    Ok(session)
}

/// A private chat: nothing of it is written to this computer, and closing it
/// deletes it from the Muse as well.
#[tauri::command]
pub(crate) async fn chat_new_temporary(app: AppHandle, webview: tauri::Webview) -> std::result::Result<String, String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let gateway = account.gateway(&app).await.map_err(text)?;
    let session = ops::new_session(&gateway).await.map_err(text)?;
    // Written before anything else, so a crash still finds it at the next start.
    let list = account
        .change(|t| {
            t.temp.insert(session.clone());
            t.memory.marks.insert(apptools::key(Some(&session)), 0);
            t.temp.iter().cloned().collect::<Vec<_>>()
        })
        .unwrap_or_default();
    keep(&account.id, "temp.json", &list);
    let _ = ops::rename_session(&gateway, &session, "Temporary chat").await;
    go_to(&app, &account, Some(session.clone()));
    Ok(session)
}

/// Delete temporary chats left from a run that ended without closing them.
async fn clear_temp(app: AppHandle, account: Arc<Account>) {
    let left: Vec<String> = kept(&account.id, "temp.json");
    if left.is_empty() {
        return;
    }
    let Ok(gateway) = account.gateway(&app).await else { return };
    let mut failed = Vec::new();
    for session in left {
        // Skip sessions actively owned by this run (e.g. a live temporary chat
        // or an in-flight memory setup chat created before clear_temp ran).
        if account.change(|t| t.temp.contains(&session)) == Some(true) {
            continue;
        }
        if ops::delete_session(&gateway, &session).await.is_err() {
            failed.push(session);
        } else {
            for page in crate::pages::all(&app).iter().filter(|p| p.belongs_to(&account.id, Some(&session))) {
                let _ = crate::pages::close(&app, &page.id);
            }
            crate::widgets::forget_chat(&account.id, &session);
        }
    }
    // Chats made since this run began are still open: keep them listed too (deduped).
    let open_now: Vec<String> = account.change(|t| t.temp.iter().cloned().collect()).unwrap_or_default();
    for session in open_now {
        if !failed.contains(&session) {
            failed.push(session);
        }
    }
    keep(&account.id, "temp.json", &failed);
}

#[tauri::command]
pub(crate) async fn chat_rename(
    app: AppHandle,
    webview: tauri::Webview,
    session: String,
    title: String,
) -> std::result::Result<(), String> {
    let gateway = connected(&app, &own(&webview)?).await.map_err(text)?;
    let title: String = title.trim().chars().take(80).collect();
    if title.is_empty() {
        return Err("give the chat a name".into());
    }
    ops::rename_session(&gateway, &session, &title).await.map_err(text)
}

/// Remove a deleted side chat cleanly from `Track`.
/// - Leaves `track.view.session` untouched when deleting a non-active chat.
/// - Switches cleanly to `main` (`None`) without re-stashing the deleted chat
///   when deleting the currently open chat.
/// Returns `true` if the active view switched away from the deleted chat.
fn remove_deleted_session(track: &mut Track, session: &str) -> bool {
    let target = Some(session.to_string());
    let key = apptools::key(Some(session));
    let was_active = track.view.session.as_deref() == Some(session);

    track.open.retain(|s| s.as_deref() != Some(session));
    track.chats.remove(&target);
    track.titles.remove(&target);
    track.approval_modes.remove(&target);
    track.memory.approvals.remove(session);
    track.memory.marks.remove(session);
    track.memory.modes.remove(session);
    track.log.retain(|a| a.session.as_deref() != Some(session));
    track.log_dirty = true;
    track.statuses.remove(&key);
    track.drafts.retain(|d| d.session.as_deref() != Some(session));
    track.stopped.remove(&key);
    track.task_cutoff.remove(&key);
    track.working_since.remove(&key);
    track.voice_turns.remove(&target);
    track.temp.remove(session);

    if was_active {
        // Use a temporary sentinel so `switch` never stashes the deleted chat
        // back into `open` or `chats`.
        track.view.session = Some("\u{0}deleted".into());
        switch(track, None);
        track.open.retain(|s| s.as_deref() != Some("\u{0}deleted"));
        track.chats.remove(&Some("\u{0}deleted".to_string()));
    }
    was_active
}

#[tauri::command]
pub(crate) async fn chat_delete(app: AppHandle, webview: tauri::Webview, session: String) -> std::result::Result<(), String> {
    let session = session.trim().to_string();
    if session.is_empty() || session.eq_ignore_ascii_case("main") {
        return Err("the main chat cannot be deleted".into());
    }
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let is_main = account
        .change(|t| t.main_session_id.as_deref() == Some(session.as_str()))
        .unwrap_or(false);
    if is_main {
        return Err("the main chat cannot be deleted".into());
    }
    ops::delete_session(&account.gateway(&app).await.map_err(text)?, &session).await.map_err(text)?;
    let (switched, temp_list) = account
        .change(|t| {
            let switched = remove_deleted_session(t, &session);
            let list: Vec<String> = t.temp.iter().cloned().collect();
            (switched, list)
        })
        .unwrap_or((false, Vec::new()));
    keep(&account.id, "temp.json", &temp_list);
    crate::widgets::forget_chat(&account.id, &session);
    crate::pill::on_session_deleted(&app, &account.id, &session);
    account.persist();
    account.publish(&app);
    if switched {
        account.wake.notify_one();
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn chat_search(app: AppHandle, webview: tauri::Webview, query: String) -> std::result::Result<Vec<Value>, String> {
    let gateway = connected(&app, &own(&webview)?).await.map_err(text)?;
    let query: String = query.trim().chars().take(200).collect();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    ops::search(&gateway, &query).await.map_err(text)
}

/// The skills and tools that can be mentioned.
#[tauri::command]
pub(crate) async fn chat_library(app: AppHandle, webview: tauri::Webview) -> std::result::Result<Vec<Value>, String> {
    own(&webview)?;
    Ok(crate::agents::skill_list(&app)
        .into_iter()
        .map(|(_, name, title, about)| json!({"kind": "skill", "name": name, "title": title, "description": about}))
        .collect())
}

/// Answer a question from a tool on this computer, from this Muse's chat.
#[tauri::command]
pub(crate) async fn chat_local_decide(
    app: AppHandle,
    webview: tauri::Webview,
    request: u64,
    allow: bool,
    always: bool,
) -> std::result::Result<(), String> {
    let id = own(&webview)?;
    if !crate::approvals::local_for(&app, &id).iter().any(|r| r.id == request) {
        return Err("that question is no longer waiting".into());
    }
    crate::approvals::answer(&app, request, allow, always);
    Ok(())
}

/// The picture on the clipboard, for when a paste carries none.
#[tauri::command]
pub(crate) async fn chat_clipboard_image(
    app: AppHandle,
    webview: tauri::Webview,
) -> std::result::Result<tauri::ipc::Response, String> {
    own(&webview)?;
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
            let png = clipboard.wait_for_image().and_then(|image| image.save_to_bufferv("png", &[]).ok());
            let _ = tx.send(png);
        })
        .map_err(|e| e.to_string())?;
        let png = tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(5)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|_| "the clipboard did not answer".to_string())?;
        return png.map(tauri::ipc::Response::new).ok_or_else(|| "no picture on the clipboard".to_string());
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        Err("not supported here".into())
    }
}

/// Load further back.
#[tauri::command]
pub(crate) async fn get_history(app: AppHandle, webview: tauri::Webview) -> std::result::Result<(), String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    account.change(|t| t.limit = (t.limit + PAGE_SIZE * 2).min(MAX_PAGE));
    account.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) async fn chat_sessions(app: AppHandle, webview: tauri::Webview) -> std::result::Result<Value, String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    let gateway = account.gateway(&app).await.map_err(text)?;
    let reply = gateway.call("sessions.list", json!({})).await.map_err(text)?;
    let sessions = reply["sessions"]
        .as_array()
        .into_iter()
        .flatten();
    let main = sessions.clone().find_map(|s| {
        (s["is_thread"] == false).then(|| s["session_id"].as_str()).flatten().map(String::from)
    });
    let listed: Vec<Value> = sessions
        .filter(|s| s["archived"] != Value::Bool(true) && s["is_thread"] == Value::Bool(true))
        .cloned()
        .collect();
    let sessions: Vec<Value> = account
        .change(|t| {
            if let Some(main_id) = main {
                learn_main_session(t, main_id);
            }
            for s in &listed {
                if let (Some(id), Some(title)) = (s["session_id"].as_str(), s["title"].as_str()) {
                    if !title.is_empty() {
                        t.titles.insert(Some(id.to_string()), title.to_string());
                    }
                }
            }
            let now = Instant::now();
            listed
                .iter()
                .map(|s| {
                    let id = s["session_id"].as_str().map(String::from);
                    let unread = t.chats.get(&id).is_some_and(|c| c.unread)
                        || s["unread_count"].as_i64().is_some_and(|n| n > 0);
                    json!({
                        "id": s["session_id"],
                        "title": s["title"],
                        "unread": s["unread_count"],
                        "working": chat_working(t, &id, now),
                        "open": t.open.contains(&id),
                        "has_unread": unread,
                        "temporary": id.as_ref().is_some_and(|s| t.temp.contains(s)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    account.publish(&app);
    Ok(Value::Array(sessions))
}

fn desk_rows(t: &mut Track, previews: bool) -> Vec<Value> {
    let now = ops::now_ms();
    let mut rows = Vec::new();
    for tab in tabs(t, Instant::now()) {
        if tab.temporary { continue; }
        let mut row = json!({"session": tab.session, "title": tab.title, "phase": tab.phase, "unread": tab.unread});
        if previews {
            let messages = if tab.active {
                Some(&t.view.messages)
            } else {
                t.chats.get(&tab.session).map(|chat| &chat.messages)
            };
            let reply = messages.and_then(|list| list.iter().rev().find(|m| m.role == "assistant" && !m.text.is_empty()));
            let draft = t.drafts.iter().rev().find(|d| d.session == tab.session && !d.text.is_empty()
                && (d.done || progress::draft_live(d, now))
                && !before_stop(t, &apptools::key(tab.session.as_deref()), d.at_ms));
            let latest = reply.map(|m| (m.at_ms, &m.text)).into_iter()
                .chain(draft.map(|d| (d.at_ms, &d.text))).max_by_key(|(at, _)| *at);
            if let Some((at, text)) = latest {
                let mut chars = text.chars();
                let mut excerpt: String = chars.by_ref().take(1200).collect();
                if chars.next().is_some() { excerpt.push('…'); }
                row["reply"] = json!(excerpt);
                row["at"] = json!(at);
            }
        }
        rows.push(row);
    }
    if !previews {
        for (session, title) in &t.titles {
            if session.is_some() && !t.open.contains(session) && session != &t.view.session
                && !session.as_ref().is_some_and(|s| t.temp.contains(s)) {
                rows.push(json!({"session": session, "title": title}));
            }
        }
    }
    rows
}

#[tauri::command]
pub(crate) async fn desk_chats(app: AppHandle, previews: bool) -> Value {
    let state = app.state::<Light>();
    let Ok(accounts) = state.0.lock() else { return json!({}) };
    let live = accounts.clone();
    drop(accounts);
    let mut result = json!({});
    for (id, agent) in live {
        if signed_in(&id) {
            result[id.as_str()] = Value::Array(agent.change(|t| desk_rows(t, previews)).unwrap_or_default());
        }
    }
    result
}

#[tauri::command]
pub(crate) async fn desk_switch(app: AppHandle, id: String, session: Option<String>) -> std::result::Result<(), String> {
    let agent = account(&app, &id).map_err(text)?;
    let changed = agent.change(|t| {
        if session.as_ref().is_some_and(|s| t.temp.contains(s))
            || !(t.open.contains(&session) || t.titles.contains_key(&session) || session == t.view.session) {
            return false;
        }
        switch(t, session);
        true
    });
    if changed != Some(true) { return Err("Chat is no longer available".into()); }
    agent.publish(&app);
    agent.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) async fn chat_switch(
    app: AppHandle,
    webview: tauri::Webview,
    session: Option<String>,
) -> std::result::Result<(), String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    account.change(|t| switch(t, session.filter(|s| !s.is_empty())));
    account.publish(&app);
    account.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) async fn chat_close(
    app: AppHandle,
    webview: tauri::Webview,
    session: Option<String>,
) -> std::result::Result<(), String> {
    let account = account(&app, &own(&webview)?).map_err(text)?;
    account.change(|t| close(t, &session.filter(|s| !s.is_empty())));
    account.publish(&app);
    account.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub(crate) async fn chat_decide(
    app: AppHandle,
    webview: tauri::Webview,
    approval: String,
    kind: String,
    scope: Option<String>,
) -> std::result::Result<(), String> {
    decide(&app, &own(&webview)?, &approval, &kind, scope.as_deref(), None).await.map_err(text)
}

/// "Always allow" on an approval card: remember a rule for what it reaches
/// (this Muse only), and allow this request now.
#[tauri::command]
pub(crate) async fn chat_always_allow(app: AppHandle, webview: tauri::Webview, approval: String) -> std::result::Result<String, String> {
    let id = own(&webview)?;
    let account = account(&app, &id).map_err(text)?;
    let found = account
        .view()
        .approvals
        .into_iter()
        .find(|a| a.id == approval)
        .ok_or("that request is no longer waiting")?;
    let target = found.target.clone().ok_or("this request names nothing to always allow")?;
    let option = found.allow_option().cloned().ok_or("this request offers no way to allow it")?;
    super::rules::add(&id, &target)?;
    decide(&app, &id, &approval, &option.kind, option.scope.as_deref(), None).await.map_err(text)?;
    Ok(target)
}

async fn fetch(app: &AppHandle, id: &str, path: &str) -> std::result::Result<Arc<[u8]>, String> {
    let trimmed = path.trim();
    if trimmed.starts_with("local://") || trimmed.starts_with("file://") {
        let app = app.clone();
        let raw = trimmed.to_string();
        return tauri::async_runtime::spawn_blocking(move || crate::computer::read_local_media(&app, &raw))
            .await
            .map_err(|e| e.to_string())?
            .map(|(_, bytes)| Arc::<[u8]>::from(bytes));
    }
    let media = chat::media_path(trimmed).ok_or("that is not a file on Muse's computer")?;
    if let Ok(mut cache) = media_cache().lock() {
        if let Some(hit) = cache.get(id, &media) {
            return Ok(hit);
        }
    }
    let bytes: Arc<[u8]> = Arc::from(
        connected(app, id)
            .await
            .map_err(text)?
            .media(media.clone())
            .await
            .map_err(text)?,
    );
    let in_temp = existing(app, id)
        .and_then(|a| a.change(|t| t.view.session.as_ref().is_some_and(|s| t.temp.contains(s))))
        .unwrap_or(false);
    if !in_temp {
        if let Ok(mut cache) = media_cache().lock() {
            cache.put(id, media, Arc::clone(&bytes));
        }
    }
    Ok(bytes)
}

/// A file's bytes, for showing an image or playing audio in the page.
#[tauri::command]
pub(crate) async fn chat_file(
    app: AppHandle,
    webview: tauri::Webview,
    path: String,
) -> std::result::Result<tauri::ipc::Response, String> {
    let bytes = fetch(&app, &own(&webview)?, &path).await?;
    Ok(tauri::ipc::Response::new(bytes.to_vec()))
}

/// A file in pieces, as they arrive. Returns how many there were: the last
/// ones can reach the page after this answer does.
#[tauri::command]
pub(crate) async fn chat_file_stream(
    app: AppHandle,
    webview: tauri::Webview,
    path: String,
    on_piece: tauri::ipc::Channel<tauri::ipc::Response>,
) -> std::result::Result<usize, String> {
    let media = chat::media_path(&path).ok_or("that is not a file on Muse's computer")?;
    let gateway = connected(&app, &own(&webview)?).await.map_err(text)?;
    let mut sent = 0;
    gateway
        .media_stream(media, |bytes| {
            sent += 1;
            on_piece.send(tauri::ipc::Response::new(bytes)).map_err(|e| Error::failed("media.raw", e))
        })
        .await
        .map_err(text)?;
    Ok(sent)
}

/// A name that is safe to create, chosen by Muse.
fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    // Keep the extension when a name is very long.
    let count = clean.chars().count();
    let clean: String = clean.chars().skip(count.saturating_sub(120)).collect();
    if clean.is_empty() { "file".into() } else { clean }
}

/// Create a new file without replacing anything already there.
fn create_new(folder: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(folder)?;
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    for n in 1..1000 {
        let candidate = if n == 1 { folder.join(name) } else { folder.join(format!("{stem} ({n}){extension}")) };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many files with that name"))
}

/// Save a file to Downloads and show it there. It is never opened or run.
#[tauri::command]
pub(crate) async fn chat_save(
    app: AppHandle,
    webview: tauri::Webview,
    path: String,
) -> std::result::Result<String, String> {
    let bytes = fetch(&app, &own(&webview)?, &path).await?;
    let folder = app.path().download_dir().map_err(|e| e.to_string())?;
    let saved = create_new(&folder, &safe_name(&chat::file_name(&path)), &bytes).map_err(|e| e.to_string())?;
    let _ = tauri_plugin_opener::reveal_item_in_dir(&saved);
    Ok(saved.display().to_string())
}

/// Safe text artifact extensions that may be saved to Downloads.
fn safe_artifact_ext(ext: Option<&str>) -> &'static str {
    match ext.map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase()).as_deref() {
        Some("svg") => "svg",
        Some("csv") => "csv",
        Some("json") => "json",
        Some("md" | "markdown") => "md",
        Some("txt") => "txt",
        Some("mmd" | "mermaid") => "mmd",
        _ => "html",
    }
}

/// Save a page or artifact Muse sent in a reply (`artifact`, `page`, `svg`,
/// `mermaid`, or an export triggered inside an artifact) to Downloads. Never
/// opened from here: outside the app's sandbox scripts would run with no limits.
#[tauri::command]
pub(crate) fn chat_save_page(
    app: AppHandle,
    webview: tauri::Webview,
    name: String,
    html: String,
    ext: Option<String>,
) -> std::result::Result<String, String> {
    own(&webview)?;
    if html.len() > 8 * 1024 * 1024 {
        return Err("that artifact is too large to save".into());
    }
    let ext = safe_artifact_ext(ext.as_deref());
    let base = name.rsplit_once('.').map_or(name.as_str(), |(stem, suffix)| {
        if suffix.eq_ignore_ascii_case(ext) { stem } else { name.as_str() }
    });
    let stem: String = base.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(60).collect();
    let stem = if stem.trim().is_empty() { "artifact".to_string() } else { stem.trim().to_string() };
    let folder = app.path().download_dir().map_err(|e| e.to_string())?;
    let saved = create_new(&folder, &safe_name(&format!("{stem}.{ext}")), html.as_bytes()).map_err(|e| e.to_string())?;
    let _ = tauri_plugin_opener::reveal_item_in_dir(&saved);
    Ok(saved.display().to_string())
}

/// Kinds of file that open in another program without being able to run.
const OPENABLE: &[&str] = &[
    "pdf", "txt", "md", "csv", "tsv", "json", "log", "rtf", "epub", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "odt", "ods", "odp", "png", "jpg", "jpeg", "gif", "webp", "bmp", "mp3", "wav", "ogg", "flac", "m4a", "mp4", "webm",
    "mov", "mkv",
];

fn openable(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| OPENABLE.contains(&ext.to_ascii_lowercase().as_str()))
}

/// View a document in the computer's own program for it.
#[tauri::command]
pub(crate) async fn chat_open_file(app: AppHandle, webview: tauri::Webview, path: String) -> std::result::Result<(), String> {
    let id = own(&webview)?;
    let name = safe_name(&chat::file_name(&path));
    if !openable(&name) {
        return Err("This kind of file is only saved, never opened. Use Save.".into());
    }
    let bytes = fetch(&app, &id, &path).await?;
    let folder = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("opened");
    let file = create_new(&folder, &name, &bytes).map_err(|e| e.to_string())?;
    tauri_plugin_opener::open_path(&file, None::<&str>).map_err(|e| e.to_string())
}

/// The Muse's picture. The interface may ask for any account, a chat only
/// for its own.
#[tauri::command]
pub(crate) async fn muse_avatar(webview: tauri::Webview, account: Option<String>) -> std::result::Result<tauri::ipc::Response, String> {
    let id = match account {
        Some(account) if webview.label() == "main" => crate::sanitize_id(&account),
        _ => own(&webview)?,
    };
    let bytes = std::fs::read(avatar_file(&id)).map_err(|_| "no picture yet".to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The one recording there can be: session id, whose, and how to end it.
struct ActiveMic {
    session: u64,
    account: String,
    _stop: std::sync::mpsc::Sender<()>,
}

#[derive(Default)]
pub(crate) struct Mic(Mutex<Option<ActiveMic>>);

static NEXT_MIC_SESSION: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Clone)]
struct Heard {
    session: u64,
    text: String,
    done: bool,
    error: Option<String>,
}

#[derive(Serialize, Clone)]
struct MicPhase {
    session: u64,
    /// "connecting", "listening", "stopping" or "idle"
    phase: &'static str,
}

#[derive(Serialize, Clone)]
struct MicLevel {
    session: u64,
    level: f32,
    bands: [f32; super::dictation::METER_BANDS],
}

/// Close the microphone; the words still on their way arrive afterwards.
fn stop_mic(app: &AppHandle) -> Option<(u64, String)> {
    app.state::<Mic>()
        .0
        .lock()
        .ok()
        .and_then(|mut mic| mic.take().map(|m| (m.session, m.account)))
}

/// Close the microphone only if it still belongs to `session`.
fn stop_mic_if(app: &AppHandle, session: u64) {
    if let Ok(mut mic) = app.state::<Mic>().0.lock() {
        if mic.as_ref().is_some_and(|m| m.session == session) {
            mic.take();
        }
    }
}

fn is_mic_session(app: &AppHandle, session: u64) -> bool {
    app.state::<Mic>()
        .0
        .lock()
        .is_ok_and(|mic| mic.as_ref().is_some_and(|m| m.session == session))
}

pub(crate) fn stop_mic_for_call(app: &AppHandle) {
    if let Some((session, id)) = stop_mic(app) {
        let target = EventTarget::webview(crate::webview_label(&id));
        let _ = app.emit_to(target, "dictation://state", MicPhase { session, phase: "stopping" });
    }
}

/// The microphone never stays open for a chat that is not on screen.
pub(crate) fn mic_only_for(app: &AppHandle, on_screen: &[String]) {
    let hidden = app
        .state::<Mic>()
        .0
        .lock()
        .is_ok_and(|mic| mic.as_ref().is_some_and(|m| !on_screen.contains(&m.account)));
    if hidden {
        if let Some((session, id)) = stop_mic(app) {
            let target = EventTarget::webview(crate::webview_label(&id));
            let _ = app.emit_to(target, "dictation://state", MicPhase { session, phase: "stopping" });
        }
    }
}

/// Pre-warm the speech client & short-lived dictation token in the background
/// (triggered on mic hover/focus or chat open) so clicking mic starts fast.
#[tauri::command]
pub(crate) async fn dictate_warm(webview: tauri::Webview) -> std::result::Result<(), String> {
    let id = own(&webview)?;
    let Ok(jar) = login::load(&cookie_file(&id)) else { return Ok(()) };
    let cookies = login::header(&jar);
    tauri::async_runtime::spawn(async move {
        super::dictation::warm_token(&id, &cookies).await;
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn dictate_start(app: AppHandle, webview: tauri::Webview) -> std::result::Result<u64, String> {
    let id = own(&webview)?;
    let cookies = login::header(&login::load(&cookie_file(&id)).map_err(text)?);
    let (audio, pieces) = tokio::sync::mpsc::unbounded_channel();
    let (stop, stopped) = std::sync::mpsc::channel();
    let (ready, opened) = tokio::sync::oneshot::channel();
    let session = NEXT_MIC_SESSION.fetch_add(1, Ordering::Relaxed);
    // Replacing an earlier recording ends it cleanly.
    let replaced = {
        let state = app.state::<Mic>();
        let mut guard = state.0.lock().map_err(|e| e.to_string())?;
        guard.replace(ActiveMic { session, account: id.clone(), _stop: stop })
    };
    if let Some(old) = replaced {
        let old_target = EventTarget::webview(crate::webview_label(&old.account));
        let _ = app.emit_to(old_target, "dictation://state", MicPhase { session: old.session, phase: "stopping" });
    }
    let target = EventTarget::webview(crate::webview_label(&id));
    let _ = app.emit_to(target.clone(), "dictation://state", MicPhase { session, phase: "connecting" });

    let stats = std::sync::Arc::new(super::dictation::MicStats::default());
    let meter = std::sync::Arc::new(super::dictation::MicMeter::default());
    // Open the microphone and connect to the speech service in parallel so
    // startup is as fast as possible and never blocks the UI on either step.
    super::dictation::record(audio, stopped, ready, stats.clone(), meter.clone());

    let app_run = app.clone();
    tauri::async_runtime::spawn(async move {
        let emit_phase = |app: &AppHandle, target: &EventTarget, phase: &'static str| {
            let _ = app.emit_to(target.clone(), "dictation://state", MicPhase { session, phase });
        };

        // Stream live 16-band audio levels at ~30 fps while this session is active.
        let level_meter = meter.clone();
        let level_app = app_run.clone();
        let level_target = target.clone();
        let level_task = tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(33));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if !is_mic_session(&level_app, session) {
                    break;
                }
                if level_meter.is_live() {
                    let (level, bands) = level_meter.snapshot();
                    let _ = level_app.emit_to(level_target.clone(), "dictation://level", MicLevel { session, level, bands });
                }
            }
        });

        // CPAL is already queuing speech when play() succeeds. The first
        // words needn't wait for network authentication or a second click.
        let mut so_far = String::new();
        let result = {
            let transcribe = super::dictation::transcribe_live(Some(&id), &cookies, pieces, |words| {
                so_far = words.to_string();
                let _ = app_run.emit_to(
                    target.clone(), "dictation://text",
                    Heard { session, text: words.to_string(), done: false, error: None },
                );
            });
            tokio::pin!(transcribe);
            tokio::select! {
                biased;
                opened = tokio::time::timeout(Duration::from_secs(8), opened) => match opened {
                    Ok(Ok(Ok(()))) => {
                        if is_mic_session(&app_run, session) {
                            emit_phase(&app_run, &target, "listening");
                        }
                        transcribe.await
                    }
                    Ok(Ok(Err(error))) => Err(error),
                    Ok(Err(_)) => Err(Error::failed("dictation", "microphone initialization failed")),
                    Err(_) => Err(Error::failed("dictation", "microphone did not start")),
                },
                result = &mut transcribe => result,
            }
        };

        level_task.abort();
        stop_mic_if(&app_run, session);
        crate::debug::event("dictation", &format!("finished: {} chars, {}", so_far.len(), stats.summary()));
        match result {
            Ok(words) => {
                // Nothing heard: say why instead of silently doing nothing.
                let error = if words.trim().is_empty() { stats.verdict() } else { None };
                let _ = app_run.emit_to(target.clone(), "dictation://text", Heard { session, text: words, done: true, error });
            }
            Err(error) => {
                crate::debug::error(&format!("Muse dictation failed: {error}"));
                let _ = app_run.emit_to(
                    target.clone(),
                    "dictation://text",
                    Heard { session, text: so_far, done: true, error: Some(error.to_string()) },
                );
            }
        }
        emit_phase(&app_run, &target, "idle");
    });
    Ok(session)
}

#[tauri::command]
pub(crate) async fn dictate_stop(app: AppHandle, webview: tauri::Webview, session: u64) -> std::result::Result<(), String> {
    let id = own(&webview)?;
    {
        let state = app.state::<Mic>();
        let mut mic = state.0.lock().map_err(|e| e.to_string())?;
        if !mic.as_ref().is_some_and(|m| m.session == session && m.account == id) {
            return Ok(());
        }
        mic.take();
    }
    let target = EventTarget::webview(crate::webview_label(&id));
    let _ = app.emit_to(target, "dictation://state", MicPhase { session, phase: "stopping" });
    Ok(())
}

/// A link in the chat opens as a tab under this Muse.
#[tauri::command]
pub(crate) async fn chat_open(app: AppHandle, webview: tauri::Webview, url: String) -> std::result::Result<(), String> {
    let id = own(&webview)?;
    let url = chat::web_link(&url).ok_or("only web links can be opened")?;
    let url = crate::pages::web_url(&url).map_err(|_| "not a web address".to_string())?;
    let tab = crate::pages::open(&app, &id, url, None, true, None)?;
    crate::notify::select(&app, &tab);
    Ok(())
}

// ---- Commands for the app's own interface. ----

#[derive(Serialize)]
pub(crate) struct Status {
    /// Another account showing this same Muse.
    same_as: Option<String>,
    id: String,
    signed_in: bool,
    source: Option<String>,
    sources: Vec<login::Source>,
}

#[tauri::command]
pub(crate) async fn light_status(app: AppHandle, accounts: Vec<String>) -> std::result::Result<Vec<Status>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        accounts
            .iter()
            .map(|id| {
                let id = crate::sanitize_id(id);
                let signed = signed_in(&id);
                let vm = saved(&id).vm;
                let same_as = accounts
                    .iter()
                    .map(|other| crate::sanitize_id(other))
                    .find(|other| *other != id && signed && signed_in(other) && !vm.is_empty() && saved(other).vm == vm)
                    .map(|other| crate::account_label(&app, &other));
                Status {
                    same_as,
                    signed_in: signed,
                    source: signed.then(|| saved(&id).source_label),
                    sources: login::sources(&app_jar(&app, &id)),
                    id,
                }
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// How much of its plan this account has used.
#[tauri::command]
pub(crate) async fn muse_usage(account: String) -> std::result::Result<super::usage::Usage, String> {
    let id = crate::sanitize_id(&account);
    let jar = login::load(&cookie_file(&id)).map_err(|_| "Sign this account in first.".to_string())?;
    let mut usage = super::usage::read(&login::header(&jar)).await.map_err(text)?;
    usage.history = usage.main.percent.and_then(|p| super::usage::record_today(&id, p));
    Ok(usage)
}

/// Curated Muse memory bootstrap status for one or more accounts.
#[tauri::command]
pub(crate) fn muse_memory_status(
    app: AppHandle,
    webview: tauri::Webview,
    accounts: Vec<String>,
) -> std::result::Result<Vec<MemoryStatus>, String> {
    if webview.label() == "main" {
        return Ok(accounts.iter().map(|id| memory_status_of(&app, id)).collect());
    }
    let id = own(&webview)?;
    Ok(vec![memory_status_of(&app, &id)])
}

/// Manually trigger (or re-run) the curated Muse memory bootstrap for an account.
#[tauri::command]
pub(crate) async fn muse_memory_sync(
    app: AppHandle,
    webview: tauri::Webview,
    account: String,
    force: Option<bool>,
) -> std::result::Result<MemoryStatus, String> {
    let id = if webview.label() == "main" {
        crate::sanitize_id(&account)
    } else {
        let mine = own(&webview)?;
        if !account.trim().is_empty() && crate::sanitize_id(&account) != mine {
            return Err("only the account's own chat may sync its memory".into());
        }
        mine
    };
    let acct = self::account(&app, &id).map_err(text)?;
    sync_memory_now(&app, &acct, force.unwrap_or(true)).await
}

/// Clear stored Muse memory sync status for an account so the next prompt auto-syncs again.
#[tauri::command]
pub(crate) fn muse_memory_reset(app: AppHandle, account: String) -> std::result::Result<MemoryStatus, String> {
    let id = crate::sanitize_id(&account);
    if let Some(acct) = existing(&app, &id) {
        let _guard = acct
            .memory_sync_lock
            .try_lock()
            .map_err(|_| "Memory sync is currently in progress for this account.".to_string())?;
        acct.change(|t| {
            t.memory.memory_sync = apptools::MemorySync::default();
        });
        acct.persist();
        emit_memory_changed(&app);
        acct.publish(&app);
        return Ok(account_memory_status(&acct));
    }
    let mut mem: Memory = kept(&id, "app.json");
    mem.memory_sync = apptools::MemorySync::default();
    keep(&id, "app.json", &mem);
    emit_memory_changed(&app);
    Ok(memory_status_of(&app, &id))
}

/// Open the muse.ai sign-in window for an account.
#[tauri::command]
pub(crate) async fn sign_in_web(app: AppHandle, account: String) -> std::result::Result<(), String> {
    super::signin::open(&app, &crate::sanitize_id(&account)).await
}

/// The name of another account whose saved login opens Muse `vm`.
async fn using(app: &AppHandle, id: &str, vm: &str) -> Option<String> {
    for other in account_ids(app) {
        if other == id || !cookie_file(&other).is_file() {
            continue;
        }
        let mut theirs = saved(&other).vm;
        if theirs.is_empty() {
            // Signed in before this was recorded: ask.
            let jar = login::load(&cookie_file(&other)).ok()?;
            let client = super::auth::client().ok()?;
            theirs = super::auth::vm_id(&client, &login::header(&jar)).await.unwrap_or_default();
        }
        if theirs == vm {
            return Some(crate::account_label(app, &other));
        }
    }
    None
}

// ---- Quick ask (quick.rs): one question from anywhere, to a Muse's open
// chat, answered in the small window. ----

/// The signed-in Muses, for the quick-ask picker: id, account name, Muse
/// name and whether it is busy right now.
pub(crate) fn quick_accounts(app: &AppHandle) -> Vec<Value> {
    let mut ids = account_ids(app);
    ids.sort_by_key(|id| crate::account_label(app, id).to_lowercase());
    ids.into_iter()
        .filter(|id| signed_in(id))
        .map(|id| {
            let (phase, _, activity, name) = status(app, &id);
            json!({
                "id": id,
                "label": crate::account_label(app, &id),
                "name": name,
                "phase": phase.as_str(),
                "activity": activity,
            })
        })
        .collect()
}

/// Send `text` to the account's open chat, exactly as typed in it (same
/// instructions, same approvals), and wait for the finished reply. Gives up
/// waiting after a few minutes; the reply still lands in the chat.
pub(crate) async fn quick_ask(app: &AppHandle, id: &str, text: &str) -> std::result::Result<Value, String> {
    if !signed_in(id) {
        return Err("that Muse is not signed in".into());
    }
    send_with(app, id, text, None, &[], &[]).await.map_err(self::text)?;
    let account = account(app, id).map_err(self::text)?;
    let (session, baseline) = account.change(|t| (t.view.session.clone(), t.baseline)).ok_or("the chat went away")?;
    let baseline = baseline.unwrap_or(i64::MAX);
    let end = Instant::now() + Duration::from_secs(300);
    let mut quiet_since: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let (replies, working) = account
            .change(|t| {
                let messages: &[Message] = if t.view.session == session {
                    &t.view.messages
                } else {
                    t.chats.get(&session).map(|c| c.messages.as_slice()).unwrap_or(&[])
                };
                let replies: Vec<String> = messages.iter().filter(|m| chat::is_reply(m, baseline)).map(|m| m.text.clone()).collect();
                (replies, chat_working(t, &session, Instant::now()))
            })
            .unwrap_or_default();
        // Finished: a reply, and Muse no longer working (a reply in parts
        // gets a moment to land).
        if !replies.is_empty() && !working {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(1500) {
                return Ok(json!({"answer": replies.join("\n\n"), "done": true, "session": session}));
            }
        } else {
            quiet_since = None;
        }
        if Instant::now() > end {
            return Ok(json!({"answer": replies.join("\n\n"), "done": false, "session": session}));
        }
    }
}

/// What the Muse is doing now, for the quick window while it waits.
pub(crate) fn quick_status(app: &AppHandle, id: &str) -> Value {
    let (phase, _, activity, name) = status(app, id);
    json!({"phase": phase.as_str(), "activity": activity, "name": name})
}

// ---- Top-of-screen Wayland pill (pill.rs) ----

/// Build an exact, redacted single-line pill status label from the newest
/// running tool entry in `log` for `session` (if it carries a concrete command
/// or action detail). Prevents vague labels like "Running shell commands" from
/// hiding the exact command.
fn active_tool_pill_label(log: &[Activity], session: &Option<String>) -> Option<String> {
    let entry = log
        .iter()
        .rev()
        .find(|a| a.state == "running" && &a.session == session && !a.detail.trim().is_empty())?;
    let first_line = entry
        .detail
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let redacted = crate::debug::redact(first_line);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let short_detail = match collapsed.char_indices().nth(96) {
        Some((at, _)) => format!("{}…", collapsed[..at].trim_end()),
        None => collapsed,
    };
    let name_lc = entry.name.to_ascii_lowercase();
    let title_lc = entry.title.to_ascii_lowercase();
    let is_shell = name_lc.contains("shell")
        || name_lc.contains("bash")
        || name_lc.contains("exec")
        || name_lc.contains("command")
        || title_lc.contains("shell")
        || title_lc.contains("command");
    if is_shell {
        Some(format!("Running: {short_detail}"))
    } else if !entry.title.trim().is_empty() {
        Some(format!("{}: {short_detail}", entry.title.trim()))
    } else {
        Some(short_detail)
    }
}

/// Concise title for a dedicated pill chat session (`"Pill · <short topic>"`).
pub(crate) fn pill_session_title(first_prompt: &str) -> String {
    let clean = first_prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return "Pill · Voice session".into();
    }
    let topic = match clean.char_indices().nth(40) {
        Some((at, _)) => {
            let cut = &clean[..at];
            let trimmed = cut.rfind(' ').filter(|p| *p >= at / 2).map_or(cut, |p| &cut[..p]);
            format!("{}…", trimmed.trim_end_matches([' ', ',', ';', ':', '-', '.']))
        }
        None => clean,
    };
    format!("Pill · {topic}")
}

/// Initialize a dedicated Work-mode pill session in `Track` without hijacking
/// the main window's currently displayed chat (`t.view.session`).
fn register_pill_session(track: &mut Track, session_id: String, title: String) {
    let sess = Some(session_id.clone());
    let key = apptools::key(Some(&session_id));
    track.memory.modes.insert(key.clone(), "work".to_string());
    track.memory.marks.entry(key.clone()).or_insert(0);
    // Inherit approval mode from the active chat (or main) so full-access
    // carries into the pill session (where destructive-only prompting applies).
    let inherited = track
        .approval_modes
        .get(&track.view.session)
        .copied()
        .filter(|m| *m != ApprovalMode::Ask)
        .or_else(|| track.approval_modes.get(&None).copied())
        .unwrap_or_default();
    track.approval_modes.entry(sess.clone()).or_insert(inherited);
    track.memory.approvals.entry(key).or_insert(inherited);
    if !title.is_empty() {
        track.titles.insert(sess.clone(), title);
    }
    if !track.open.contains(&sess) {
        track.open.push(sess.clone());
    }
    if track.view.session != sess {
        let state = track.chats.entry(sess).or_insert_with(ChatState::fresh);
        state.primed = true;
    } else {
        track.view.work_mode = true;
        track.view.approval_mode = track.approval_modes.get(&track.view.session).copied().unwrap_or_default();
    }
}

pub(crate) struct PillTurnPoll {
    pub(crate) final_replies: Vec<String>,
    pub(crate) working: bool,
    pub(crate) acting: bool,
    pub(crate) stopped: bool,
    pub(crate) status_label: Option<String>,
    pub(crate) has_pending_requests: bool,
    /// Newly completed assistant outputs `(seq, combined_text_and_requests)` with `seq > counted_seq`.
    pub(crate) new_assistant_outputs: Vec<(i64, String)>,
    /// IDs of Muse-side (`source == "muse"`) tool calls logged for this session.
    pub(crate) muse_tool_ids: Vec<String>,
}

/// Active signed-in account and list of `(id, display_label, busy)` for the pill.
pub(crate) fn pill_accounts(app: &AppHandle) -> (Option<String>, Vec<(String, String, bool)>) {
    let mut ids = account_ids(app);
    ids.sort_by_key(|id| crate::account_label(app, id).to_lowercase());
    let active = app
        .state::<crate::AppState>()
        .active_id
        .lock()
        .ok()
        .and_then(|a| a.clone())
        .filter(|id| signed_in(id));
    let items = ids
        .into_iter()
        .filter(|id| signed_in(id))
        .map(|id| {
            let (phase, _, _, name) = status(app, &id);
            let label = name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| crate::account_label(app, &id));
            (id, label, phase.active())
        })
        .collect();
    (active, items)
}

/// Send a pill prompt into its own dedicated Work-mode pill session (creating
/// one on the first utterance of a new pill session, or reusing
/// `existing_session` for follow-ups during the same awake session). Appends
/// only the minimal `[W]\n[P]` (or `[C]\n[P]` when app tools are disabled)
/// marker — zero instruction prose.
/// Returns `(session_id, baseline_seq, started_ms, full_sent_text)`.
pub(crate) async fn pill_send(
    app: &AppHandle,
    id: &str,
    text: &str,
    existing_session: Option<&str>,
) -> std::result::Result<(String, i64, i64, String), String> {
    if !signed_in(id) {
        return Err("That Muse is not signed in.".into());
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("nothing to send".into());
    }
    let account = account(app, id).map_err(self::text)?;
    let gateway = account.gateway(app).await.map_err(self::text)?;
    ensure_memory_synced_before_send(app, &account).await;

    let (session_id, title) = match existing_session.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sid) => (sid.to_string(), String::new()),
        None => {
            let sid = ops::new_session(&gateway).await.map_err(self::text)?;
            let title = pill_session_title(trimmed);
            let _ = ops::rename_session(&gateway, &sid, &title).await;
            (sid, title)
        }
    };

    account.change(|t| register_pill_session(t, session_id.clone(), title));

    let effective_work = crate::agents::settings(app).app_tools;
    let full = format!("{trimmed}\n\n{}", apptools::pill_marker(effective_work));
    let started_ms = ops::now_ms();
    let items = ops::items(&gateway, &full, &[]).await.map_err(self::text)?;
    let baseline = ops::send(&gateway, &saved(id).node_id, Some(&session_id), items, None)
        .await
        .map_err(self::text)?;

    account.change(|t| {
        let sess = Some(session_id.clone());
        let key = apptools::key(Some(&session_id));
        t.memory_dirty = false;
        t.stopped.remove(&key);
        // ops::send succeeded on the live gateway, so the account is online
        // (avoids Phase::Reconnecting masking working=true on cold pill launch).
        t.view.connection = "online";
        t.view.error = None;
        // Pill turns always apply destructive-only protection under Approve all.
        t.voice_turns.insert(sess.clone());
        if t.statuses.get(&key).is_some_and(|s| !s.busy) || !t.statuses.contains_key(&key) {
            t.statuses.insert(
                key.clone(),
                progress::Status {
                    busy: true,
                    text: "Thinking…".into(),
                    emoji: None,
                    at_ms: started_ms,
                    code: "working".into(),
                    session: sess.clone(),
                },
            );
        }
        t.working_since.entry(key).or_insert(started_ms);
        if t.view.session == sess {
            t.rounds = 0;
            t.baseline = Some(baseline);
            t.sent = Some(Instant::now());
            t.replied = None;
            t.view.work_mode = true;
            t.view.working = true;
        } else {
            let state = t.chats.entry(sess).or_insert_with(ChatState::fresh);
            state.primed = true;
            state.rounds = 0;
            state.baseline = Some(baseline);
            state.sent = Some(Instant::now());
            state.replied = None;
        }
    });
    account.persist();
    account.publish(app);
    crate::pill::sync_accounts(app);
    account.wake.notify_one();
    Ok((session_id, baseline, started_ms, full))
}

/// Switch `id`'s active chat view directly to a specific pill session (called
/// when the user clicks "Open in Muse" on the pill).
pub(crate) fn pill_open_session(app: &AppHandle, id: &str, session: Option<String>) {
    let Ok(account) = account(app, id) else { return };
    if let Some(sid) = session.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        go_to(app, &account, Some(sid));
    }
}

/// Clear the voice-turn flag once the pill turn has settled or stopped.
pub(crate) fn pill_clear_voice_turn(app: &AppHandle, id: &str, session: &Option<String>) {
    if let Some(account) = existing(app, id) {
        account.change(|t| {
            t.voice_turns.remove(session);
        });
    }
}

/// Inspect the progress of a turn started by `pill_send`.
pub(crate) fn pill_poll_turn(
    app: &AppHandle,
    id: &str,
    session: &Option<String>,
    baseline: i64,
    started_ms: i64,
    counted_seq: i64,
) -> Option<PillTurnPoll> {
    let account = existing(app, id)?;
    account.change(|t| {
        let now = Instant::now();
        let key = apptools::key(session.as_deref());
        let stopped = t.stopped.get(&key).is_some_and(|at| *at >= started_ms);
        let (messages, acting, newest): (&[Message], bool, i64) = if &t.view.session == session {
            (&t.view.messages, t.acting, t.newest)
        } else {
            t.chats
                .get(session)
                .map(|c| (c.messages.as_slice(), c.acting, c.newest))
                .unwrap_or((&[], false, 0))
        };
        let working = chat_working(t, session, now);
        let status_label = active_tool_pill_label(&t.log, session).or_else(|| {
            t.statuses
                .get(&key)
                .filter(|s| live_busy(t, &key, s))
                .map(|s| s.text.clone())
        });
        let mark = t.memory.marks.get(&key).copied();
        let (due_reqs, _) = apptools::due(mark, messages, newest, ops::now_ms());
        let has_pending_requests = !due_reqs.is_empty();

        // Collect all newly finished assistant outputs (both prose and tool-request JSON)
        // since `counted_seq` for accurate session token accounting.
        let new_assistant_outputs: Vec<(i64, String)> = messages
            .iter()
            .filter(|m| m.role == "assistant" && m.done && m.seq > counted_seq)
            .map(|m| {
                let mut combined = m.text.clone();
                for req in &m.requests {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(&req.to_string());
                }
                (m.seq, combined)
            })
            .collect();

        let muse_tool_ids: Vec<String> = t
            .log
            .iter()
            .filter(|a| a.source == "muse" && &a.session == session)
            .map(|a| a.id.clone())
            .collect();

        // Collect assistant replies from the final round after the last tool-result/user message.
        let after_baseline: Vec<&Message> = messages.iter().filter(|m| m.seq > baseline).collect();
        let last_user_pos = after_baseline.iter().rposition(|m| m.role == "user");
        let tail = match last_user_pos {
            Some(pos) => &after_baseline[pos + 1..],
            None => &after_baseline[..],
        };
        let mut final_replies: Vec<String> = tail
            .iter()
            .filter(|m| chat::is_reply(m, baseline) && m.requests.is_empty())
            .map(|m| m.text.clone())
            .collect();
        if final_replies.is_empty() {
            final_replies = after_baseline
                .iter()
                .filter(|m| chat::is_reply(m, baseline))
                .map(|m| m.text.clone())
                .collect();
        }
        PillTurnPoll {
            final_replies,
            working,
            acting,
            stopped,
            status_label,
            has_pending_requests,
            new_assistant_outputs,
            muse_tool_ids,
        }
    })
}

/// The accounts the app currently has.
fn account_ids(app: &AppHandle) -> Vec<String> {
    app.state::<crate::AppState>()
        .labels
        .lock()
        .map(|labels| labels.keys().cloned().collect())
        .unwrap_or_default()
}

/// Copy a login for this account, check it works, and use it.
#[tauri::command]
pub(crate) async fn light_sign_in(app: AppHandle, account: String, source: String) -> std::result::Result<(), String> {
    let id = crate::sanitize_id(&account);
    let jar_path = app_jar(&app, &id);
    let chosen = login::sources(&jar_path)
        .into_iter()
        .find(|s| s.id == source)
        .ok_or("that login is no longer there")?;
    let jar = login::read(&chosen, &jar_path).map_err(text)?;
    adopt(&app, &id, jar, &chosen.id, &chosen.label).await
}

/// Make `jar` the account's login, once it has proved to work.
pub(crate) async fn adopt(
    app: &AppHandle,
    id: &str,
    jar: Vec<login::Cookie>,
    source: &str,
    label: &str,
) -> std::result::Result<(), String> {
    // Prove it before changing anything.
    let vm = Gateway::connect(&login::header(&jar)).await.map_err(text)?.vm;
    if let Some(other) = using(app, id, &vm).await {
        return Err(format!("That is the same Muse as {other}. Sign in as a different one."));
    }
    stop(app, id);
    // A different Muse brings its own picture and needs a fresh memory bootstrap.
    if saved(id).vm != vm {
        let _ = std::fs::remove_file(avatar_file(id));
        let mut memory: Memory = kept(id, "app.json");
        memory.memory_sync = apptools::MemorySync::default();
        memory.context.clear();
        keep(id, "app.json", &memory);
    }
    login::save(&cookie_file(id), &jar).map_err(text)?;
    let mut next = saved(id);
    next.source = source.to_string();
    next.source_label = label.to_string();
    next.vm = vm;
    if next.node_id.is_empty() {
        next.node_id = super::conn::request_id()[..16].to_string();
    }
    store(id, &next).map_err(text)?;
    account(app, id).map_err(text)?;
    login_changed(app, id);
    Ok(())
}

/// Tell the chat page to start over and the interface to look again.
fn login_changed(app: &AppHandle, id: &str) {
    let _ = app.emit_to(EventTarget::webview(crate::webview_label(id)), "chat://signin", Value::Null);
    let _ = app.emit_to(EventTarget::webview("main"), "login://changed", Value::Null);
    emit_memory_changed(app);
    crate::tabs::changed(app);
    crate::pill::sync_accounts(app);
}

pub(crate) fn sign_in_failed(app: &AppHandle, id: &str, error: &str) {
    let _ = app.emit_to(EventTarget::webview(crate::webview_label(id)), "chat://signin", json!(error));
}

#[tauri::command]
pub(crate) async fn light_sign_out(app: AppHandle, account: String) -> std::result::Result<(), String> {
    let id = crate::sanitize_id(&account);
    super::call::stop_if(&app, Some(&id));
    stop(&app, &id);
    match std::fs::remove_file(cookie_file(&id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    let _ = std::fs::remove_file(avatar_file(&id));
    login_changed(&app, &id);
    Ok(())
}

/// Call any gateway method by name: the escape hatch for what has no button.
#[tauri::command]
pub(crate) async fn gateway_raw(
    app: AppHandle,
    account: String,
    method: String,
    params: Option<Value>,
) -> std::result::Result<Value, String> {
    let gateway = connected(&app, &crate::sanitize_id(&account)).await.map_err(text)?;
    let route = routes::find(&method).map_err(text)?;
    let body = gateway.bytes(route, &params.unwrap_or(Value::Null), None).await.map_err(text)?;
    Ok(serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned())))
}

#[tauri::command]
pub(crate) async fn muse_skills(app: AppHandle, account: String) -> std::result::Result<Vec<String>, String> {
    let gateway = connected(&app, &crate::sanitize_id(&account)).await.map_err(text)?;
    ops::installed_skills(&gateway).await.map_err(text)
}

/// Copy a skill from the library onto the Muse computer.
#[tauri::command]
pub(crate) async fn muse_skill_add(app: AppHandle, account: String, name: String) -> std::result::Result<String, String> {
    let (folder, files) = crate::agents::skill_package(&app, &name)?;
    let id = crate::sanitize_id(&account);
    let gateway = connected(&app, &id).await.map_err(text)?;
    let path = ops::install_skill(&gateway, &folder, &files).await.map_err(text)?;
    crate::agents::set_skill_enabled(app.clone(), id, name, true)?;
    context_changed(&app);
    Ok(path)
}

#[tauri::command]
pub(crate) async fn muse_skill_remove(app: AppHandle, account: String, name: String) -> std::result::Result<(), String> {
    let (folder, _) = crate::agents::skill_package(&app, &name)?;
    let id = crate::sanitize_id(&account);
    let gateway = connected(&app, &id).await.map_err(text)?;
    ops::remove_skill(&gateway, &folder).await.map_err(text)?;
    crate::agents::set_skill_enabled(app.clone(), id, name, false)?;
    context_changed(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(seq: i64, role: &'static str, done: bool) -> Message {
        Message { seq, role, done, text: "x".into(), at_ms: ops::now_ms(), ..Message::default() }
    }

    #[test]
    fn a_finished_message_does_not_finish_other_active_jobs() {
        use progress::Phase;
        let mut track = Track::default();
        track.view.connection = "online";
        let report = |seq, id, state: &str| {
            let mut row = message(seq, "assistant", true);
            row.task_updates.push(chat::TaskUpdate {
                id, title: "Test".into(), state: state.into(), note: String::new(), progress: None,
            });
            row
        };
        track.view.messages = vec![report(1, 1, "working"), report(2, 2, "done")];
        let now = Instant::now();
        assert_eq!(account_status(&mut track, now).0, Phase::Working);
        track.view.messages.push(report(3, 1, "blocked"));
        assert_eq!(account_status(&mut track, now).0, Phase::WaitingInput);
        track.view.messages.push(report(4, 1, "done"));
        assert_eq!(account_status(&mut track, now).0, Phase::Idle);
        track.view.messages.push(report(5, 2, "working"));
        track.task_cutoff.insert(apptools::key(None), ops::now_ms());
        assert_eq!(account_status(&mut track, now).0, Phase::Idle);
        assert_eq!(reported_phase(&track.view.messages, ops::now_ms() + STATUS_MS), Phase::Idle);
    }

    #[test]
    fn streaming_skips_only_the_completed_prefix() {
        let mut view = View::default();
        let mut first = message(1, "user", true);
        first.id = "one".into();
        view.messages = vec![first, message(2, "assistant", false), message(3, "user", true), message(4, "assistant", false)];
        let frame = view.clone().stream_frame();
        assert_eq!(frame.prefix, Some((1, 1, "one".into())));
        assert_eq!(frame.messages, view.messages[1..]);
        view.messages[0].done = false;
        assert_eq!(view.stream_frame().prefix, None);
    }

    #[test]
    fn approve_all_only_applies_to_the_requesting_chat() {
        let mut track = Track { main_session_id: Some("main-id".into()), ..Track::default() };
        track.approval_modes.insert(None, ApprovalMode::Routine);
        track.approval_modes.insert(Some("selected".into()), ApprovalMode::All);
        switch(&mut track, Some("selected".into()));
        assert_eq!(track.view.approval_mode, ApprovalMode::All);
        switch(&mut track, Some("other".into()));
        assert_eq!(track.view.approval_mode, ApprovalMode::Ask);
        let reply = json!({"pending_approvals": [
            {"approval_id": "selected", "session_scope_id": "selected"},
            {"approval_id": "main", "session_id": "main-id"},
            {"approval_id": "other", "session_id": "other"},
            {"approval_id": "unknown"},
        ]});
        let modes: Vec<_> = chat::approvals(&reply, 0).iter().map(|a| approval_mode_for(&track, a)).collect();
        assert_eq!(modes, [ApprovalMode::All, ApprovalMode::Routine, ApprovalMode::Ask, ApprovalMode::Ask]);
        // A question with no session follows the open chat's preset.
        switch(&mut track, Some("selected".into()));
        let modes: Vec<_> = chat::approvals(&reply, 0).iter().map(|a| approval_mode_for(&track, a)).collect();
        assert_eq!(modes, [ApprovalMode::All, ApprovalMode::Routine, ApprovalMode::Ask, ApprovalMode::All]);
    }

    #[test]
    fn relay_browser_owner_follows_background_work_and_rejects_ambiguity() {
        let mut track = Track { limit: PAGE_SIZE, open: vec![None], ..Track::default() };
        assert_eq!(relay_owner(&track), Some(None));
        switch(&mut track, Some("side".into()));
        assert_eq!(relay_owner(&track), Some(Some("side".into())));
        track.sent = Some(Instant::now());
        switch(&mut track, None);
        assert_eq!(relay_owner(&track), Some(Some("side".into())));
        track.sent = Some(Instant::now());
        assert_eq!(relay_owner(&track), None);
    }

    #[test]
    fn approve_all_covers_threads_its_chat_started() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.approval_modes.insert(None, ApprovalMode::All);
        // The main chat is working; Muse's GitHub step runs in a thread the
        // app has never seen, and the main chat's id is not known yet.
        track.sent = Some(Instant::now());
        let reply = json!({"pending_approvals": [
            {"approval_id": "gh", "session_id": "thread-123",
             "display": {"permission_question": {"text": "Allow {assistant} to perform this action on your GitHub account?"}},
             "decision_options": [{"kind": "approve"}, {"kind": "deny"}]},
        ]});
        let waiting = chat::approvals(&reply, 0);
        assert_eq!(approval_mode_for(&track, &waiting[0]), ApprovalMode::All);
        assert_eq!(waiting[0].allow_option().unwrap().kind, "approve");
        // Two chats working with different presets: the strictest wins.
        switch(&mut track, Some("side".into()));
        track.sent = Some(Instant::now());
        assert_eq!(approval_mode_for(&track, &waiting[0]), ApprovalMode::Ask);
    }

    #[test]
    fn voice_turn_caps_approve_all_for_gateway_and_relay_approvals() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.approval_modes.insert(None, ApprovalMode::All);
        track.view.approval_mode = ApprovalMode::All;
        track.sent = Some(Instant::now());
        let reply = json!({"pending_approvals": [
            {"approval_id": "a1", "decision_options": [{"kind": "approve"}, {"kind": "deny"}]},
            {"approval_id": "a2", "session_id": "subagent-1", "decision_options": [{"kind": "approve"}, {"kind": "deny"}]},
        ]});
        let waiting = chat::approvals(&reply, 0);
        // Without voice turn, Approve all holds.
        assert_eq!(mode_of_work(&track), ApprovalMode::All);
        assert_eq!(approval_mode_for(&track, &waiting[0]), ApprovalMode::All);
        assert_eq!(approval_mode_for(&track, &waiting[1]), ApprovalMode::All);
        // During a voice/pill turn, Approve all is capped to NonDestructive
        // (auto-allows safe actions while still prompting on destructive ones).
        track.voice_turns.insert(None);
        assert_eq!(mode_of_work(&track), ApprovalMode::NonDestructive);
        assert_eq!(approval_mode_for(&track, &waiting[0]), ApprovalMode::NonDestructive);
        assert_eq!(approval_mode_for(&track, &waiting[1]), ApprovalMode::NonDestructive);
    }

    #[test]
    fn dedicated_pill_session_is_work_mode_without_hijacking_view() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.open = vec![None];
        track.view.session = None;
        track.view.work_mode = false;
        track.memory.modes.insert("main".into(), "chat".into());
        track.approval_modes.insert(None, ApprovalMode::All);

        register_pill_session(&mut track, "pill-sess-1".into(), pill_session_title("check git status and run tests"));
        // Main window stays on main chat, not hijacked.
        assert_eq!(track.view.session, None);
        assert!(track.open.contains(&Some("pill-sess-1".into())));
        // Pill session is explicitly Work mode and inherits Approve all.
        assert!(apptools::work_mode(&track.memory, "pill-sess-1"));
        assert_eq!(track.approval_modes.get(&Some("pill-sess-1".into())), Some(&ApprovalMode::All));
        assert_eq!(track.titles.get(&Some("pill-sess-1".into())).map(String::as_str), Some("Pill · check git status and run tests"));
        // Background pill session being active makes work_mode_of true even while main is Chat mode.
        track.chats.get_mut(&Some("pill-sess-1".into())).unwrap().sent = Some(Instant::now());
        assert!(work_mode_of(&track));
        // A concurrent Chat turn cannot inherit the background session's access.
        track.sent = Some(Instant::now());
        assert!(!work_mode_of(&track));
        // Exact running tool label overrides vague server status.
        track.log.push(Activity {
            id: "t1".into(),
            session: Some("pill-sess-1".into()),
            source: "muse".into(),
            name: "bash".into(),
            title: "Running shell commands".into(),
            detail: "cargo test --lib".into(),
            state: "running".into(),
            ..Activity::default()
        });
        assert_eq!(
            active_tool_pill_label(&track.log, &Some("pill-sess-1".into())).as_deref(),
            Some("Running: cargo test --lib")
        );
    }

    #[test]
    fn delete_session_preserves_active_view_for_background_and_switches_to_main_for_active() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.open = vec![None, Some("bg-chat".into()), Some("active-chat".into())];
        track.view.session = Some("active-chat".into());
        track.chats.insert(Some("bg-chat".into()), ChatState::fresh());
        track.titles.insert(Some("bg-chat".into()), "Pill · quick check".into());
        track.titles.insert(Some("active-chat".into()), "Work chat".into());
        track.memory.modes.insert("bg-chat".into(), "work".into());
        track.memory.marks.insert("bg-chat".into(), 5);
        track.memory.approvals.insert("bg-chat".into(), ApprovalMode::All);
        track.approval_modes.insert(Some("bg-chat".into()), ApprovalMode::All);
        track.voice_turns.insert(Some("bg-chat".into()));

        // Deleting a non-active background chat does NOT change track.view.session.
        assert!(!remove_deleted_session(&mut track, "bg-chat"));
        assert_eq!(track.view.session.as_deref(), Some("active-chat"));
        assert!(!track.open.contains(&Some("bg-chat".into())));
        assert!(!track.chats.contains_key(&Some("bg-chat".into())));
        assert!(!track.titles.contains_key(&Some("bg-chat".into())));
        assert!(!track.memory.modes.contains_key("bg-chat"));
        assert!(!track.memory.marks.contains_key("bg-chat"));
        assert!(!track.memory.approvals.contains_key("bg-chat"));
        assert!(!track.voice_turns.contains(&Some("bg-chat".into())));

        // Deleting the currently open chat switches cleanly to main without re-stashing it.
        assert!(remove_deleted_session(&mut track, "active-chat"));
        assert_eq!(track.view.session, None);
        assert!(!track.open.contains(&Some("active-chat".into())));
        assert!(!track.chats.contains_key(&Some("active-chat".into())));
        assert!(track.open.contains(&None));
    }

    #[test]
    fn switching_into_working_background_pill_chat_preserves_working_status_and_tools() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.open = vec![None];
        track.view.session = None;
        track.view.connection = "online";

        // Start a background pill session while main is on screen.
        register_pill_session(&mut track, "pill-live-1".into(), "Pill · run tests".into());
        let sess = Some("pill-live-1".to_string());
        let key = apptools::key(sess.as_deref());
        let now_ms = ops::now_ms();
        track.statuses.insert(
            key.clone(),
            progress::Status {
                busy: true,
                text: "Thinking…".into(),
                emoji: None,
                at_ms: now_ms,
                code: "working".into(),
                session: sess.clone(),
            },
        );
        track.working_since.insert(key.clone(), now_ms);
        {
            let st = track.chats.get_mut(&sess).unwrap();
            st.baseline = Some(0);
            st.sent = Some(Instant::now());
            st.replied = None;
        }

        // Background pill chat reports working at account level and in tab strip.
        let now = Instant::now();
        assert!(chat_working(&track, &sess, now));
        let (acct_phase, acct_since, acct_activity, _) = account_status(&mut track, now);
        assert_eq!(acct_phase, progress::Phase::Working);
        assert!(acct_since.is_some());
        assert_eq!(acct_activity.as_deref(), Some("Thinking…"));

        // Intermediate assistant reply carrying a ```muse-app request must NOT mark replied.
        let mut tool_msg = message(1, "assistant", true);
        tool_msg.text = "Running tests now.".into();
        tool_msg.requests = vec![json!({"tool": "run_command", "command": "cargo test --lib"})];
        {
            let st = track.chats.get_mut(&sess).unwrap();
            absorb_state(st, vec![tool_msg], 1, now);
            assert!(st.replied.is_none(), "intermediate tool request must not mark replied");
        }
        assert!(chat_working(&track, &sess, now));

        // Running local app tool keeps tool_live true and updates exact activity.
        track.log.push(Activity {
            id: "app-1".into(),
            session: sess.clone(),
            at_ms: now_ms,
            source: "app".into(),
            name: "run_command".into(),
            title: "Run command".into(),
            detail: "cargo test --lib".into(),
            state: "running".into(),
            ..Activity::default()
        });
        assert!(tool_live(&track, track.log.last().unwrap()));
        let (_, _, acct_activity_tool, _) = account_status(&mut track, now);
        assert_eq!(acct_activity_tool.as_deref(), Some("Running: cargo test --lib"));

        // Switching into the background pill chat mid-turn preserves working phase & since.
        switch(&mut track, sess.clone());
        assert_eq!(track.view.session, sess);
        assert!(is_working(&track, now));
        let (phase, since) = phase_of(&mut track, &sess, now);
        assert_eq!(phase, progress::Phase::Working);
        assert!(since.is_some());
    }

    #[test]
    fn stop_clears_status_at_once() {
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        let now = Instant::now();
        track.view.messages = vec![message(1, "user", true), message(2, "assistant", false)];
        track.statuses.insert(
            apptools::key(None),
            progress::Status { busy: true, text: "Working".into(), emoji: None, at_ms: ops::now_ms(), code: "working".into(), session: None },
        );
        assert!(is_working(&track, now));
        track.statuses.remove(&apptools::key(None));
        track.stopped.insert(apptools::key(None), ops::now_ms());
        // The cut-off draft and a late busy status from the wind-down are not work.
        track.statuses.insert(
            apptools::key(None),
            progress::Status { busy: true, text: "Working".into(), emoji: None, at_ms: ops::now_ms(), code: "working".into(), session: None },
        );
        assert!(!is_working(&track, now));
    }

    #[test]
    fn working_waits_for_a_reply_past_five_minutes() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.baseline = Some(1);
        track.sent = Some(start);
        assert!(is_working(&track, start + Duration::from_secs(301)), "no reply yet: still working");
    }

    #[test]
    fn working_survives_a_long_quiet_subagent_run() {
        // Busy status from 30 minutes ago, no idle event since: still
        // working. The old 10-minute expiry hid the indicator mid-run.
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "Waiting for subagents".into(),
                emoji: None,
                at_ms: ops::now_ms() - 30 * 60 * 1000,
                code: "working".into(),
                session: None,
            },
        );
        assert!(is_working(&track, start));
        // Idle replaces busy: real completion clears it.
        track.statuses.get_mut(&apptools::key(None)).unwrap().busy = false;
        assert!(!is_working(&track, start));
    }

    #[test]
    fn working_while_a_muse_tool_runs() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        assert!(!is_working(&track, start));
        track.log.push(Activity {
            source: "muse".into(),
            state: "running".into(),
            session: None,
            ..Activity::default()
        });
        assert!(is_working(&track, start), "a tool started but not done is work");
        track.log[0].state = "done".into();
        assert!(!is_working(&track, start), "a finished tool is not work");
    }

    #[test]
    fn working_lasts_from_send_until_the_reply_settles() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        assert!(absorb(&mut track, vec![message(1, "assistant", true)], 1, start).is_empty(), "old is not news");
        assert!(!is_working(&track, start));
        track.baseline = Some(1);
        track.sent = Some(start);
        assert!(is_working(&track, start));
        let draft = vec![message(2, "user", true), message(3, "assistant", false)];
        let fresh = absorb(&mut track, draft, 3, start);
        assert_eq!(fresh.iter().map(|m| m.seq).collect::<Vec<_>>(), [2]);
        let done = vec![message(2, "user", true), message(3, "assistant", true)];
        let fresh = absorb(&mut track, done, 3, start);
        assert_eq!(fresh.iter().map(|m| m.seq).collect::<Vec<_>>(), [3], "a finished draft is news");
        assert!(is_working(&track, start));
        assert!(!is_working(&track, start + SETTLE));
    }

    #[test]
    fn switching_keeps_every_open_chat() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, open: vec![None], ..Track::default() };
        absorb(&mut track, vec![message(1, "assistant", true)], 1, start);
        track.baseline = Some(1);
        track.sent = Some(start);
        // Leave the main chat mid-answer for a side chat, then come back.
        switch(&mut track, Some("side".into()));
        assert_eq!(track.open, [None, Some("side".to_string())]);
        assert!(track.view.messages.is_empty(), "a new chat starts empty");
        assert!(chat_working(&track, &None, start), "the chat left behind is still working");
        assert!(any_working(&track, start));
        absorb(&mut track, vec![message(5, "user", true)], 5, start);
        switch(&mut track, None);
        assert_eq!(track.view.messages.len(), 1, "main chat came back as it was left");
        assert!(track.primed && track.sent.is_some(), "its wait for a reply survived the switch");
        switch(&mut track, Some("side".into()));
        assert_eq!(track.view.messages[0].seq, 5, "the side chat kept its messages too");
        assert_eq!(track.open.len(), 2, "switching back opens nothing twice");
        switch(&mut track, Some("side".into()));
        assert_eq!(track.view.messages.len(), 1, "switching to the open chat changes nothing");
    }

    #[test]
    fn closing_a_tab_keeps_the_rest_open() {
        let mut track = Track::default();
        switch(&mut track, Some("a".into()));
        switch(&mut track, Some("b".into()));
        close(&mut track, &Some("a".into()));
        assert_eq!(track.open, vec![None, Some("b".into())]);
        assert_eq!(track.view.session.as_deref(), Some("b"), "closing a background tab does not move the view");
        close(&mut track, &Some("b".into()));
        assert_eq!(track.open, vec![None]);
        assert_eq!(track.view.session, None, "closing the shown tab shows the next open chat");
        close(&mut track, &None);
        assert_eq!(track.open, vec![None], "the last open chat stays");
    }

    #[test]
    fn desk_previews_are_bounded_private_and_do_not_mark_chats_read() {
        let side = Some("side".to_string());
        let temp = Some("private".to_string());
        let mut track = Track { open: vec![None, side.clone(), temp.clone()], ..Track::default() };
        track.temp.insert("private".into());
        track.titles.insert(temp, "Secret".into());
        track.titles.insert(Some("closed".into()), "Closed chat".into());
        let mut chat = ChatState::default();
        chat.unread = true;
        let mut reply = message(1, "assistant", true);
        reply.text = "é".repeat(1300);
        chat.messages = vec![reply, message(2, "user", true)];
        track.chats.insert(side.clone(), chat);
        let board = desk_rows(&mut track, true);
        assert_eq!(board.len(), 2);
        assert_eq!(board[1]["reply"].as_str().unwrap().chars().count(), 1201);
        assert!(track.chats[&side].unread);
        assert!(track.view.session.is_none());
        let palette = desk_rows(&mut track, false);
        assert_eq!(palette.len(), 3);
        assert!(palette.iter().all(|row| row.get("reply").is_none() && row["title"] != "Secret"));
    }

    #[test]
    fn background_chat_unread_and_tabs() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, open: vec![None], ..Track::default() };
        switch(&mut track, Some("side".into()));
        switch(&mut track, None);
        // The side chat answers while the main chat is on screen.
        let state = track.chats.get_mut(&Some("side".to_string())).unwrap();
        assert!(absorb_state(state, vec![message(1, "assistant", true)], 1, start).is_empty(), "old is not news");
        let fresh = absorb_state(state, vec![message(1, "assistant", true), message(2, "assistant", true)], 2, start);
        assert_eq!(fresh.iter().map(|m| m.seq).collect::<Vec<_>>(), [2]);
        state.unread = true;
        track.titles.insert(Some("side".into()), "Research".into());
        let strip = tabs(&mut track, start);
        assert_eq!(strip.len(), 2);
        assert!(strip[0].active && strip[0].title == "Main chat" && !strip[0].unread);
        assert!(!strip[1].active && strip[1].title == "Research" && strip[1].unread);
        // Opening it clears the unread flag; its messages are already there.
        switch(&mut track, Some("side".into()));
        assert_eq!(track.view.messages.len(), 2);
        assert!(!tabs(&mut track, start)[1].unread);
        // A background chat waiting on a reply counts as working.
        track.sent = Some(start);
        track.replied = None;
        switch(&mut track, None);
        assert!(tabs(&mut track, start)[1].working);
    }

    #[test]
    fn only_documents_and_media_open() {
        for name in ["a.pdf", "B.DOCX", "photo.jpeg", "notes.md"] {
            assert!(openable(name), "{name}");
        }
        for name in ["run.sh", "app.desktop", "setup.exe", "x.jar", "page.html", "icon.svg", "noextension", "a.pdf.sh"] {
            assert!(!openable(name), "{name}");
        }
    }

    #[test]
    fn saved_files_never_escape_or_replace() {
        assert_eq!(safe_name("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert!(safe_name(&"a".repeat(500)).len() <= 120);
        let folder = std::env::temp_dir().join(format!("muse-dl-{}", super::super::conn::request_id()));
        let first = create_new(&folder, "a.txt", b"1").unwrap();
        let second = create_new(&folder, "a.txt", b"2").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(first).unwrap(), b"1");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn auth_requires_two_strikes_before_expiring() {
        let mut strikes = 0;
        assert_eq!(connection_after_error(&Kind::Auth, &mut strikes), ("offline", false));
        assert_eq!(strikes, 1);
        assert_eq!(connection_after_error(&Kind::Auth, &mut strikes), ("expired", true));
        assert_eq!(strikes, 2);
        // Non-auth error resets auth strike counter.
        assert_eq!(connection_after_error(&Kind::Unavailable, &mut strikes), ("offline", false));
        assert_eq!(strikes, 0);
        assert_eq!(connection_after_error(&Kind::Auth, &mut strikes), ("offline", false));
    }

    #[test]
    fn live_draft_counts_as_working_until_stopped_or_done() {
        let start = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        assert!(!is_working(&track, start));
        track.drafts.push(progress::LiveDraft {
            id: "assistant-msg-9".into(),
            norm_id: "9".into(),
            session: None,
            text: "Thinking out loud".into(),
            at_ms: ops::now_ms(),
            done: false,
        });
        assert!(is_working(&track, start));
        track.stopped.insert(apptools::key(None), ops::now_ms());
        assert!(!is_working(&track, start));
    }

    #[test]
    fn responding_status_clears_on_finished_reply_and_never_sticks_for_minutes() {
        let start = Instant::now();
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, primed: true, newest: 1, ..Track::default() };
        track.baseline = Some(1);
        track.sent = Some(start);
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "is responding".into(),
                emoji: None,
                at_ms: now_ms,
                code: "responding".into(),
                session: None,
            },
        );
        assert!(is_working(&track, start));
        // Final assistant reply arrives ("Done boss" / Figma URL) with no explicit idle event.
        let fresh = absorb(&mut track, vec![message(2, "assistant", true)], 2, start);
        clear_responding_if_replied(&mut track, &None, &fresh, now_ms);
        assert!(track.statuses.get(&apptools::key(None)).is_none(), "responding clears once final reply lands");
        // Settle window still holds briefly, then cleanly goes idle.
        assert!(is_working(&track, start));
        assert!(!is_working(&track, start + SETTLE));

        // Even if a late "is responding" arrives AFTER history and no idle follows,
        // it expires after RESPONDING_MS instead of sticking for 2 hours.
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "is responding".into(),
                emoji: None,
                at_ms: now_ms - RESPONDING_MS - 1_000,
                code: "responding".into(),
                session: None,
            },
        );
        assert!(!is_working(&track, start + SETTLE));
    }

    #[test]
    fn thinking_status_clears_on_finished_reply_after_failed_steps() {
        // Screenshot regression: 4 failed app steps, final reply landed, yet
        // "Working 1m 57s / Thinking…" stayed up under the finished reply.
        let start = Instant::now();
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, primed: true, newest: 1, ..Track::default() };
        track.baseline = Some(1);
        track.sent = Some(start);
        for i in 0..4 {
            track.log.push(Activity {
                id: format!("app-{i}"),
                session: None,
                at_ms: now_ms,
                source: "app".into(),
                name: "close_tab".into(),
                title: "Close tab".into(),
                state: "failed".into(),
                done_ms: Some(now_ms),
                ..Activity::default()
            });
        }
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "Thinking".into(),
                emoji: None,
                at_ms: now_ms,
                code: "thinking".into(),
                session: None,
            },
        );
        // Another chat genuinely working at the same time.
        let side = Some("side".to_string());
        track.statuses.insert(
            apptools::key(side.as_deref()),
            progress::Status {
                busy: true,
                text: "Searching".into(),
                emoji: None,
                at_ms: now_ms,
                code: "working".into(),
                session: side.clone(),
            },
        );
        assert!(is_working(&track, start));
        let fresh = absorb(&mut track, vec![message(2, "assistant", true)], 2, start);
        clear_responding_if_replied(&mut track, &None, &fresh, now_ms);
        assert!(track.statuses.get(&apptools::key(None)).is_none(), "thinking clears once the reply lands");
        assert!(!is_working(&track, start + SETTLE), "failed steps + finished reply is not work");
        assert!(chat_working(&track, &side, start), "the other chat stays Working");

        // A silent thinking status with no reply also expires instead of
        // sticking for the full busy-status window.
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "Thinking".into(),
                emoji: None,
                at_ms: now_ms - RESPONDING_MS - 1_000,
                code: "thinking".into(),
                session: None,
            },
        );
        assert!(!is_working(&track, start + SETTLE));
    }

    #[test]
    fn busy_status_predating_reply_clears_but_newer_background_work_stays() {
        let start = Instant::now();
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, primed: true, newest: 1, ..Track::default() };
        track.baseline = Some(1);
        track.sent = Some(start);
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "Working".into(),
                emoji: None,
                at_ms: now_ms - 60_000,
                code: "working".into(),
                session: None,
            },
        );
        let fresh = absorb(&mut track, vec![message(2, "assistant", true)], 2, start);
        clear_responding_if_replied(&mut track, &None, &fresh, now_ms);
        assert!(track.statuses.get(&apptools::key(None)).is_none(), "stale busy from before the reply clears");
        assert!(!is_working(&track, start + SETTLE));

        // Background work reporting busy after the reply is real: keep it.
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: true,
                text: "Waiting for subagents".into(),
                emoji: None,
                at_ms: now_ms + 60_000,
                code: "working".into(),
                session: None,
            },
        );
        let fresh = vec![message(2, "assistant", true)];
        clear_responding_if_replied(&mut track, &None, &fresh, now_ms);
        assert!(track.statuses.get(&apptools::key(None)).is_some(), "newer busy status is not cleared by an older reply");
        assert!(is_working(&track, start + SETTLE));
    }

    #[test]
    fn reconnecting_does_not_start_run_timer_but_preserves_existing_run() {
        let now = Instant::now();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.view.connection = "connecting";
        assert_eq!(phase_of(&mut track, &None, now), (progress::Phase::Reconnecting, None));
        assert!(track.working_since.is_empty());

        // Real run starts while online, then briefly disconnects: timer survives.
        track.view.connection = "online";
        track.sent = Some(now);
        let (phase, since) = phase_of(&mut track, &None, now);
        assert_eq!(phase, progress::Phase::Working);
        assert!(since.is_some());

        track.view.connection = "offline";
        assert_eq!(phase_of(&mut track, &None, now), (progress::Phase::Reconnecting, since));
    }

    #[test]
    fn learn_main_session_folds_prior_status_and_draft_into_main() {
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        track.statuses.insert(
            "main-123".into(),
            progress::Status {
                busy: true,
                text: "Thinking".into(),
                emoji: None,
                at_ms: now_ms,
                code: "thinking".into(),
                session: Some("main-123".into()),
            },
        );
        track.drafts.push(progress::LiveDraft {
            id: "m1".into(),
            norm_id: "m1".into(),
            session: Some("main-123".into()),
            text: "hi".into(),
            at_ms: now_ms,
            done: false,
        });
        learn_main_session(&mut track, "main-123".into());
        assert_eq!(track.main_session_id.as_deref(), Some("main-123"));
        assert!(!track.statuses.contains_key("main-123"));
        assert_eq!(track.statuses[&apptools::key(None)].session, None);
        assert_eq!(track.drafts[0].session, None);
    }

    #[test]
    fn stale_history_draft_and_expired_tool_clear_when_idle() {
        let start = Instant::now();
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, ..Track::default() };
        // Unfinished history message from 10 minutes ago (before reboot).
        track.view.messages = vec![Message {
            seq: 1,
            role: "assistant",
            done: false,
            text: "half written".into(),
            at_ms: now_ms - 10 * 60 * 1000,
            ..Message::default()
        }];
        // Before any status arrives, an unfinished recent row still counts as drafting.
        assert!(is_working(&track, start));
        // Once the server explicitly reports idle/pending_init after that message, it is not active work.
        track.statuses.insert(
            apptools::key(None),
            progress::Status {
                busy: false,
                text: "Pending init".into(),
                emoji: None,
                at_ms: now_ms,
                code: "pending_init".into(),
                session: None,
            },
        );
        assert!(!is_working(&track, start));
        // An expired running tool entry (older than STATUS_MS) does not keep working stuck either.
        track.log.push(Activity {
            source: "muse".into(),
            state: "running".into(),
            at_ms: now_ms - STATUS_MS - 1_000,
            session: None,
            ..Activity::default()
        });
        assert!(!is_working(&track, start));
    }

    #[test]
    fn account_status_respects_connection_state_for_unopened_sessions() {
        let now = Instant::now();
        let now_ms = ops::now_ms();
        let mut track = Track { limit: PAGE_SIZE, open: vec![None], ..Track::default() };
        track.view.connection = "offline";
        track.statuses.insert(
            "side-1".into(),
            progress::Status {
                busy: true,
                text: "Searching".into(),
                emoji: None,
                at_ms: now_ms,
                code: "working".into(),
                session: Some("side-1".into()),
            },
        );
        let (phase, _, activity, _) = account_status(&mut track, now);
        assert_eq!(phase, progress::Phase::Reconnecting);
        assert_eq!(activity, None);

        track.view.connection = "online";
        let (phase, _, activity, _) = account_status(&mut track, now);
        assert_eq!(phase, progress::Phase::Working);
        assert_eq!(activity.as_deref(), Some("Searching"));
    }

    #[test]
    fn open_tab_at_matches_chat_tab_strip_order() {
        let mut track = Track { limit: PAGE_SIZE, open: vec![None, Some("side-1".into())], ..Track::default() };
        track.view.session = Some("side-2".into());
        assert_eq!(open_tab_at(&track, 0), Some(None));
        assert_eq!(open_tab_at(&track, 1), Some(Some("side-1".into())));
        assert_eq!(open_tab_at(&track, 2), Some(Some("side-2".into())));
        assert_eq!(open_tab_at(&track, 3), None);
    }

    #[test]
    fn artifact_extensions_stay_on_safe_text_allowlist() {
        assert_eq!(safe_artifact_ext(None), "html");
        assert_eq!(safe_artifact_ext(Some("svg")), "svg");
        assert_eq!(safe_artifact_ext(Some(".CSV")), "csv");
        assert_eq!(safe_artifact_ext(Some("json")), "json");
        assert_eq!(safe_artifact_ext(Some("markdown")), "md");
        assert_eq!(safe_artifact_ext(Some("mermaid")), "mmd");
        assert_eq!(safe_artifact_ext(Some("exe")), "html");
        assert_eq!(safe_artifact_ext(Some("sh")), "html");
    }

    #[test]
    fn media_cache_evicts_lru_and_clears_account() {
        let mut cache = MediaCache::default();
        let chunk: Arc<[u8]> = Arc::from(vec![7u8; MEDIA_CACHE_MAX_BYTES / 4]);
        cache.put("a", "/media/raw/1".into(), Arc::clone(&chunk));
        cache.put("a", "/media/raw/2".into(), Arc::clone(&chunk));
        cache.put("b", "/media/raw/3".into(), Arc::clone(&chunk));
        cache.put("b", "/media/raw/4".into(), Arc::clone(&chunk));
        assert_eq!(cache.total_bytes, MEDIA_CACHE_MAX_BYTES);
        // Touch /media/raw/1 so /media/raw/2 becomes LRU.
        assert_eq!(cache.get("a", "/media/raw/1").unwrap().len(), chunk.len());
        cache.put("a", "/media/raw/5".into(), Arc::clone(&chunk));
        assert!(cache.get("a", "/media/raw/2").is_none());
        assert!(cache.get("a", "/media/raw/1").is_some());
        // Oversized items (> 6 MiB) are skipped without evicting existing items.
        cache.put("a", "/media/raw/huge".into(), Arc::from(vec![1u8; MEDIA_CACHE_MAX_ITEM + 1]));
        assert!(cache.get("a", "/media/raw/huge").is_none());
        cache.clear_account("a");
        assert!(cache.get("a", "/media/raw/1").is_none());
        assert!(cache.get("b", "/media/raw/3").is_some());
    }

    #[test]
    fn memory_status_precedence_and_auto_sync_cooldown() {
        let now = 1_000_000_000;
        let mut sync = apptools::MemorySync::default();

        // Not synced initially.
        let s = memory_status_from("acc", true, "vm-1", &sync, false);
        assert_eq!(s.state, "not_synced");
        assert!(!s.updated && !s.outdated && !s.syncing);
        assert!(auto_sync_due(&sync, "vm-1", now));

        // Failed attempt sets "failed" and enforces cooldown.
        sync.last_error = Some("timeout".into());
        sync.last_attempt_ms = Some(now);
        let s = memory_status_from("acc", true, "vm-1", &sync, false);
        assert_eq!(s.state, "failed");
        assert_eq!(s.last_error.as_deref(), Some("timeout"));
        assert!(!auto_sync_due(&sync, "vm-1", now + MEMORY_AUTO_RETRY_COOLDOWN_MS - 1));
        assert!(auto_sync_due(&sync, "vm-1", now + MEMORY_AUTO_RETRY_COOLDOWN_MS));

        // Signed-out account with a prior error reports "not_synced" and no error.
        let s_out = memory_status_from("acc", false, "vm-1", &sync, false);
        assert_eq!(s_out.state, "not_synced");
        assert!(!s_out.signed_in && !s_out.updated && !s_out.outdated && !s_out.syncing);
        assert_eq!(s_out.last_error, None);

        // Syncing overrides every other state.
        let s = memory_status_from("acc", true, "vm-1", &sync, true);
        assert_eq!(s.state, "syncing");
        assert!(s.syncing);

        // Current confirmed sync -> "synced" and auto_sync_due is false.
        sync = apptools::MemorySync {
            updated: true,
            spec_version: apptools::MEMORY_SPEC_VERSION,
            prompt_hash: "abc".into(),
            vm: "vm-1".into(),
            updated_at_ms: Some(now),
            last_error: None,
            last_attempt_ms: None,
        };
        let s = memory_status_from("acc", true, "vm-1", &sync, false);
        assert_eq!(s.state, "synced");
        assert!(s.updated && !s.outdated);
        assert!(!auto_sync_due(&sync, "vm-1", now));
        assert_eq!(view_memory_sync(&s).state, "synced");

        // Different VM or older spec_version -> "outdated" and auto_sync_due is true.
        let s_vm = memory_status_from("acc", true, "vm-2", &sync, false);
        assert_eq!(s_vm.state, "outdated");
        assert!(!s_vm.updated && s_vm.outdated);
        assert!(auto_sync_due(&sync, "vm-2", now));

        sync.spec_version = apptools::MEMORY_SPEC_VERSION.saturating_sub(1);
        let s_old = memory_status_from("acc", true, "vm-1", &sync, false);
        assert_eq!(s_old.state, "outdated");
        assert!(!s_old.updated && s_old.outdated);
        assert!(auto_sync_due(&sync, "vm-1", now));
    }
}
