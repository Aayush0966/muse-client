// Desktop tools: Muse sees and drives the real desktop (native apps like
// Vesktop, file pickers, dialogs) in Work chats only, when the user turned
// Desktop access on in Settings (off by default). Every action asks the
// user first, showing exactly what will happen; "Always allow" is per tool
// and per account, and a chat set to "Approve all" skips the question.
// Linux/Wayland only for now: grim (screenshot), hyprctl (windows),
// wtype (keyboard), ydotool (mouse). Every call is logged for the Debugger.
use serde_json::Value;
use tauri::AppHandle;

use crate::approvals::ApprovalMode;

/// Tool names, as the skill file lists them. `desktop_help` gives the rest.
pub(crate) const TOOLS: &[(&str, &str)] = &[
    ("desktop_help", "arguments of these desktop tools"),
    ("desktop_screenshot", "screenshot the desktop or one region (asks the user)"),
    ("desktop_windows", "list open windows with class, title, workspace, position"),
    ("desktop_focus", "bring a window to the front (asks the user)"),
    ("desktop_click", "move the mouse and click at x,y (asks the user)"),
    ("desktop_type", "type text into the focused window (asks the user)"),
    ("desktop_key", "press a key or combo like ctrl+k or Return (asks the user)"),
];

const HELP: &str = r#"Desktop tools (Work mode only, and only when the user turned Desktop access on in Settings). These drive the real desktop: native apps, file pickers, dialogs. Prefer browser and computer tools when they can do the job; desktop control steals focus and is coordinate-based, so screenshot before and after acting to verify.

| tool | arguments |
|---|---|
| desktop_screenshot | x?, y?, width?, height? (a region; omit for the whole desktop) |
| desktop_windows | (lists class, title, workspace, position, size, address) |
| desktop_focus | address (from desktop_windows) or match (class/title substring) |
| desktop_click | x, y; button? (left/right/middle); double? |
| desktop_type | text (up to 2000 characters) |
| desktop_key | key ("Return", "Escape", "ctrl+k", "alt+Tab", "super+d"…) |

Every action asks the user first, who sees exactly what will happen (unless they chose Always allow for that tool, or the chat is set to Approve all). Coordinates are global desktop pixels, as desktop_windows and screenshots show them. The mouse needs ydotool installed and its daemon running; if it is missing the error says how to fix it."#;

/// Relay image cap is 900 KiB of base64; stay under it.
const MOST_IMAGE_BYTES: usize = 620 * 1024;
const MAX_TYPE: usize = 2_000;

pub(crate) fn is_tool(name: &str) -> bool {
    TOOLS.iter().any(|(n, _)| *n == name)
}

fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// Session environment the helper programs need. The app usually inherits
/// it, but a launch from a bare environment may not have it, so derive
/// what is missing from the runtime dir.
fn session_env() -> Vec<String> {
    let uid = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1)).map(String::from))
        .unwrap_or_else(|| "1000".into());
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{uid}"));
    let mut env = vec![format!("XDG_RUNTIME_DIR={runtime}")];
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        if let Ok(entries) = std::fs::read_dir(&runtime) {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("wayland-") && !n.ends_with(".lock"))
                .collect();
            names.sort();
            if let Some(name) = names.first() {
                env.push(format!("WAYLAND_DISPLAY={name}"));
            }
        }
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        if let Ok(entries) = std::fs::read_dir(format!("{runtime}/hypr")) {
            let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            if let Some(name) = names.last() {
                env.push(format!("HYPRLAND_INSTANCE_SIGNATURE={name}"));
            }
        }
    }
    env
}

/// Run a helper program with the session environment. Missing program is
/// reported with the install hint for it.
fn helper(program: &str, args: &[String]) -> Result<String, String> {
    let mut argv: Vec<String> = session_env();
    argv.push(program.to_string());
    argv.extend(args.iter().cloned());
    let run = crate::run_program_in("env".into(), argv, Some(30), &[0], Some(std::env::temp_dir()));
    tauri::async_runtime::block_on(run).map_err(|e| {
        if e.contains("No such file or directory") || e.contains("failed to run") {
            format!("{program} is not installed or not on PATH. {e}")
        } else {
            e
        }
    })
}

