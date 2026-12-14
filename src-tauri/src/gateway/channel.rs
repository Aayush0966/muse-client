// The outbound tool channel (docs/outbound-channel.md): Muse calls the app's
// tools down the account's own gateway connection. This file holds what does
// not need the app: the gateway's message shapes, the tool list, and the
// per-account desk that admits or refuses each call. Tools themselves run
// through apptools::run, like every other path.
//
// Message shapes are the ones the official Muse web client uses
// (client.register_capabilities, the client.invoke event,
// client.invoke.result). Whether the server accepts our own command ids was
// checked live; how the invoke reaches a connection like ours was not yet.
// shortcut: nothing calls this until slice C wires it in; drop the allow then.
#![allow(dead_code)]

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

/// Prefix of every command id this app registers.
pub const PREFIX: &str = "muse_client.";
/// The only tools the channel runs. Anything else is `unknown_method`.
pub const METHODS: &[&str] = &[
    "open", "read_tab", "click", "type", "inspect", "screenshot", "note_get", "note_append", "attention",
    "read_file", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff",
];
/// Tools that touch files or programs: they also need the SSH access switch.
const COMPUTER: &[&str] = &["read_file", "list_dir", "write_file", "edit_file", "run_command", "git_status", "git_diff"];

/// Calls running or waiting per account, and per minute.
pub const MOST_RUNNING: usize = 2;
pub const MOST_WAITING: usize = 16;
pub const MOST_PER_MINUTE: usize = 60;
/// Finished ids remembered, so a repeat is refused.
const REMEMBERED: usize = 256;
/// Largest params_json taken: a write_file body is at most 1 MiB.
pub const MOST_PARAMS: usize = 2 * 1024 * 1024;
/// How long one call may take. The approval prompt alone may wait 120 s.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(130);

/// The `client.invoke` event payload.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Invoke {
    pub invoke_id: String,
    pub command_id: String,
    pub params_json: Option<String>,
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
    Cancelled,
    /// The tool ran and failed.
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
            Refusal::Cancelled => "cancelled",
            Refusal::Failed(_) => "failed",
        }
    }

    fn message(&self) -> String {
        match self {
            Refusal::BadRequest(m) | Refusal::Refused(m) | Refusal::Failed(m) => m.clone(),
            Refusal::UnknownMethod => format!("the app runs only these tools: {}", METHODS.join(", ")),
            Refusal::Busy => "too many calls at once; wait for the running ones and retry".into(),
            Refusal::Duplicate => "this invoke_id was already used".into(),
            Refusal::Timeout => "the call took too long".into(),
            Refusal::Cancelled => "the call was cancelled".into(),
        }
    }
}

/// The body of `client.register_capabilities` for this app's tools. The
/// tool list hash rides in `version`, so the server sees when it changes.
pub fn registration(app_version: &str) -> Value {
    let commands: serde_json::Map<String, Value> = METHODS
        .iter()
        .map(|m| {
            let spec = json!({
                "description": format!("{m} in the user's Muse desktop app"),
                "required": {}, "optional": {}, "permissions": [],
                "datatype": "void", "timeout_ms": CALL_TIMEOUT.as_millis() as u64,
            });
            (format!("{PREFIX}{m}"), spec)
        })
        .collect();
    json!({
        "client_id": "muse-client",
        "platform": "web",
        "display_name": "Muse desktop app",
        "version": format!("{app_version}+{}", tools_hash()),
        "capabilities": {
            "data_sources": {}, "device_commands": {}, "hatch_app_commands": commands,
            "rendering": {"supported_presentations": [], "supported_inline_presentations": [], "supported_text_entities": []},
        },
    })
}

pub fn tools_hash() -> String {
    let mut names = METHODS.to_vec();
    names.sort_unstable();
    super::apptools::fingerprint(&names.join(","))
}

/// Command ids the server did not take, from the registration reply.
pub fn rejected(reply: &Value) -> Vec<String> {
    let mut out: Vec<String> = reply["rejected_ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    if reply["accepted_hatch_app_commands"].as_u64().unwrap_or(0) == 0 {
        out = METHODS.iter().map(|m| format!("{PREFIX}{m}")).collect();
    }
    out
}

/// The body of `client.invoke.result`.
pub fn result_body(invoke_id: &str, outcome: Result<Value, Refusal>) -> Value {
    match outcome {
        Ok(payload) => json!({"invoke_id": invoke_id, "ok": true, "payload_json": payload.to_string()}),
        Err(refusal) => json!({"invoke_id": invoke_id, "ok": false, "error": {"code": refusal.code(), "message": refusal.message()}}),
    }
}

/// The tool a command id names, if it is one of ours.
pub fn method(command_id: &str) -> Option<&'static str> {
    let name = command_id.trim().strip_prefix(PREFIX)?;
    METHODS.iter().find(|m| **m == name).copied()
}

