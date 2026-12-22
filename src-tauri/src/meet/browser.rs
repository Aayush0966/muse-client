// The window that sits in the meeting: the user's own Chrome or Chromium, with
// a profile of its own (no logins, no history) and the meeting's sound devices.
// The app's web engine cannot make calls. The window stays visible, so the
// user can always see it and step in. It is steered over a private pipe, never
// a network port another program could reach, and it closes when the app does.
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

use super::sound;

const PAGE: &str = include_str!("page.js");
const BROWSERS: &[&str] =
    &["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "brave-browser", "microsoft-edge-stable", "microsoft-edge"];

pub(super) fn find() -> Option<&'static str> {
    BROWSERS.iter().copied().find(|b| sound::installed(b))
}

/// Where the page is on its way into the call.
#[derive(Deserialize, Debug, PartialEq, Default)]
pub(super) struct Step {
    /// lobby, waiting, in, over, refused or signin.
    pub(super) at: String,
    #[serde(default)]
    pub(super) note: String,
    #[serde(default)]
    pub(super) title: String,
    /// Someone in the call muted Muse.
    #[serde(default)]
    pub(super) muted: bool,
}

pub(super) struct Browser {
    child: Child,
    /// None when the user joins by hand: then nothing steers the window.
    pipe: Option<Pipe>,
}

struct Pipe {
    to: ChildStdin,
    from: mpsc::UnboundedReceiver<Value>,
    next: u64,
    /// The meeting page, once attached.
    page: Option<String>,
}

impl Pipe {
    async fn call(&mut self, method: &str, params: Value, page: bool) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let mut message = json!({"id": id, "method": method, "params": params});
        if page {
            message["sessionId"] = json!(self.page);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.to.write_all(&bytes).await.map_err(|_| "the meeting window was closed".to_string())?;
        let answer = async {
            while let Some(message) = self.from.recv().await {
                if message["id"] == json!(id) {
                    return match message.get("error") {
                        Some(error) => Err(error["message"].as_str().unwrap_or("the meeting window refused").to_string()),
                        None => Ok(message["result"].clone()),
                    };
                }
            }
            Err("the meeting window was closed".into())
        };
        tokio::time::timeout(Duration::from_secs(12), answer).await.map_err(|_| "the meeting window did not answer".to_string())?
    }

    async fn attach(&mut self) -> Result<(), String> {
        let targets = self.call("Target.getTargets", json!({}), false).await?;
        let page = targets["targetInfos"]
            .as_array()
            .and_then(|all| all.iter().find(|t| t["type"] == "page"))
            .and_then(|t| t["targetId"].as_str())
            .ok_or("the meeting window has no page yet")?
            .to_string();
        let attached = self.call("Target.attachToTarget", json!({"targetId": page, "flatten": true}), false).await?;
        self.page = attached["sessionId"].as_str().map(String::from);
        Ok(())
    }
}

