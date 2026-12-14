// The outbound tool channel (docs/outbound-channel.md): Muse calls the relay
// over HTTPS and the relay passes each call down one WebSocket the app opened
// for that account. This file holds the relay's messages, the tool list, and
// the per-account desk that admits or refuses each call. Tools themselves run
// through apptools::run, like every other path.
// shortcut: the socket client and the wiring come in slices 2 and 3; drop this allow then.
#![allow(dead_code)]

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

/// The only tools the relay runs. Anything else is `unknown_method`.
pub const METHODS: &[&str] = &[
    "ping", "open", "read_tab", "click", "type", "inspect", "screenshot", "note_get", "note_append", "attention",
    "read_file", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff",
];
/// Tools that touch files or programs: they also need the SSH access switch.
const COMPUTER: &[&str] = &["read_file", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff"];

/// Calls running or waiting per account, and per minute.
pub const MOST_RUNNING: usize = 2;
pub const MOST_WAITING: usize = 16;
pub const MOST_PER_MINUTE: usize = 60;
/// Answered ids remembered, so a repeat is refused.
const REMEMBERED: usize = 256;
/// How long one call may take. The approval prompt alone may wait 120 s.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(130);

/// A message from the relay.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Incoming {
    Call {
        id: String,
        tool: String,
        #[serde(default)]
        params: Value,
    },
    /// A rotate or revoke went through.
    Ok {
        #[serde(rename = "for")]
        done: String,
    },
}

/// A relay message, or None for anything else (heartbeat, unknown types).
pub fn incoming(text: &str) -> Option<Incoming> {
    serde_json::from_str(text).ok()
}

/// Why a call was not run, as the code sent back to Muse.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    BadRequest(String),
    UnknownMethod,
    /// A gate said no; the text says which.
    Refused(String),
    Busy,
    Duplicate,
    Timeout,
    /// The tool ran and failed, a user denial included.
    Failed(String),
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::BadRequest(_) => "bad_request",
            Refusal::UnknownMethod => "unknown_method",
            Refusal::Refused(_) => "refused",
            Refusal::Busy => "busy",
            Refusal::Duplicate => "duplicate",
            Refusal::Timeout => "timeout",
            Refusal::Failed(_) => "failed",
        }
    }

    fn message(&self) -> String {
        match self {
            Refusal::BadRequest(m) | Refusal::Refused(m) | Refusal::Failed(m) => m.clone(),
            Refusal::UnknownMethod => format!("the app runs only these tools: {}", METHODS.join(", ")),
            Refusal::Busy => "too many calls at once; wait for the running ones and retry".into(),
            Refusal::Duplicate => "this id was already used".into(),
            Refusal::Timeout => "the call took too long".into(),
        }
    }
}

/// The first message on a new socket: what this app can do.
pub fn hello(app_version: &str) -> String {
    json!({"type": "hello", "app": app_version, "tools_hash": tools_hash(), "tools": METHODS}).to_string()
}

pub fn tools_hash() -> String {
    let mut names = METHODS.to_vec();
    names.sort_unstable();
    crate::gateway::apptools::fingerprint(&names.join(","))
}

/// The answer to a call.
pub fn result(id: &str, outcome: Result<Value, Refusal>) -> String {
    match outcome {
        Ok(value) => json!({"type": "result", "id": id, "ok": true, "result": value}),
        Err(refusal) => json!({"type": "result", "id": id, "ok": false, "error": {"code": refusal.code(), "message": refusal.message()}}),
    }
    .to_string()
}

/// What a finished tool run sends back.
pub fn payload(text: String, image: Option<String>) -> Value {
    match image {
        Some(image) => json!({"text": text, "image": image}),
        None => json!({"text": text}),
    }
}

/// The tool a name stands for, if the relay may run it.
pub fn method(tool: &str) -> Option<&'static str> {
    METHODS.iter().find(|m| **m == tool).copied()
}

/// The apptools request for a call: `{"tool": method, ...params}`. Params may
/// not pick the account or the agent: the slot decides.
pub fn request(method: &str, params: &Value) -> Result<Value, Refusal> {
    let mut params = match params {
        Value::Null => serde_json::Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Err(Refusal::BadRequest("params must be a JSON object".into())),
    };
    for key in ["tool", "account_id", "agent", "pages_only"] {
        params.remove(key);
    }
    params.insert("tool".into(), json!(method));
    Ok(Value::Object(params))
}