fn confirm(app: &AppHandle, account: &str, tool: &str, title: &str, detail: &str, mode: ApprovalMode) -> Result<(), String> {
    let preset = mode == ApprovalMode::All || crate::agents::always_allowed(app, account, tool);
    match crate::approvals::ask(app, Some(account), title, detail, Some(tool), preset) {
        Ok(true) => Ok(()),
        Ok(false) => Err("the user said no, or did not answer within two minutes".into()),
        Err(e) => Err(e),
    }
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// One window as desktop_windows lists it.
#[derive(Debug, PartialEq)]
struct Window {
    address: String,
    class: String,
    title: String,
    workspace: i64,
    at: (i64, i64),
    size: (i64, i64),
}

fn parse_windows(clients: &Value) -> Vec<Window> {
    let pair = |v: &Value| (v[0].as_i64().unwrap_or(0), v[1].as_i64().unwrap_or(0));
    clients
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|c| c["mapped"].as_bool().unwrap_or(true))
                .map(|c| Window {
                    address: c["address"].as_str().unwrap_or_default().to_string(),
                    class: c["class"].as_str().unwrap_or_default().to_string(),
                    title: c["title"].as_str().unwrap_or_default().to_string(),
                    workspace: c["workspace"]["id"].as_i64().unwrap_or(0),
                    at: pair(&c["at"]),
                    size: pair(&c["size"]),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn windows() -> Result<Vec<Window>, String> {
    let text = helper("hyprctl", &["clients".into(), "-j".into()])?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("hyprctl clients: {e}"))?;
    Ok(parse_windows(&value))
}

/// "ctrl+shift+k" / "Return" as wtype arguments.
fn key_args(combo: &str) -> Result<Vec<String>, String> {
    let parts: Vec<&str> = combo.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let Some((key, mods)) = parts.split_last() else {
        return Err("give a key, like \"Return\" or \"ctrl+k\"".into());
    };
    let modifier = |m: &str| -> Result<&'static str, String> {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Ok("ctrl"),
            "alt" => Ok("alt"),
            "shift" => Ok("shift"),
            "super" | "win" | "meta" | "cmd" => Ok("win"),
            other => Err(format!("unknown modifier \"{other}\" (ctrl, alt, shift, super)")),
        }
    };
    let key = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => "Return".to_string(),
        "esc" | "escape" => "Escape".to_string(),
        "space" => "space".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "BackSpace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" | "page_up" => "Prior".to_string(),
        "pagedown" | "page_down" => "Next".to_string(),
        _ if key.chars().count() == 1 => key.to_string(),
        _ if key.len() <= 20 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => key.to_string(),
        _ => return Err(format!("\"{key}\" is not a key name I know")),
    };
    let mut args = Vec::new();
    let mut pressed = Vec::new();
    for m in mods {
        let m = modifier(m)?;
        args.extend(["-M".to_string(), m.to_string()]);
        pressed.push(m);
    }
    args.extend(["-k".to_string(), key]);
    for m in pressed.iter().rev() {
        args.extend(["-m".to_string(), m.to_string()]);
    }
    Ok(args)
}

