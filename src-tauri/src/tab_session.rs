// Opt-in grant to ONE current Tauri webview and ONE origin. Never enumerates
// account profiles, runs caller scripts, exports cookies, or touches another app.
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Webview};
use url::Url;

#[derive(Clone)]
struct Grant {
    tab: String,
    origin: String,
    until: Instant,
    id: u64,
}
#[derive(Default)]
pub(crate) struct Sessions(Mutex<(u64, Option<Grant>)>);

pub(crate) fn requested() -> bool {
    std::env::var("MUSE_CLIENT_GADGET").as_deref() == Ok("tab-session")
}
pub(crate) fn permitted(u: &Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && matches!(u.host(), Some(url::Host::Domain(s)) if s.contains('.') &&
          !s.ends_with('.') && ![".localhost",".local",".lan",".internal",".home.arpa"].iter().any(|x|s.ends_with(x)))
}
fn active(app: &AppHandle) -> Result<String, &'static str> {
    let state = app.state::<super::AppState>();
    let id = state
        .active_id
        .lock()
        .map_err(|_| "Could not read tab state")?
        .clone();
    // The tab on screen in the active pane: its chat or a page tab.
    id.map(|account| super::pages::shown_tab(app, &account)).ok_or("No selected tab")
}
fn url_for(app: &AppHandle, id: &str) -> Result<(Webview, Url), &'static str> {
    let w = super::webview_for(app, id).map_err(|_| "Tab closed")?;
    let u = w.url().map_err(|_| "Tab has no readable URL")?;
    if !permitted(&u) {
        return Err("This is not a public HTTPS browser origin");
    }
    Ok((w, u))
}
fn same(g: &Grant, id: &str, url: &Url) -> bool {
    Instant::now() < g.until
        && id == g.tab
        && permitted(url)
        && url.origin().ascii_serialization() == g.origin
}
#[tauri::command]
pub(crate) fn gadget_session(
    app: AppHandle,
    webview: Webview,
    action: String,
) -> Result<Value, &'static str> {
    let u = webview.url().map_err(|_| "Sidebar URL unavailable")?;
    if webview.label() != "main"
        || !matches!(
            (u.scheme(), u.host_str(), u.port()),
            ("tauri", Some("localhost"), None) | ("http", Some("localhost"), Some(1420))
        )
    {
        return Err("Only the local Muse sidebar can grant access");
    }
    if !requested() {
        return Ok(json!({"available":false,"running":false}));
    }
    let state = app.state::<Sessions>();
    let mut s = state.0.lock().map_err(|_| "Could not read session state")?;
    match action.as_str() {
        "stop" => {
            s.1 = None;
        }
        "start" => {
            let tab = active(&app)?;
            let (_, url) = url_for(&app, &tab)?;
            s.0 += 1;
            s.1 = Some(Grant {
                tab,
                origin: url.origin().ascii_serialization(),
                until: Instant::now() + Duration::from_secs(600),
                id: s.0,
            });
        }
        "status" => {}
        _ => return Err("Unknown session action"),
    }
    let g = s.1.as_ref().filter(|g| g.until > Instant::now());
    Ok(json!({"available":true,"running":g.is_some(),"origin":g.map(|v|&v.origin)}))
}
fn check(app: &AppHandle, expected: Option<u64>) -> Result<(Grant, Webview, Url), &'static str> {
    let state = app.state::<Sessions>();
    let grant = state
        .0
        .lock()
        .map_err(|_| "Could not read session state")?
        .1
        .clone()
        .ok_or("The laptop user has not shared a tab")?;
    if expected.is_some_and(|e| e != grant.id) {
        return Err("Session changed while waiting");
    }
    let (w, u) = url_for(app, &grant.tab)?;
    if !same(&grant, &active(app)?, &u) {
        return Err("Session expired, tab was switched, or origin changed");
    }
    Ok((grant, w, u))
}
fn safe_local_approval(origin: &str, op: &str, label: &str, draft: &str) -> bool {
    // Fixed executable, no shell/markup. Killing or closing the dialog denies.
    let label: String = label
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    let draft: String = draft
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect();
    let prompt = format!("Let Muse {op} on {origin}?\nTarget: {label}\n{draft}");
    std::process::Command::new("/usr/bin/zenity")
        .args([
            "--question",
            "--no-markup",
            "--timeout=20",
            "--title=Muse tab action",
            "--ok-label=Allow once",
            "--cancel-label=Deny",
            "--text",
            &prompt,
        ])
        .status()
        .is_ok_and(|v| v.success())
}
fn dom(w: &Webview, u: &Url, data: Value) -> Result<Value, &'static str> {
    const JS: &str = include_str!("tab_session.js");
    let (tx, rx) = mpsc::sync_channel(1);
    let location = json!(u.as_str());
    w.eval_with_callback(format!("({JS})({location}, {data})"), move |raw| {
        let _ = tx.try_send(raw);
    })
    .map_err(|_| "Could not run the bundled browser action")?;
    let raw = rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "Webview did not respond")?;
    if raw.len() > 30_000 {
        return Err("Response exceeds tab limit");
    }
    let mut v: Value = serde_json::from_str(&raw).map_err(|_| "Invalid webview result")?;
    if let Some(s) = v.as_str() {
        v = serde_json::from_str(s).map_err(|_| "Invalid webview result")?;
    }
    if !v.is_object() || v.get("error").is_some() {
        return Err("Page or control changed, or the action is not supported");
    }
    Ok(v)
}
fn obj(v: &Value, fields: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|f| o.contains_key(*f)))
}
fn run(app: &AppHandle, name: &str, args: &Value) -> Result<Value, &'static str> {
    // A single atomic opt-in grant is validated before every local operation.
    let (g, w, u) = check(app, None)?;
    let fields: &[&str] = match name {
        "get_active_tab" | "read_tab" => &[],
        "navigate_tab" => &["url"],
        "scroll_tab" => &["pixels"],
        "click_tab" => &["label"],
        "type_tab" => &["label", "text"],
        _ => return Err("Unknown tool"),
    };
    if !obj(args, fields) {
        return Err("Invalid tool arguments");
    }
    let payload = match name {
        "get_active_tab" => json!({"origin":g.origin}),
        "read_tab" => dom(&w, &u, json!({"op":"read"}))?,
        // Safeguard: Muse never loads a URL into the shared (current) tab,
        // which may be the user's chat. Sites open in a new tab through the
        // bridge's /navigate instead.
        "navigate_tab" => {
            return Err("Muse never navigates the current tab; open the site in a new tab");
        }
        "scroll_tab" => {
            let n = args["pixels"]
                .as_i64()
                .filter(|n| (-2000..=2000).contains(n))
                .ok_or("Pixels must be -2000 to 2000")?;
            dom(&w, &u, json!({"op":"scroll","pixels":n}))?
        }
        "click_tab" | "type_tab" => {
            let label = args["label"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 150 && !s.chars().any(char::is_control))
                .ok_or("Choose an exact control label")?;
            let is_click = name == "click_tab";
            let text = if is_click {
                ""
            } else {
                args["text"]
                    .as_str()
                    .filter(|s| s.len() <= 300 && !s.chars().any(char::is_control))
                    .ok_or("Only short plain text can be typed")?
            };
            let before = dom(
                &w,
                &u,
                json!({"op":"target","label":label,"click":is_click}),
            )?;
            super::notify::tab(app, "Muse needs your OK", "A dialog is waiting for your answer.", &g.tab);
            if !safe_local_approval(
                &g.origin,
                if is_click { "click" } else { "type" },
                label,
                text,
            ) {
                return Err("Laptop user did not approve");
            }
            let (_, now, current) = check(app, Some(g.id))?;
            if current != u {
                return Err("Page changed during approval");
            }
            dom(
                &now,
                &current,
                json!({"op":if is_click {"click"} else {"type"},"label":label,"text":text,"target":before}),
            )?
        }
        _ => return Err("Unknown tool"),
    };
    // Do not return page contents if the grant expired while collecting them.
    check(app, Some(g.id))?;
    Ok(payload)
}
pub(crate) fn handle(app: &AppHandle, mut s: UnixStream) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_millis(550)))?;
    s.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut data = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(650);
    let mut buf = [0; 1024];
    while data.len() <= 4096 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        s.set_read_timeout(Some(remaining))?;
        let n = s.read(&mut buf)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
    }
    if data.len() > 4096 {
        return Ok(());
    }
    let reply = match serde_json::from_slice::<Value>(&data) {
        Ok(v) if obj(&v, &["name", "params"]) => {
            match run(app, v["name"].as_str().unwrap_or(""), &v["params"]) {
                Ok(p) => json!({"ok":true,"payload":p}),
                Err(e) => json!({"ok":false,"error":e}),
            }
        }
        _ => json!({"ok":false,"error":"Malformed tab request"}),
    };
    s.write_all(format!("{reply}\n").as_bytes())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_one_tab_one_origin_and_expire() {
        let g = Grant {
            tab: "a".into(),
            origin: "https://example.com".into(),
            until: Instant::now() + Duration::from_secs(15),
            id: 1,
        };
        assert!(same(
            &g,
            "a",
            &Url::parse("https://example.com/next").unwrap()
        ));
        assert!(!same(
            &g,
            "b",
            &Url::parse("https://example.com/next").unwrap()
        ));
        assert!(!same(
            &g,
            "a",
            &Url::parse("https://another.example.net").unwrap()
        ));
        assert!(!same(&g, "a", &Url::parse("file:///tmp/example").unwrap()));
        assert!(!same(
            &g,
            "a",
            &Url::parse("https://example.com:8443").unwrap()
        ));
        assert!(!same(
            &Grant {
                until: Instant::now(),
                ..g
            },
            "a",
            &Url::parse("https://example.com").unwrap()
        ));
    }
}
