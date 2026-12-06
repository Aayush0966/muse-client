// Working with two Muse accounts ("agents") at once.
//
// - SHARED NOTES: a small key/value notepad both agents read and write
//   (plans, findings, who does what). Saved to <app_data>/agents.json.
// - INBOX + HANDOFF: one agent hands a task or message to the other. It
//   lands in the other's inbox, the bridge event stream announces it, and
//   it can optionally be typed straight into the other account's chat.
// - CLAIMS (tabs.rs): an agent can claim a tab so the other one's actions
//   on it are refused, which stops the two from fighting over a page.
// - PLUGINS: JSON files in <app_data>/plugins. A plugin is either a fixed
//   sequence of bridge calls (a macro) or one local program with templated
//   arguments. Only programs written into a plugin file by the user can run;
//   the bridge still exposes no free-form shell. Each plugin can be turned
//   off per account in the sidebar.
// - SKILLS: Markdown files in <app_data>/skills. The sidebar's per-account
//   skill toggles decide which ones each agent receives from /skills.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

const STATE_FILE: &str = "agents.json";
const MAX_NOTES: usize = 500;
const MAX_NOTE_BYTES: usize = 64 * 1024;
const MAX_INBOX: usize = 200;
const MAX_PLUGIN_STEPS: usize = 30;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Note {
    pub(crate) value: String,
    pub(crate) by: Option<String>,
    pub(crate) at: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Handoff {
    pub(crate) id: u64,
    pub(crate) from: Option<String>,
    pub(crate) to: String,
    pub(crate) message: String,
    pub(crate) at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    notes: BTreeMap<String, Note>,
    #[serde(default)]
    inbox: Vec<Handoff>,
    /// account -> plugin names it may NOT run.
    #[serde(default)]
    plugins_off: HashMap<String, HashSet<String>>,
    /// account -> skill names it uses (mirrors the sidebar).
    #[serde(default)]
    skills: HashMap<String, Vec<String>>,
    #[serde(default)]
    next_id: u64,
}

#[derive(Default)]
pub(crate) struct Agents(Mutex<Saved>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn data_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok()
}

fn folder(app: &AppHandle, kind: &str) -> Result<PathBuf, String> {
    let dir = data_dir(app).ok_or("no app data folder")?.join(kind);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn with<T>(app: &AppHandle, f: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
    let state = app.state::<Agents>();
    let mut saved = state.0.lock().map_err(|e| e.to_string())?;
    Ok(f(&mut saved))
}

fn persist(app: &AppHandle) {
    let Ok(text) = with(app, |s| serde_json::to_string(s).unwrap_or_default()) else { return };
    if let Some(dir) = data_dir(app) {
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join(format!("{STATE_FILE}.tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, dir.join(STATE_FILE));
        }
    }
}

/// Read saved notes, inbox and toggles, and seed example plugin and skill
/// files the first time.
pub(crate) fn load(app: &AppHandle) {
    if let Some(saved) = data_dir(app)
        .and_then(|d| std::fs::read_to_string(d.join(STATE_FILE)).ok())
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
    {
        let _ = with(app, |s| *s = saved);
    }
    seed_examples(app);
}

fn seed_examples(app: &AppHandle) {
    let Some(base) = data_dir(app) else { return };
    let plugins = base.join("plugins");
    if !plugins.exists() && std::fs::create_dir_all(&plugins).is_ok() {
        let _ = std::fs::write(
            plugins.join("research-page.json"),
            serde_json::to_string_pretty(&json!({
                "name": "research-page",
                "description": "Open a page in a new tab, wait for it, and read it with its links.",
                "params": {"url": "The page to read"},
                "steps": [
                    {"call": "navigate", "args": {"url": "{{url}}"}},
                    {"call": "wait", "args": {"timeout_ms": 15000}},
                    {"call": "read_tab", "args": {"max_chars": 12000, "links": true}}
                ]
            }))
            .unwrap_or_default(),
        );
        let _ = std::fs::write(
            plugins.join("git-status.json"),
            serde_json::to_string_pretty(&json!({
                "name": "git-status",
                "description": "Show the git status of a repository on this laptop.",
                "params": {"repo": "Path to the repository"},
                "command": {"program": "git", "args": ["-C", "{{repo}}", "status", "--short", "--branch"], "timeout_secs": 20}
            }))
            .unwrap_or_default(),
        );
    }
    let skills = base.join("skills");
    if !skills.exists() && std::fs::create_dir_all(&skills).is_ok() {
        let _ = std::fs::write(
            skills.join("pair-work.md"),
            "# Working as a pair\n\n\
             You are one of two Muse agents on this laptop. Before starting, read the shared\n\
             notes (/notes) and your inbox (/inbox). Claim a tab (/claim) before working in it\n\
             and release it when done. Hand work to the other agent with /handoff, and write\n\
             what you found to a note so it survives either of you forgetting.\n",
        );
    }
}

// ------------------------------------------------------------- notes ----

pub(crate) fn notes(app: &AppHandle) -> Result<BTreeMap<String, Note>, String> {
    with(app, |s| s.notes.clone())
}

pub(crate) fn note_set(app: &AppHandle, key: &str, value: &str, by: Option<&str>) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 100 {
        return Err("note key must be 1-100 characters".into());
    }
    if value.len() > MAX_NOTE_BYTES {
        return Err("note is larger than 64 KiB".into());
    }
    with(app, |s| {
        if !s.notes.contains_key(key) && s.notes.len() >= MAX_NOTES {
            return Err(format!("at most {MAX_NOTES} notes"));
        }
        s.notes.insert(
            key.to_string(),
            Note { value: value.to_string(), by: by.map(String::from), at: now() },
        );
        Ok(())
    })??;
    persist(app);
    super::bridge::publish("note", json!({"key": key, "by": by}));
    let _ = app.emit_handoff();
    Ok(())
}

pub(crate) fn note_delete(app: &AppHandle, key: &str) -> Result<bool, String> {
    let removed = with(app, |s| s.notes.remove(key).is_some())?;
    if removed {
        persist(app);
        super::bridge::publish("note", json!({"key": key, "deleted": true}));
        let _ = app.emit_handoff();
    }
    Ok(removed)
}

#[tauri::command]
pub(crate) fn get_notes(app: AppHandle) -> Result<BTreeMap<String, Note>, String> {
    notes(&app)
}

// ----------------------------------------------------- inbox / handoff ----

pub(crate) fn handoff(app: &AppHandle, from: Option<&str>, to: &str, message: &str) -> Result<Handoff, String> {
    let message: String = message.chars().take(20_000).collect();
    if message.trim().is_empty() {
        return Err("message is empty".into());
    }
    let item = with(app, |s| {
        s.next_id += 1;
        let item = Handoff {
            id: s.next_id,
            from: from.map(String::from),
            to: to.to_string(),
            message,
            at: now(),
        };
        s.inbox.push(item.clone());
        let overflow = s.inbox.len().saturating_sub(MAX_INBOX);
        s.inbox.drain(..overflow);
        item
    })?;
    persist(app);
    super::bridge::publish(
        "handoff",
        json!({"id": item.id, "from": item.from, "to": item.to, "preview": item.message.chars().take(200).collect::<String>()}),
    );
    let _ = app.emit_handoff();
    Ok(item)
}

trait EmitHandoff {
    fn emit_handoff(&self) -> Result<(), String>;
}
impl EmitHandoff for AppHandle {
    fn emit_handoff(&self) -> Result<(), String> {
        use tauri::Emitter;
        self.emit("agents://changed", ()).map_err(|e| e.to_string())
    }
}

/// An account's waiting messages; `take` removes them once read.
pub(crate) fn inbox(app: &AppHandle, account: &str, take: bool) -> Result<Vec<Handoff>, String> {
    let items = with(app, |s| {
        let mine: Vec<Handoff> = s.inbox.iter().filter(|h| h.to == account).cloned().collect();
        if take {
            s.inbox.retain(|h| h.to != account);
        }
        mine
    })?;
    if take && !items.is_empty() {
        persist(app);
        let _ = app.emit_handoff();
    }
    Ok(items)
}

#[tauri::command]
pub(crate) fn clear_inbox(app: AppHandle, account_id: String) -> Result<(), String> {
    inbox(&app, &super::sanitize_id(&account_id), true).map(|_| ())
}

// ------------------------------------------------------------ skills ----

pub(crate) fn set_skills(app: &AppHandle, account: &str, skills: Vec<String>) {
    if with(app, |s| s.skills.insert(account.to_string(), skills)).is_ok() {
        persist(app);
    }
}

fn skill_file(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .collect();
    if clean.is_empty() {
        return None;
    }
    let dir = folder(app, "skills").ok()?;
    let path = dir.join(format!("{clean}.md"));
    path.exists().then_some(path)
}

/// Every skill: the sidebar's names plus any Markdown file, with whether
/// `account` uses it and, for the ones it uses, the text.
pub(crate) fn skills_for(app: &AppHandle, account: Option<&str>) -> Result<Vec<Value>, String> {
    let enabled: Vec<String> = with(app, |s| {
        account.and_then(|a| s.skills.get(a).cloned()).unwrap_or_default()
    })?;
    let mut names: Vec<String> = with(app, |s| s.skills.values().flatten().cloned().collect())?;
    if let Ok(dir) = folder(app, "skills") {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "md") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    Ok(names
        .into_iter()
        .map(|name| {
            let on = account.is_none() || enabled.contains(&name);
            let text = on
                .then(|| skill_file(app, &name))
                .flatten()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| t.chars().take(50_000).collect::<String>());
            json!({"name": name, "enabled": on, "content": text})
        })
        .collect())
}

pub(crate) fn skill_text(app: &AppHandle, name: &str) -> Result<String, String> {
    let path = skill_file(app, name).ok_or_else(|| format!("no skill file named {name}"))?;
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

// ----------------------------------------------------------- plugins ----

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Step {
    pub(crate) call: String,
    #[serde(default)]
    pub(crate) args: Value,
}

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct CommandSpec {
    pub(crate) program: String,
    #[serde(default)]
    pub(crate) args: Vec<String>,
    #[serde(default)]
    pub(crate) timeout_secs: Option<u64>,
}

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Plugin {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    /// Parameter name -> what it is for.
    #[serde(default)]
    pub(crate) params: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) steps: Vec<Step>,
    #[serde(default)]
    pub(crate) command: Option<CommandSpec>,
}

/// Every valid plugin file, by name. Broken files are reported, not fatal.
pub(crate) fn plugins(app: &AppHandle) -> (Vec<Plugin>, Vec<String>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let Ok(dir) = folder(app, "plugins") else { return (found, errors) };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Plugin>(&t).map_err(|e| e.to_string()))
        {
            Ok(p) if p.steps.is_empty() != p.command.is_none() => found.push(p),
            Ok(_) => errors.push(format!("{name}: give either \"steps\" or \"command\"")),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (found, errors)
}

pub(crate) fn plugin_enabled(app: &AppHandle, account: Option<&str>, name: &str) -> bool {
    let Some(account) = account else { return true };
    with(app, |s| !s.plugins_off.get(account).is_some_and(|off| off.contains(name))).unwrap_or(true)
}

/// Fill `{{param}}` placeholders in every string of a JSON value.
pub(crate) fn fill(value: &Value, params: &serde_json::Map<String, Value>) -> Value {
    match value {
        Value::String(s) => {
            let mut out = s.clone();
            for (k, v) in params {
                let text = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                out = out.replace(&format!("{{{{{k}}}}}"), &text);
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| fill(v, params)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), fill(v, params))).collect()),
        other => other.clone(),
    }
}