fn screenshot(request: &Value) -> Result<(String, Option<String>), String> {
    let region = match (request["x"].as_i64(), request["y"].as_i64(), request["width"].as_i64(), request["height"].as_i64()) {
        (Some(x), Some(y), Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{x},{y} {w}x{h}")),
        (None, None, None, None) => None,
        _ => return Err("a region needs x, y, width and height together".into()),
    };
    let path = std::env::temp_dir().join(format!("muse-desktop-{}.jpg", std::process::id()));
    let mut last = String::new();
    // Full quality first; smaller only if the picture would not fit.
    for (quality, scale) in [(75, None), (45, None), (60, Some("0.5"))] {
        let mut args = vec!["-t".to_string(), "jpeg".to_string(), "-q".to_string(), quality.to_string()];
        if let Some(scale) = scale {
            args.extend(["-s".to_string(), scale.to_string()]);
        }
        if let Some(region) = &region {
            args.extend(["-g".to_string(), region.clone()]);
        }
        args.push(path.to_string_lossy().into_owned());
        helper("grim", &args).map_err(|e| format!("screenshot failed: {e}"))?;
        let bytes = std::fs::read(&path).map_err(|e| format!("screenshot file: {e}"))?;
        if bytes.len() <= MOST_IMAGE_BYTES {
            let what = region.as_deref().map(|r| format!("region {r}")).unwrap_or_else(|| "whole desktop".into());
            return Ok((format!("screenshot of {what}, {} KiB jpeg{}", bytes.len() / 1024, if scale.is_some() { ", scaled 0.5" } else { "" }), Some(base64(&bytes))));
        }
        last = format!("{} KiB", bytes.len() / 1024);
    }
    let _ = std::fs::remove_file(&path);
    Err(format!("screenshot is still {last} at low quality; ask for a smaller region (x, y, width, height)"))
}

/// Do one desktop tool request. Blocks (questions wait for the user).
/// Returns the text and, for a screenshot, the base64 image.
pub(crate) fn run(app: &AppHandle, account: &str, request: &Value, work: bool, mode: ApprovalMode) -> Result<(String, Option<String>), String> {
    let name = request["tool"].as_str().unwrap_or_default().to_string();
    let result = if !work {
        Err("desktop tools work in Work mode only; the user can switch this chat to Work".to_string())
    } else if !crate::agents::settings(app).desktop_access {
        Err("Desktop access is off. The user can turn it on in Settings (Desktop access).".to_string())
    } else if !cfg!(target_os = "linux") {
        Err("desktop tools are Linux/Wayland only for now".to_string())
    } else {
        act(app, account, &name, request, mode)
    };
    let outcome = match &result {
        Ok(_) => "done".to_string(),
        Err(e) => format!("refused or failed: {}", short(e, 160)),
    };
    crate::debug::action(&format!("desktop {} {name}: {outcome}", crate::account_label(app, account)));
    result
}

fn act(app: &AppHandle, account: &str, name: &str, request: &Value, mode: ApprovalMode) -> Result<(String, Option<String>), String> {
    let text = |key: &str| request[key].as_str().ok_or_else(|| format!("give \"{key}\""));
    match name {
        "desktop_help" => Ok((HELP.to_string(), None)),
        "desktop_screenshot" => {
            confirm(app, account, name, "Muse wants a desktop screenshot", "It will see everything on the screen (or the region it asked for).", mode)?;
            screenshot(request)
        }
        "desktop_windows" => {
            let list = windows()?;
            let active = helper("hyprctl", &["activewindow".into(), "-j".into()])
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v["address"].as_str().map(String::from))
                .unwrap_or_default();
            let mut out = format!("{} windows\n", list.len());
            for w in &list {
                out.push_str(&format!(
                    "{} {} | {} | workspace {} | at {},{} size {}x{} | {}\n",
                    if w.address == active { "*" } else { "-" },
                    w.class,
                    short(&w.title, 80),
                    w.workspace,
                    w.at.0,
                    w.at.1,
                    w.size.0,
                    w.size.1,
                    w.address
                ));
            }
            Ok((out, None))
        }
        "desktop_focus" => {
            let list = windows()?;
            let found = if let Some(address) = request["address"].as_str() {
                list.iter().find(|w| w.address == address)
            } else if let Some(m) = request["match"].as_str() {
                let m = m.to_ascii_lowercase();
                list.iter().find(|w| w.class.to_ascii_lowercase().contains(&m) || w.title.to_ascii_lowercase().contains(&m))
            } else {
                return Err("give \"address\" (from desktop_windows) or \"match\"".into());
            };
            let Some(w) = found else {
                return Err("no open window matches; list them with desktop_windows".into());
            };
            confirm(
                app,
                account,
                name,
                "Muse wants to focus a window",
                &format!("{} | {} (workspace {})\nThis switches your view to it.", w.class, w.title, w.workspace),
                mode,
            )?;
            // Lua config first, legacy syntax as fallback.
            let lua = format!("hl.dsp.focus({{window=\"address:{}\"}})", w.address);
            if helper("hyprctl", &["dispatch".into(), lua]).is_err() {
                helper("hyprctl", &["dispatch".into(), "focuswindow".into(), format!("address:{}", w.address)])?;
            }
            Ok((format!("focused {} | {}", w.class, w.title), None))
        }
        "desktop_click" => {
            let (Some(x), Some(y)) = (request["x"].as_i64(), request["y"].as_i64()) else {
                return Err("give \"x\" and \"y\"".into());
            };
            let button = request["button"].as_str().unwrap_or("left");
            let code = match button {
                "left" => "0xC0",
                "right" => "0xC1",
                "middle" => "0xC2",
                other => return Err(format!("button \"{other}\" is not left, right or middle")),
            };
            let double = request["double"].as_bool().unwrap_or(false);
            confirm(
                app,
                account,
                name,
                "Muse wants to click on your desktop",
                &format!("{}{} click at {x},{y}", if double { "double " } else { "" }, button),
                mode,
            )?;
            let ydotool = |args: Vec<String>| {
                helper("ydotool", &args).map_err(|e| {
                    if e.contains("not installed") {
                        "ydotool is not installed, so the mouse cannot move. Install it (sudo pacman -S ydotool), enable its daemon (systemctl --user enable --now ydotool), and make sure your user can write /dev/uinput (input group).".to_string()
                    } else if e.contains("socket") || e.contains("connect") {
                        format!("ydotool daemon is not reachable: {e}. Start it with systemctl --user enable --now ydotool.")
                    } else {
                        e
                    }
                })
            };
            ydotool(vec!["mousemove".into(), "--absolute".into(), "-x".into(), x.to_string(), "-y".into(), y.to_string()])?;
            let mut click = vec!["click".to_string()];
            if double {
                click.extend(["--repeat".to_string(), "2".to_string(), "--next-delay".to_string(), "120".to_string()]);
            }
            click.push(code.to_string());
            ydotool(click)?;
            Ok((format!("clicked {button} at {x},{y}{}", if double { " (double)" } else { "" }), None))
        }
        "desktop_type" => {
            let text = text("text")?;
            if text.chars().count() > MAX_TYPE {
                return Err(format!("text is longer than {MAX_TYPE} characters; type it in parts"));
            }
            confirm(app, account, name, "Muse wants to type on your desktop", &format!("Into the focused window:\n{}", short(text, 400)), mode)?;
            helper("wtype", &["--".into(), text.to_string()])?;
            Ok((format!("typed {} characters", text.chars().count()), None))
        }
        "desktop_key" => {
            let combo = text("key")?;
            let args = key_args(combo)?;
            confirm(app, account, name, "Muse wants to press a key", &format!("Key: {combo}"), mode)?;
            helper("wtype", &args)?;
            Ok((format!("pressed {combo}"), None))
        }
        _ => Err(format!("there is no desktop tool named {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_combos_become_wtype_args() {
        assert_eq!(key_args("Return").unwrap(), ["-k", "Return"]);
        assert_eq!(key_args("enter").unwrap(), ["-k", "Return"]);
        assert_eq!(key_args("ctrl+k").unwrap(), ["-M", "ctrl", "-k", "k", "-m", "ctrl"]);
        assert_eq!(
            key_args("ctrl+shift+Tab").unwrap(),
            ["-M", "ctrl", "-M", "shift", "-k", "Tab", "-m", "shift", "-m", "ctrl"]
        );
        assert_eq!(key_args("super+d").unwrap(), ["-M", "win", "-k", "d", "-m", "win"]);
        assert!(key_args("hyper+x").is_err());
        assert!(key_args("").is_err());
        assert!(key_args("ctrl+").is_ok(), "trailing plus is just ctrl alone as key name ctrl");
    }

    #[test]
    fn windows_parse_from_hyprctl_json() {
        let clients = json!([
            {"address":"0xabc","class":"vesktop","title":"Discord","workspace":{"id":4},"at":[21,60],"size":[1878,999],"mapped":true},
            {"address":"0xdef","class":"ghost","title":"hidden","workspace":{"id":1},"at":[0,0],"size":[10,10],"mapped":false}
        ]);
        let list = parse_windows(&clients);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].class, "vesktop");
        assert_eq!(list[0].workspace, 4);
        assert_eq!(list[0].at, (21, 60));
        assert!(parse_windows(&json!(null)).is_empty());
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