/// The switches a call is checked against, read from the app at call time.
#[derive(Clone, Copy)]
pub struct Gates {
    /// Settings: the relay for this account (off by default).
    pub enabled: bool,
    /// The account's open chat is in Work mode.
    pub work: bool,
    /// Settings: SSH access, needed for computer tools only.
    pub ssh: bool,
}

/// One account's calls: open (running or waiting), and recently answered.
#[derive(Default)]
pub struct Desk {
    open: HashSet<String>,
    answered: VecDeque<String>,
    started: VecDeque<Instant>,
}

impl Desk {
    /// Admit a call, or say why not. An admitted call holds its id until
    /// `finish`.
    pub fn admit(&mut self, id: &str, tool: &str, params: &Value, gates: Gates, now: Instant) -> Result<(&'static str, Value), Refusal> {
        if !gates.enabled {
            return Err(Refusal::Refused("the relay is off for this account in the Muse app".into()));
        }
        let well_formed = (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !well_formed {
            return Err(Refusal::BadRequest("id must be 8 to 64 characters of A-Z a-z 0-9 _ -".into()));
        }
        if self.open.contains(id) || self.answered.iter().any(|a| a == id) {
            return Err(Refusal::Duplicate);
        }
        let method = method(tool).ok_or(Refusal::UnknownMethod)?;
        if !gates.work {
            return Err(Refusal::Refused("app tools work in Work mode only: this account's chat is in Chat mode".into()));
        }
        if COMPUTER.contains(&method) && !gates.ssh {
            return Err(Refusal::Refused(crate::bridge::SSH_OFF.into()));
        }
        if self.open.len() >= MOST_RUNNING + MOST_WAITING {
            return Err(Refusal::Busy);
        }
        while self.started.front().is_some_and(|at| now.saturating_duration_since(*at) >= Duration::from_secs(60)) {
            self.started.pop_front();
        }
        if self.started.len() >= MOST_PER_MINUTE {
            return Err(Refusal::Busy);
        }
        let request = request(method, params)?;
        self.started.push_back(now);
        self.open.insert(id.to_string());
        Ok((method, request))
    }

    /// The call is answered: its id stays remembered.
    pub fn finish(&mut self, id: &str) {
        if self.open.remove(id) {
            if self.answered.len() >= REMEMBERED {
                self.answered.pop_front();
            }
            self.answered.push_back(id.to_string());
        }
    }

    pub fn open_calls(&self) -> usize {
        self.open.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Gates = Gates { enabled: true, work: true, ssh: true };

    fn admit(desk: &mut Desk, id: &str, tool: &str, gates: Gates, now: Instant) -> Result<(&'static str, Value), Refusal> {
        desk.admit(id, tool, &json!({}), gates, now)
    }

    /// A mock relay sends one call; the app answers in the relay's shapes.
    #[test]
    fn a_call_round_trips_in_the_relays_shapes() {
        let mut desk = Desk::default();
        let message = r#"{"type": "call", "id": "call-0001", "tool": "read_tab", "params": {"max_chars": 4000}, "deadline_ms": 1}"#;
        let Some(Incoming::Call { id, tool, params }) = incoming(message) else { panic!("a call") };
        let (method, request) = desk.admit(&id, &tool, &params, ON, Instant::now()).unwrap();
        assert_eq!((method, request), ("read_tab", json!({"tool": "read_tab", "max_chars": 4000})));
        desk.finish(&id);
        let reply: Value = serde_json::from_str(&result(&id, Ok(payload("page text".into(), None)))).unwrap();
        assert_eq!(reply, json!({"type": "result", "id": "call-0001", "ok": true, "result": {"text": "page text"}}));
        let refused: Value = serde_json::from_str(&result("call-0002", Err(Refusal::UnknownMethod))).unwrap();
        assert_eq!((refused["ok"].as_bool(), refused["error"]["code"].as_str()), (Some(false), Some("unknown_method")));
    }

    #[test]
    fn other_relay_messages() {
        assert_eq!(incoming(r#"{"type": "ok", "for": "rotate"}"#), Some(Incoming::Ok { done: "rotate".into() }));
        assert_eq!(incoming(r#"{"type": "call", "id": "call-0001", "tool": "ping"}"#), Some(Incoming::Call { id: "call-0001".into(), tool: "ping".into(), params: Value::Null }));
        for other in ["pong", r#"{"type": "surprise"}"#, r#"{"type": "call"}"#, "[]"] {
            assert_eq!(incoming(other), None, "{other}");
        }
        let hello: Value = serde_json::from_str(&hello("0.2.4")).unwrap();
        assert_eq!((hello["type"].as_str(), hello["app"].as_str()), (Some("hello"), Some("0.2.4")));
        assert_eq!(hello["tools"].as_array().unwrap().len(), METHODS.len());
        assert_eq!(hello["tools_hash"], tools_hash());
    }

    #[test]
    fn params_cannot_pick_the_account_or_tool() {
        let cleaned = request("click", &json!({"text": "Buy", "account_id": "other", "agent": "other", "tool": "run_command"})).unwrap();
        assert_eq!(cleaned, json!({"tool": "click", "text": "Buy"}));
        assert_eq!(request("click", &Value::Null).unwrap(), json!({"tool": "click"}));
        assert!(matches!(request("click", &json!([1])), Err(Refusal::BadRequest(_))));
    }

    #[test]
    fn only_listed_tools() {
        assert_eq!(method("git_diff"), Some("git_diff"));
        assert_eq!(method("ping"), Some("ping"));
        for tool in ["note_set", "handoff", "ask", "muse_client.read_tab", "", "READ_TAB"] {
            assert_eq!(method(tool), None, "{tool}");
        }
    }

    #[test]
    fn gates_refuse_in_order_and_ssh_blocks_computer_tools_only() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let code = |desk: &mut Desk, id: &str, tool: &str, g: Gates| admit(desk, id, tool, g, now).err().map(|r| r.code());
        assert_eq!(code(&mut desk, "call-0001", "read_tab", Gates { enabled: false, ..ON }), Some("refused"));
        assert_eq!(code(&mut desk, "short", "read_tab", ON), Some("bad_request"));
        assert_eq!(code(&mut desk, "call-0001", "note_set", ON), Some("unknown_method"));
        assert_eq!(code(&mut desk, "call-0001", "ping", Gates { work: false, ..ON }), Some("refused"), "Chat mode refuses every call");
        let no_ssh = Gates { ssh: false, ..ON };
        for tool in COMPUTER {
            assert_eq!(code(&mut desk, "call-0001", tool, no_ssh), Some("refused"), "{tool}");
        }
        for (i, tool) in ["ping", "open", "read_tab", "click", "type", "inspect", "screenshot", "note_get", "note_append", "attention"].iter().enumerate() {
            let id = format!("browser-{i:03}");
            assert_eq!(code(&mut desk, &id, tool, no_ssh), None, "{tool} must work with SSH access off");
            desk.finish(&id);
        }
        // Refused calls do not use up their id; admitted ones do.
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), None);
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), Some("duplicate"));
        desk.finish("call-0001");
        assert_eq!(code(&mut desk, "call-0001", "read_tab", ON), Some("duplicate"));
    }

    #[test]
    fn queue_and_rate_limits() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let id = |i: usize| format!("queued-{i:03}");
        for i in 0..MOST_RUNNING + MOST_WAITING {
            assert!(admit(&mut desk, &id(i), "read_tab", ON, now).is_ok());
        }
        assert_eq!(admit(&mut desk, "one-more", "read_tab", ON, now).err(), Some(Refusal::Busy));
        for i in 0..MOST_RUNNING + MOST_WAITING {
            desk.finish(&id(i));
        }
        assert_eq!(desk.open_calls(), 0);
        // 60 a minute: the 61st waits for the window to move.
        for i in MOST_RUNNING + MOST_WAITING..MOST_PER_MINUTE {
            admit(&mut desk, &id(i), "read_tab", ON, now).unwrap();
            desk.finish(&id(i));
        }
        assert_eq!(admit(&mut desk, "too-late", "read_tab", ON, now).err(), Some(Refusal::Busy));
        assert!(admit(&mut desk, "too-late", "read_tab", ON, now + Duration::from_secs(60)).is_ok());
    }

    #[test]
    fn old_ids_are_forgotten_only_after_many() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let id = |i: usize| format!("remembered-{i:04}");
        for i in 0..=REMEMBERED {
            admit(&mut desk, &id(i), "read_tab", ON, now + Duration::from_secs(i as u64)).unwrap();
            desk.finish(&id(i));
        }
        let later = now + Duration::from_secs(10_000);
        assert_eq!(admit(&mut desk, &id(REMEMBERED), "read_tab", ON, later).err(), Some(Refusal::Duplicate));
        assert!(admit(&mut desk, &id(0), "read_tab", ON, later).is_ok());
    }
}