/// The apptools request for an invoke: `{"tool": method, ...params}`.
/// Params may not pick the account or the agent: the connection decides.
pub fn request(method: &str, params_json: Option<&str>) -> Result<Value, Refusal> {
    let text = params_json.unwrap_or_default().trim();
    if text.len() > MOST_PARAMS {
        return Err(Refusal::BadRequest(format!("params_json is over {MOST_PARAMS} bytes")));
    }
    let mut params = if text.is_empty() {
        serde_json::Map::new()
    } else {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(o)) => o,
            _ => return Err(Refusal::BadRequest("params_json must be a JSON object".into())),
        }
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
    /// Settings: the outbound channel (off by default).
    pub enabled: bool,
    /// The account's open chat is in Work mode.
    pub work: bool,
    /// Settings: SSH access, needed for computer tools.
    pub ssh: bool,
}

/// One account's calls: running, waiting, recently finished.
#[derive(Default)]
pub struct Desk {
    open: HashSet<String>,
    finished: VecDeque<String>,
    started: VecDeque<Instant>,
}

impl Desk {
    /// Admit a call, or say why not. An admitted call holds its id until
    /// `finish`.
    pub fn admit(&mut self, invoke: &Invoke, gates: Gates, now: Instant) -> Result<(&'static str, Value), Refusal> {
        if !gates.enabled {
            return Err(Refusal::Refused("the outbound channel is off in the Muse app".into()));
        }
        let id = invoke.invoke_id.trim();
        if id.is_empty() || id.len() > 256 || id.chars().any(|c| c.is_control()) {
            return Err(Refusal::BadRequest("invoke_id must be 1 to 256 printable characters".into()));
        }
        if self.open.contains(id) || self.finished.iter().any(|f| f == id) {
            return Err(Refusal::Duplicate);
        }
        let method = method(&invoke.command_id).ok_or(Refusal::UnknownMethod)?;
        if !gates.work {
            return Err(Refusal::Refused("app tools work in Work mode only: this chat is in Chat mode".into()));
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
        let request = request(method, invoke.params_json.as_deref())?;
        self.started.push_back(now);
        self.open.insert(id.to_string());
        Ok((method, request))
    }

    /// The call is answered: its id stays remembered.
    pub fn finish(&mut self, invoke_id: &str) {
        let id = invoke_id.trim();
        if self.open.remove(id) {
            if self.finished.len() >= REMEMBERED {
                self.finished.pop_front();
            }
            self.finished.push_back(id.to_string());
        }
    }

    pub fn open_calls(&self) -> usize {
        self.open.len()
    }
}

/// What a finished tool run sends back.
pub fn payload(text: String, image: Option<String>) -> Value {
    json!({"text": text, "image": image})
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Gates = Gates { enabled: true, work: true, ssh: true };

    fn invoke(id: &str, method: &str, params: &str) -> Invoke {
        Invoke { invoke_id: id.into(), command_id: format!("{PREFIX}{method}"), params_json: Some(params.into()) }
    }

    /// A mock server: what it sends, and what the app answers.
    fn serve(desk: &mut Desk, event: Value, gates: Gates, now: Instant) -> Value {
        let invoke: Invoke = serde_json::from_value(event).expect("invoke payload");
        match desk.admit(&invoke, gates, now) {
            Err(refusal) => result_body(&invoke.invoke_id, Err(refusal)),
            Ok((method, request)) => {
                desk.finish(&invoke.invoke_id);
                result_body(&invoke.invoke_id, Ok(payload(format!("ran {method} with {}", request.as_object().unwrap().len()), None)))
            }
        }
    }

    #[test]
    fn a_call_round_trips_in_the_web_clients_shapes() {
        let mut desk = Desk::default();
        let event = json!({"invoke_id": "i-1", "command_id": "muse_client.read_tab", "params_json": "{\"max_chars\": 4000}", "seq": 9});
        let reply = serve(&mut desk, event, ON, Instant::now());
        assert_eq!(reply["invoke_id"], "i-1");
        assert_eq!(reply["ok"], true);
        let payload: Value = serde_json::from_str(reply["payload_json"].as_str().unwrap()).unwrap();
        assert_eq!(payload["text"], "ran read_tab with 2");
        let failed = result_body("i-2", Err(Refusal::UnknownMethod));
        assert_eq!((failed["ok"].as_bool(), failed["error"]["code"].as_str()), (Some(false), Some("unknown_method")));
    }

    #[test]
    fn params_cannot_pick_the_account_or_tool() {
        let cleaned = request("click", Some(r#"{"text": "Buy", "account_id": "other", "agent": "other", "tool": "run_command"}"#)).unwrap();
        assert_eq!(cleaned, json!({"tool": "click", "text": "Buy"}));
        assert_eq!(request("click", None).unwrap(), json!({"tool": "click"}));
        assert!(matches!(request("click", Some("[1]")), Err(Refusal::BadRequest(_))));
        assert!(matches!(request("click", Some(&"x".repeat(MOST_PARAMS + 1))), Err(Refusal::BadRequest(_))));
    }

    #[test]
    fn only_listed_tools_with_our_prefix() {
        assert_eq!(method("muse_client.git_diff"), Some("git_diff"));
        for id in ["muse_client.note_set", "muse_client.handoff", "muse_client.ask", "read_tab", "other.read_tab", "muse_client."] {
            assert_eq!(method(id), None, "{id}");
        }
    }

    #[test]
    fn gates_refuse_in_order() {
        let now = Instant::now();
        let mut desk = Desk::default();
        let code = |desk: &mut Desk, i: Invoke, g: Gates| desk.admit(&i, g, now).err().map(|r| r.code());
        assert_eq!(code(&mut desk, invoke("a", "read_tab", "{}"), Gates { enabled: false, ..ON }), Some("refused"));
        assert_eq!(code(&mut desk, invoke("", "read_tab", "{}"), ON), Some("bad_request"));
        assert_eq!(code(&mut desk, invoke("a", "note_set", "{}"), ON), Some("unknown_method"));
        assert_eq!(code(&mut desk, invoke("a", "read_tab", "{}"), Gates { work: false, ..ON }), Some("refused"));
        // SSH off stops computer tools only.
        assert_eq!(code(&mut desk, invoke("a", "read_file", "{}"), Gates { ssh: false, ..ON }), Some("refused"));
        assert_eq!(code(&mut desk, invoke("a", "read_tab", "{}"), Gates { ssh: false, ..ON }), None);
        // Refused calls do not use up their id; admitted ones do.
        assert_eq!(code(&mut desk, invoke("a", "read_tab", "{}"), ON), Some("duplicate"));
        desk.finish("a");
        assert_eq!(code(&mut desk, invoke("a", "read_tab", "{}"), ON), Some("duplicate"));
    }

    #[test]
    fn queue_and_rate_limits() {
        let now = Instant::now();
        let mut desk = Desk::default();
        for i in 0..MOST_RUNNING + MOST_WAITING {
            assert!(desk.admit(&invoke(&format!("q{i}"), "read_tab", ""), ON, now).is_ok());
        }
        assert_eq!(desk.admit(&invoke("over", "read_tab", ""), ON, now).err(), Some(Refusal::Busy));
        for i in 0..MOST_RUNNING + MOST_WAITING {
            desk.finish(&format!("q{i}"));
        }
        assert_eq!(desk.open_calls(), 0);
        // 60 a minute: the 61st waits for the window to move.
        for i in 18..MOST_PER_MINUTE {
            desk.admit(&invoke(&format!("q{i}"), "read_tab", ""), ON, now).unwrap();
            desk.finish(&format!("q{i}"));
        }
        assert_eq!(desk.admit(&invoke("late", "read_tab", ""), ON, now).err(), Some(Refusal::Busy));
        assert!(desk.admit(&invoke("late", "read_tab", ""), ON, now + Duration::from_secs(60)).is_ok());
    }

    #[test]
    fn old_ids_are_forgotten_only_after_many() {
        let now = Instant::now();
        let mut desk = Desk::default();
        for i in 0..=REMEMBERED {
            let id = format!("r{i}");
            desk.admit(&invoke(&id, "read_tab", ""), ON, now + Duration::from_secs(i as u64)).unwrap();
            desk.finish(&id);
        }
        let later = now + Duration::from_secs(10_000);
        assert_eq!(desk.admit(&invoke(&format!("r{REMEMBERED}"), "read_tab", ""), ON, later).err(), Some(Refusal::Duplicate));
        assert!(desk.admit(&invoke("r0", "read_tab", ""), ON, later).is_ok());
    }

    #[test]
    fn registration_lists_every_tool_and_the_hash() {
        let body = registration("0.2.3");
        let commands = body["capabilities"]["hatch_app_commands"].as_object().unwrap();
        assert_eq!(commands.len(), METHODS.len());
        assert!(commands.keys().all(|k| method(k).is_some()));
        assert_eq!(body["version"], format!("0.2.3+{}", tools_hash()));
        assert!(rejected(&json!({"accepted_hatch_app_commands": 16, "rejected_ids": []})).is_empty());
        assert_eq!(rejected(&json!({"accepted_hatch_app_commands": 15, "rejected_ids": ["muse_client.screenshot"]})), ["muse_client.screenshot"]);
        assert_eq!(rejected(&json!({"accepted_hatch_app_commands": 0, "rejected_ids": []})).len(), METHODS.len());
    }
}