pub(crate) fn find_plugin(app: &AppHandle, name: &str) -> Result<Plugin, String> {
    plugins(app)
        .0
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("no plugin named {name}"))
}

pub(crate) fn check_params(plugin: &Plugin, params: &serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(missing) = plugin.params.keys().find(|k| !params.contains_key(*k)) {
        return Err(format!("plugin {} needs param \"{missing}\"", plugin.name));
    }
    if plugin.steps.len() > MAX_PLUGIN_STEPS {
        return Err(format!("plugin {} has more than {MAX_PLUGIN_STEPS} steps", plugin.name));
    }
    Ok(())
}

/// Run a command plugin's program with its arguments filled in.
pub(crate) fn run_command_plugin(
    spec: &CommandSpec,
    params: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let args: Vec<String> = spec
        .args
        .iter()
        .map(|a| fill(&Value::String(a.clone()), params).as_str().unwrap_or_default().to_string())
        .collect();
    tauri::async_runtime::block_on(super::run_program(spec.program.clone(), args, spec.timeout_secs))
}

#[tauri::command]
pub(crate) fn get_agent_config(app: AppHandle) -> Result<Value, String> {
    let (list, errors) = plugins(&app);
    let off = with(&app, |s| s.plugins_off.clone())?;
    let inbox_counts: HashMap<String, usize> = with(&app, |s| {
        let mut counts = HashMap::new();
        for h in &s.inbox {
            *counts.entry(h.to.clone()).or_insert(0) += 1;
        }
        counts
    })?;
    Ok(json!({
        "plugins": list.iter().map(|p| json!({
            "name": p.name,
            "description": p.description,
            "kind": if p.command.is_some() { "command" } else { "steps" },
            "params": p.params,
        })).collect::<Vec<_>>(),
        "plugin_errors": errors,
        "plugins_off": off,
        "inbox": inbox_counts,
        "plugins_dir": folder(&app, "plugins").map(|p| p.display().to_string()).unwrap_or_default(),
        "skills_dir": folder(&app, "skills").map(|p| p.display().to_string()).unwrap_or_default(),
    }))
}

#[tauri::command]
pub(crate) fn set_plugin_enabled(
    app: AppHandle,
    account_id: String,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    let account = super::sanitize_id(&account_id);
    with(&app, |s| {
        let off = s.plugins_off.entry(account).or_default();
        if enabled {
            off.remove(&name);
        } else {
            off.insert(name);
        }
    })?;
    persist(&app);
    Ok(())
}

/// Open the plugins or skills folder in the file manager.
#[tauri::command]
pub(crate) fn open_agent_folder(app: AppHandle, kind: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let kind = if kind == "skills" { "skills" } else { "plugins" };
    let dir = folder(&app, kind)?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders_everywhere() {
        let params = json!({"url": "example.com", "n": 3}).as_object().cloned().unwrap();
        let filled = fill(&json!({"a": "go {{url}}", "b": ["{{n}}x"], "c": 1}), &params);
        assert_eq!(filled, json!({"a": "go example.com", "b": ["3x"], "c": 1}));
    }
}