impl Browser {
    pub(super) async fn open(profile: &Path, url: &str, by_hand: bool, more: &[&str]) -> Result<Browser, String> {
        let program = find().ok_or("install Google Chrome or Chromium: the meeting opens in it")?;
        std::fs::create_dir_all(profile).map_err(|e| e.to_string())?;
        let mut command = Command::new("sh");
        // Chrome reads its pipe on descriptor 3 and answers on 4.
        command.args(["-c", if by_hand { "exec \"$@\" </dev/null >/dev/null" } else { "exec \"$@\" 3<&0 4>&1 </dev/null >/dev/null" }, "sh", program]);
        if !by_hand {
            command.arg("--remote-debugging-pipe");
        }
        let mut child = command
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--window-size=1000,720"])
            .arg("--autoplay-policy=no-user-gesture-required")
            .args(more)
            .arg(format!("--app={url}"))
            .env("PULSE_SINK", sound::HEARS)
            .env("PULSE_SOURCE", sound::MIC)
            .env("PULSE_PROP", sound::MARK)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("could not open {program}: {e}"))?;
        let (to, from) = (child.stdin.take().ok_or("no pipe")?, child.stdout.take().ok_or("no pipe")?);
        if by_hand {
            return Ok(Browser { child, pipe: None });
        }
        let (send, receive) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(async move {
            let mut from = BufReader::new(from);
            let mut buffer = Vec::new();
            while matches!(from.read_until(0, &mut buffer).await, Ok(n) if n > 0) {
                if buffer.last() == Some(&0) {
                    buffer.pop();
                }
                let message = serde_json::from_slice(&buffer).unwrap_or(Value::Null);
                buffer.clear();
                if send.send(message).is_err() {
                    break;
                }
            }
        });
        let mut pipe = Pipe { to, from: receive, next: 0, page: None };
        // The microphone only (it is Muse's voice); camera, notifications and
        // everything else are refused without a question.
        let origin = url::Url::parse(url).map_err(|e| e.to_string())?.origin().ascii_serialization();
        pipe.call("Browser.grantPermissions", json!({"origin": origin, "permissions": ["audioCapture"]}), false).await?;
        Ok(Browser { child, pipe: Some(pipe) })
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id().unwrap_or(0)
    }

    /// False once the user has closed the window.
    pub(super) fn open_now(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// One step towards the call (page.js). None when joining by hand.
    pub(super) async fn step(&mut self, name: &str, talk: bool, leave: bool) -> Result<Option<Step>, String> {
        let Some(pipe) = self.pipe.as_mut() else { return Ok(None) };
        if pipe.page.is_none() {
            pipe.attach().await?;
        }
        let want = json!({"name": name, "talk": talk, "leave": leave});
        let script = json!({"expression": format!("({})({want})", PAGE.trim_end()), "returnByValue": true});
        let answer = match pipe.call("Runtime.evaluate", script, true).await {
            Ok(answer) => answer,
            // The page was replaced: find it again next time.
            Err(error) => {
                pipe.page = None;
                return Err(error);
            }
        };
        let text = answer["result"]["value"].as_str().ok_or_else(|| {
            format!("the meeting page could not be read: {}", answer["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("no answer"))
        })?;
        serde_json::from_str(text).map(Some).map_err(|e| e.to_string())
    }

    /// Run something else in the page, as the people in a call would.
    #[cfg(test)]
    pub(super) async fn script(&mut self, code: &str) -> Result<Value, String> {
        self.pipe.as_mut().ok_or("no page")?.call("Runtime.evaluate", json!({"expression": code}), true).await
    }

    pub(super) async fn close(mut self) {
        if let Some(pipe) = self.pipe.as_mut() {
            let _ = tokio::time::timeout(Duration::from_secs(2), pipe.call("Browser.close", json!({}), false)).await;
        }
        if tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}

/// The link to open for what the user pasted: a Meet address or just its code.
pub(super) fn link(raw: &str) -> Result<String, String> {
    let wrong = || "paste a Google Meet link, such as meet.google.com/abc-defg-hij".to_string();
    let raw = raw.trim();
    let raw = raw.strip_prefix("https://").or(raw.strip_prefix("http://")).unwrap_or(raw);
    let path = match raw.split_once('/') {
        Some((host, path)) if host.eq_ignore_ascii_case("meet.google.com") => path,
        Some(_) => return Err(wrong()),
        None => raw,
    };
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    let code = path.strip_prefix("lookup/").unwrap_or(path);
    let known = code.len() >= 6 && code.len() <= 60 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    // A bare code must look like one, so a stray word does not open a call.
    let shape: Vec<usize> = code.split('-').map(str::len).collect();
    if !known || (path == code && shape != [3, 4, 3]) {
        return Err(wrong());
    }
    Ok(format!("https://meet.google.com/{path}?hl=en"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_meet_links_open() {
        let ok = "https://meet.google.com/abc-defg-hij?hl=en";
        for raw in ["abc-defg-hij", "meet.google.com/abc-defg-hij", " https://meet.google.com/abc-defg-hij?authuser=0#x "] {
            assert_eq!(link(raw).unwrap(), ok, "{raw}");
        }
        assert_eq!(link("https://meet.google.com/lookup/weekly1").unwrap(), "https://meet.google.com/lookup/weekly1?hl=en");
        for raw in ["", "hello", "https://evil.com/abc-defg-hij", "https://meet.google.com.evil.com/abc-defg-hij", "meet.google.com/", "https://meet.google.com/abc-defg-hij\" --x", "file:///etc/passwd"] {
            assert!(link(raw).is_err(), "{raw}");
        }
    }
}
