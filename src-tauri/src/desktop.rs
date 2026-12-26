// Desktop tools: Muse sees and drives the real desktop (native apps like
// Vesktop, file pickers, dialogs) in Work chats only, when the user turned
// Desktop access on in Settings (off by default). Every action asks the
// user first, showing exactly what will happen; "Always allow" is per tool
// and per account, and a chat set to "Approve all" skips the question.
// Linux/Wayland only for now: grim (screenshot), hyprctl (windows),
// AT-SPI (named controls), wtype (keyboard), wayland_pointer (mouse).
// Every call is logged for the Debugger.
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use serde_json::Value;
use tauri::AppHandle;

use crate::approvals::ApprovalMode;

/// Tool names, as the skill file lists them. `desktop_help` gives the rest.
pub(crate) const TOOLS: &[(&str, &str)] = &[
    ("desktop_help", "arguments of these desktop tools"),
    ("desktop_screenshot", "screenshot a window, region, or desktop (asks the user)"),
    ("desktop_windows", "list open windows with class, title, workspace, position"),
    ("desktop_controls", "list accessible buttons and fields of a window"),
    ("desktop_focus", "bring a window to the front (asks the user)"),
    ("desktop_click", "move the mouse and click or scroll at x,y (asks the user)"),
    ("desktop_type", "type text into the focused window (asks the user)"),
    ("desktop_key", "press a key or combo like ctrl+k or Return (asks the user)"),
];

const HELP: &str = r#"Desktop tools (Work mode only, and only when the user turned Desktop access on in Settings). These drive the real desktop: native apps, file pickers, dialogs. Prefer browser and computer tools when they can do the job; desktop control steals focus and is coordinate-based, so inspect controls or screenshot before and after acting to verify.

| tool | arguments |
|---|---|
| desktop_screenshot | focused? (true for active window), address? or match? (window crop, preferred), OR x, y, width, height (region), OR omit all for whole desktop |
| desktop_windows | (lists class, title, workspace, position, size, address) |
| desktop_controls | address? (from desktop_windows) or match? (class/title substring); omit for focused window. Returns accessible controls with logical center x,y and bounds |
| desktop_focus | address (from desktop_windows) or match (class/title substring) |
| desktop_click | x, y; button? (left/right/middle), double? OR scroll? (up/down/left/right), steps? (1-30, default 3) |
| desktop_type | text (up to 2000 characters) |
| desktop_key | key ("Return", "Escape", "ctrl+k", "alt+Tab", "super+d"…) |

Every action (screenshot, focus, click/scroll, type, key) asks the user first, who sees exactly what will happen (unless they chose Always allow for that tool, or the chat is set to Approve all). Coordinates are global Hyprland logical desktop pixels, as desktop_windows and desktop_controls report them. desktop_screenshot returns origin_x, origin_y, width, height, image_width, image_height, scale and the formula to map image pixels (px, py) to global desktop_click (x, y). Pointer actions use native Wayland zwlr_virtual_pointer_v1 (falling back to ydotool only if unavailable). Authentication/polkit windows and password fields are always refused: ask the user (attention/ask) instead."#;

/// Relay image cap is 900 KiB of base64; stay strictly under it.
const MOST_IMAGE_BYTES: usize = 620 * 1024;
const MAX_TYPE: usize = 2_000;
/// Strict sub-second timeout for AT-SPI control probing so hung apps never stall Tauri.
const ATSPI_HARD_TIMEOUT_MS: u64 = 850;
const ATSPI_SCAN_BUDGET_SECS: &str = "0.55";

static SHOT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Embedded read-only AT-SPI probe helper (runs in a bounded child process).
const ATSPI_PROBE_PY: &str = r#"import json, os, sys, time
out_fd = os.fdopen(os.dup(1), "w", buffering=1)
os.dup2(2, 1)

def emit(obj):
    print(json.dumps(obj), file=out_fd)

try:
    pid = int(sys.argv[1])
    win_class = sys.argv[2]
    win_title = sys.argv[3]
    budget = max(0.05, min(0.8, float(sys.argv[4])))
except Exception as e:
    emit({"ok": False, "reason": f"bad args: {e}"})
    sys.exit(0)

deadline = time.monotonic() + budget
try:
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi as A
except Exception as e:
    emit({"ok": False, "reason": f"gi.repository.Atspi unavailable: {e}"})
    sys.exit(0)

try:
    S = A.StateType
    A.init()
    A.set_timeout(200, 350)
    desktop = A.get_desktop(0)
    count = desktop.get_child_count() if desktop else 0
except Exception as e:
    emit({"ok": False, "reason": f"AT-SPI init failed: {e}"})
    sys.exit(0)

def pick_top(tops, title):
    for w in tops:
        try:
            if title and w.get_name() == title:
                return w
        except Exception:
            pass
    for w in tops:
        try:
            if w.get_state_set().contains(S.ACTIVE):
                return w
        except Exception:
            pass
    return tops[0] if len(tops) == 1 else None

root = None
for i in range(count):
    if time.monotonic() >= deadline:
        break
    try:
        app = desktop.get_child_at_index(i)
        if app is None or app.get_process_id() != pid:
            continue
        tops = [app.get_child_at_index(k) for k in range(min(app.get_child_count(), 40))]
        tops = [w for w in tops if w is not None]
        root = pick_top(tops, win_title)
        if root is not None:
            break
    except Exception:
        continue

if root is None and (win_title or win_class):
    cls_low = win_class.lower()
    for i in range(count):
        if time.monotonic() >= deadline:
            break
        try:
            app = desktop.get_child_at_index(i)
            if app is None:
                continue
            app_name = (app.get_name() or "").lower()
            tops = [app.get_child_at_index(k) for k in range(min(app.get_child_count(), 25))]
            tops = [w for w in tops if w is not None]
            for w in tops:
                try:
                    wname = w.get_name() or ""
                    if win_title and wname == win_title:
                        root = w
                        break
                    if cls_low and app_name and (cls_low == app_name or cls_low in app_name or app_name in cls_low):
                        if w.get_state_set().contains(S.ACTIVE) or len(tops) == 1:
                            root = w
                            break
                except Exception:
                    continue
            if root is not None:
                break
        except Exception:
            continue

root_box = None
if root is not None:
    try:
        rc = root.get_component_iface()
        if rc is not None:
            rb = rc.get_extents(A.CoordType.WINDOW)
            if rb.width > 0 and rb.height > 0:
                root_box = [int(rb.x), int(rb.y), int(rb.width), int(rb.height)]
    except Exception:
        root_box = None

INTERACTIVE_ROLES = {
    A.Role.PUSH_BUTTON, A.Role.TOGGLE_BUTTON, A.Role.CHECK_BOX, A.Role.RADIO_BUTTON,
    A.Role.MENU_ITEM, A.Role.CHECK_MENU_ITEM, A.Role.RADIO_MENU_ITEM, A.Role.LINK,
    A.Role.PAGE_TAB, A.Role.COMBO_BOX, A.Role.ENTRY, A.Role.TEXT, A.Role.SLIDER,
    A.Role.SPIN_BUTTON, A.Role.LIST_ITEM, A.Role.TREE_ITEM, A.Role.PASSWORD_TEXT,
}
SKIP_ROLES = {A.Role.FRAME, A.Role.LABEL, A.Role.WINDOW}

out = []
todo = [(root, 0)] if root is not None else []
seen = 0
while todo and len(out) < 90 and seen < 1500 and time.monotonic() < deadline:
    node, depth = todo.pop()
    seen += 1
    try:
        st = node.get_state_set()
        has = st.contains
        if has(S.DEFUNCT) or (not has(S.SHOWING) and depth > 1):
            continue
        role = node.get_role()
        role_name = (node.get_role_name() or "").strip().lower()
        password = (role == A.Role.PASSWORD_TEXT) or ("password" in role_name)
        editable = has(S.EDITABLE) or password
        focused = has(S.FOCUSED)
        act = node.get_action_iface()
        press = act is not None and node.get_n_actions() > 0
        if (editable or press or role in INTERACTIVE_ROLES) and has(S.SENSITIVE) and role not in SKIP_ROLES:
            comp = node.get_component_iface()
            if comp is not None:
                box = comp.get_extents(A.CoordType.WINDOW)
                name = " ".join((node.get_name() or node.get_description() or "").split())[:70]
                if box.width > 2 and box.height > 2 and (name or editable or focused):
                    out.append({
                        "role": "password" if password else (role_name or "control"),
                        "name": name,
                        "x": int(box.x),
                        "y": int(box.y),
                        "w": int(box.width),
                        "h": int(box.height),
                        "editable": bool(editable),
                        "password": bool(password),
                        "focused": bool(focused),
                    })
        if depth < 28 and not password:
            n_children = min(node.get_child_count(), 120)
            for i in reversed(range(n_children)):
                child = node.get_child_at_index(i)
                if child is not None:
                    todo.append((child, depth + 1))
    except Exception:
        continue

emit({"ok": True, "root": root_box, "controls": out})
"#;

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
pub(crate) fn session_env() -> Vec<String> {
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
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        let bus = format!("{runtime}/bus");
        if std::path::Path::new(&bus).exists() {
            env.push(format!("DBUS_SESSION_BUS_ADDRESS=unix:path={bus}"));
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

/// Run a read-only helper with a strict millisecond timeout (and scrubbed secret env).
fn run_bounded_ms(program: &str, args: &[String], timeout_ms: u64) -> Result<String, String> {
    let mut env_pairs = Vec::new();
    for entry in session_env() {
        if let Some((k, v)) = entry.split_once('=') {
            env_pairs.push((k.to_string(), v.to_string()));
        }
    }
    let program = program.to_string();
    let args = args.to_vec();
    let timeout = std::time::Duration::from_millis(timeout_ms);
    tauri::async_runtime::block_on(async move {
        let mut cmd = tokio::process::Command::new(&program);
        cmd.args(&args)
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_none_or(crate::secret_env) {
                cmd.env_remove(name);
            }
        }
        for (k, v) in env_pairs {
            cmd.env(k, v);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("{program} is not installed or failed to start: {e}"))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| format!("{program} timed out after {timeout_ms}ms"))?
            .map_err(|e| format!("{program} failed: {e}"))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(if stderr.trim().is_empty() {
                format!("{program} exited with status {}", output.status)
            } else {
                stderr.trim().to_string()
            })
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
#[derive(Debug, Clone, PartialEq)]
struct Window {
    address: String,
    class: String,
    initial_class: String,
    title: String,
    initial_title: String,
    pid: i64,
    workspace: i64,
    at: (i64, i64),
    size: (i64, i64),
    floating: bool,
    pinned: bool,
}

fn parse_window(c: &Value) -> Window {
    let pair = |v: &Value| (v[0].as_i64().unwrap_or(0), v[1].as_i64().unwrap_or(0));
    Window {
        address: c["address"].as_str().unwrap_or_default().to_string(),
        class: c["class"].as_str().unwrap_or_default().to_string(),
        initial_class: c["initialClass"].as_str().unwrap_or_default().to_string(),
        title: c["title"].as_str().unwrap_or_default().to_string(),
        initial_title: c["initialTitle"].as_str().unwrap_or_default().to_string(),
        pid: c["pid"].as_i64().unwrap_or(0),
        workspace: c["workspace"]["id"].as_i64().unwrap_or(0),
        at: pair(&c["at"]),
        size: pair(&c["size"]),
        floating: c["floating"].as_bool().unwrap_or(false),
        pinned: c["pinned"].as_bool().unwrap_or(false),
    }
}

fn parse_windows(clients: &Value) -> Vec<Window> {
    clients
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|c| c["mapped"].as_bool().unwrap_or(true) && !c["hidden"].as_bool().unwrap_or(false))
                .map(parse_window)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_active_window(value: &Value) -> Option<Window> {
    let w = parse_window(value);
    (!w.address.is_empty()).then_some(w)
}

fn windows() -> Result<Vec<Window>, String> {
    let text = helper("hyprctl", &["clients".into(), "-j".into()])?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("hyprctl clients: {e}"))?;
    Ok(parse_windows(&value))
}

fn active_window() -> Option<Window> {
    let text = helper("hyprctl", &["activewindow".into(), "-j".into()]).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    parse_active_window(&value)
}

/// One Hyprland output with logical bounds after scale and rotation transform.
#[derive(Debug, Clone, PartialEq)]
struct Monitor {
    name: String,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    scale: f64,
    active_workspace: i64,
    special_workspace: Option<i64>,
    focused: bool,
}

fn parse_monitors(monitors: &Value) -> Vec<Monitor> {
    monitors
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|m| !m["disabled"].as_bool().unwrap_or(false))
                .filter_map(|m| {
                    let raw_scale = m["scale"].as_f64().unwrap_or(1.0);
                    let scale = if raw_scale.is_finite() && raw_scale > 0.0 { raw_scale } else { 1.0 };
                    let phys_w = m["width"].as_f64().unwrap_or(0.0);
                    let phys_h = m["height"].as_f64().unwrap_or(0.0);
                    let rotated = m["transform"].as_i64().unwrap_or(0) % 2 != 0;
                    let (lw, lh) = if rotated {
                        (phys_h / scale, phys_w / scale)
                    } else {
                        (phys_w / scale, phys_h / scale)
                    };
                    let width = lw.round() as i64;
                    let height = lh.round() as i64;
                    if width <= 0 || height <= 0 {
                        return None;
                    }
                    let special = m["specialWorkspace"]["id"].as_i64().filter(|&id| id != 0);
                    Some(Monitor {
                        name: m["name"].as_str().unwrap_or_default().to_string(),
                        x: m["x"].as_i64().unwrap_or(0),
                        y: m["y"].as_i64().unwrap_or(0),
                        width,
                        height,
                        scale,
                        active_workspace: m["activeWorkspace"]["id"].as_i64().unwrap_or(0),
                        special_workspace: special,
                        focused: m["focused"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn monitors() -> Vec<Monitor> {
    helper("hyprctl", &["monitors".into(), "-j".into()])
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| parse_monitors(&v))
        .unwrap_or_default()
}

/// Logical desktop bounding box covering all active monitors: `(origin_x, origin_y, width, height)`.
fn desktop_bounds(monitors: &[Monitor]) -> Option<(i64, i64, i64, i64)> {
    if monitors.is_empty() {
        return None;
    }
    let min_x = monitors.iter().map(|m| m.x).min()?;
    let min_y = monitors.iter().map(|m| m.y).min()?;
    let max_x = monitors.iter().map(|m| m.x + m.width).max()?;
    let max_y = monitors.iter().map(|m| m.y + m.height).max()?;
    let (w, h) = (max_x - min_x, max_y - min_y);
    (w > 0 && h > 0).then_some((min_x, min_y, w, h))
}

fn visible_workspaces(monitors: &[Monitor]) -> Vec<i64> {
    let mut ids = Vec::new();
    for m in monitors {
        if m.active_workspace != 0 && !ids.contains(&m.active_workspace) {
            ids.push(m.active_workspace);
        }
        if let Some(sp) = m.special_workspace {
            if !ids.contains(&sp) {
                ids.push(sp);
            }
        }
    }
    ids
}

fn window_is_visible(w: &Window, visible_ws: &[i64], active_address: Option<&str>) -> bool {
    visible_ws.is_empty()
        || w.pinned
        || visible_ws.contains(&w.workspace)
        || active_address.is_some_and(|a| a.eq_ignore_ascii_case(&w.address))
}

fn find_window<'a>(
    list: &'a [Window],
    active_address: Option<&str>,
    address: Option<&str>,
    needle: Option<&str>,
) -> Result<&'a Window, String> {
    if let Some(addr) = address {
        let addr = addr.strip_prefix("address:").unwrap_or(addr);
        return list
            .iter()
            .find(|w| w.address.eq_ignore_ascii_case(addr))
            .ok_or_else(|| "no open window matches; list them with desktop_windows".into());
    }
    if let Some(m) = needle {
        let m = m.to_ascii_lowercase();
        let matches = |w: &&Window| {
            w.class.to_ascii_lowercase().contains(&m)
                || w.initial_class.to_ascii_lowercase().contains(&m)
                || w.title.to_ascii_lowercase().contains(&m)
                || w.initial_title.to_ascii_lowercase().contains(&m)
        };
        if let Some(active) = active_address {
            if let Some(w) = list.iter().find(|w| w.address.eq_ignore_ascii_case(active) && matches(w)) {
                return Ok(w);
            }
        }
        return list
            .iter()
            .find(matches)
            .ok_or_else(|| "no open window matches; list them with desktop_windows".into());
    }
    Err("give \"address\" (from desktop_windows) or \"match\"".into())
}

// ------------------------------------------------ safety gates & AT-SPI ----

const AUTH_CLASS_TOKENS: &[&str] = &[
    "polkit",
    "policykit",
    "hyprpolkitagent",
    "gcr-prompter",
    "pinentry",
    "askpass",
    "kwallet",
    "keyring",
    "seahorse",
    "hyprlock",
    "swaylock",
    "gtklock",
    "waylock",
    "1password",
    "bitwarden",
    "keepass",
    "enpass",
];

const AUTH_TITLE_PHRASES: &[&str] = &[
    "authentication required",
    "polkit",
    "hyprpolkitagent",
    "gcr-prompter",
    "pinentry",
    "unlock keyring",
    "unlock database",
    "enter passphrase",
    "enter password",
    "password required",
];

fn is_auth_window(w: &Window) -> bool {
    let class = w.class.to_ascii_lowercase();
    let initial_class = w.initial_class.to_ascii_lowercase();
    if AUTH_CLASS_TOKENS
        .iter()
        .any(|tok| class.contains(tok) || initial_class.contains(tok))
    {
        return true;
    }
    let title = w.title.to_ascii_lowercase();
    let initial_title = w.initial_title.to_ascii_lowercase();
    AUTH_TITLE_PHRASES
        .iter()
        .any(|phrase| title.contains(phrase) || initial_title.contains(phrase))
}

fn check_window_not_auth(w: &Window) -> Result<(), String> {
    if is_auth_window(w) {
        return Err(format!(
            "refused: {} | {} is an authentication/polkit or password window; ask the user (with attention or ask) to complete it themselves",
            w.class,
            short(&w.title, 80)
        ));
    }
    Ok(())
}

/// One accessible interactive control in global Hyprland logical desktop coordinates.
#[derive(Debug, Clone, PartialEq)]
struct Control {
    name: String,
    role: String,
    focused: bool,
    editable: bool,
    password: bool,
    /// Global logical center coordinate (ready for desktop_click).
    x: i64,
    y: i64,
    /// Global logical bounding box: (left, top, width, height).
    bounds: (i64, i64, i64, i64),
}

#[derive(Debug, Deserialize)]
struct ProbeResponse {
    ok: bool,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    root: Option<[i64; 4]>,
    #[serde(default)]
    controls: Vec<RawControl>,
}

#[derive(Debug, Deserialize)]
struct RawControl {
    role: String,
    #[serde(default)]
    name: String,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    #[serde(default)]
    editable: bool,
    #[serde(default)]
    password: bool,
    #[serde(default)]
    focused: bool,
}

/// Map window-relative AT-SPI extents into global Hyprland logical desktop coordinates.
/// Handles standard 1:1 Wayland frames, floating GTK CSD shadow margins, and scaled toolkits.
fn map_atspi_controls(win: &Window, root_box: Option<[i64; 4]>, raw: Vec<RawControl>) -> Vec<Control> {
    let (win_w, win_h) = win.size;
    let (mut offset_x, mut offset_y) = (0.0f64, 0.0f64);
    let (mut scale_x, mut scale_y) = (1.0f64, 1.0f64);

    if let Some([rx, ry, rw, rh]) = root_box {
        offset_x = rx as f64;
        offset_y = ry as f64;
        if win_w > 0 && win_h > 0 && rw > 0 && rh > 0 {
            let ratio_x = (rw as f64) / (win_w as f64);
            let ratio_y = (rh as f64) / (win_h as f64);
            let dw = rw - win_w;
            let dh = rh - win_h;
            if (ratio_x - ratio_y).abs() < 0.05 && (ratio_x > 1.15 || ratio_x < 0.85) {
                // Toolkit reports scaled physical/unscaled extents relative to logical Hyprland size.
                scale_x = ratio_x;
                scale_y = ratio_y;
            } else if dw > 4 && dh > 4 && dw <= 120 && dh <= 120 && (dw - dh).abs() <= 24 {
                // Floating GTK CSD shadow margin evenly wraps the xdg_surface geometry.
                offset_x += (dw as f64) / 2.0;
                offset_y += (dh as f64) / 2.0;
            }
        }
    }

    raw.into_iter()
        .filter_map(|c| {
            let bx = (win.at.0 as f64 + ((c.x as f64) - offset_x) / scale_x).round() as i64;
            let by = (win.at.1 as f64 + ((c.y as f64) - offset_y) / scale_y).round() as i64;
            let bw = ((c.w as f64) / scale_x).round() as i64;
            let bh = ((c.h as f64) / scale_y).round() as i64;
            if bw <= 0 || bh <= 0 {
                return None;
            }
            let password = c.password || c.role.to_ascii_lowercase().contains("password");
            Some(Control {
                name: c.name,
                role: if password { "password".into() } else { c.role },
                focused: c.focused,
                editable: c.editable || password,
                password,
                x: bx + bw / 2,
                y: by + bh / 2,
                bounds: (bx, by, bw, bh),
            })
        })
        .collect()
}

/// Probe a window's accessible controls with a strict sub-second timeout.
/// Returns `(controls, optional_degraded_reason)`. Never blocks longer than `ATSPI_HARD_TIMEOUT_MS`.
fn probe_controls(win: &Window) -> (Vec<Control>, Option<String>) {
    let args = vec![
        "-IBc".to_string(),
        ATSPI_PROBE_PY.to_string(),
        win.pid.to_string(),
        win.class.clone(),
        win.title.clone(),
        ATSPI_SCAN_BUDGET_SECS.to_string(),
    ];
    let raw_out = match run_bounded_ms("python3", &args, ATSPI_HARD_TIMEOUT_MS) {
        Ok(text) => text,
        Err(reason) => return (Vec::new(), Some(reason)),
    };
    let line = raw_out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
    match serde_json::from_str::<ProbeResponse>(line) {
        Ok(resp) if resp.ok => (map_atspi_controls(win, resp.root, resp.controls), None),
        Ok(resp) => (Vec::new(), resp.reason.or_else(|| Some("AT-SPI probe unavailable".into()))),
        Err(e) => (Vec::new(), Some(format!("unreadable AT-SPI response: {e}"))),
    }
}

fn control_at(controls: &[Control], x: i64, y: i64) -> Option<&Control> {
    controls
        .iter()
        .filter(|c| {
            let (bx, by, bw, bh) = c.bounds;
            bx <= x && x < bx + bw && by <= y && y < by + bh
        })
        .min_by_key(|c| c.bounds.2.saturating_mul(c.bounds.3))
}

fn focused_is_password(controls: &[Control]) -> bool {
    if controls.iter().any(|c| c.focused) {
        return controls.iter().any(|c| c.focused && c.password);
    }
    // If the toolkit did not mark any control as focused, refuse when password
    // fields are the only editable fields present in the window.
    controls.iter().any(|c| c.password) && !controls.iter().any(|c| c.editable && !c.password)
}

fn window_at<'a>(
    list: &'a [Window],
    visible_ws: &[i64],
    active_addr: Option<&str>,
    x: i64,
    y: i64,
) -> Option<&'a Window> {
    let hits: Vec<&Window> = list
        .iter()
        .filter(|w| {
            window_is_visible(w, visible_ws, active_addr)
                && w.at.0 <= x
                && x < w.at.0 + w.size.0
                && w.at.1 <= y
                && y < w.at.1 + w.size.1
        })
        .collect();
    if let Some(active) = active_addr {
        if let Some(w) = hits.iter().find(|w| w.address.eq_ignore_ascii_case(active)) {
            return Some(*w);
        }
    }
    if let Some(w) = hits
        .iter()
        .filter(|w| w.floating)
        .min_by_key(|w| w.size.0.saturating_mul(w.size.1))
    {
        return Some(*w);
    }
    hits.into_iter().min_by_key(|w| w.size.0.saturating_mul(w.size.1))
}

fn check_type_safety(active: Option<&Window>, controls: &[Control]) -> Result<(), String> {
    if let Some(w) = active {
        check_window_not_auth(w)?;
    }
    if focused_is_password(controls) {
        return Err(
            "refused: a password field is focused; never type into password fields — ask the user (with attention or ask) to enter it themselves"
                .into(),
        );
    }
    Ok(())
}

fn check_key_safety(combo: &str, active: Option<&Window>, controls: &[Control]) -> Result<(), String> {
    if let Some(w) = active {
        check_window_not_auth(w)?;
    }
    if is_password_typing_key(combo) && focused_is_password(controls) {
        return Err(format!(
            "refused: cannot press \"{combo}\" while a password field is focused — ask the user (with attention or ask) to enter or submit it themselves"
        ));
    }
    Ok(())
}

fn check_click_safety(
    x: i64,
    y: i64,
    active: Option<&Window>,
    list: &[Window],
    visible_ws: &[i64],
    target_controls: &[Control],
) -> Result<(), String> {
    if let Some(w) = active {
        check_window_not_auth(w)?;
    }
    let active_addr = active.map(|w| w.address.as_str());
    // Refuse if ANY visible auth/polkit window covers (x, y), even if unfocused.
    for w in list {
        if window_is_visible(w, visible_ws, active_addr)
            && w.at.0 <= x
            && x < w.at.0 + w.size.0
            && w.at.1 <= y
            && y < w.at.1 + w.size.1
            && is_auth_window(w)
        {
            return check_window_not_auth(w);
        }
    }
    if let Some(ctrl) = control_at(target_controls, x, y) {
        if ctrl.password {
            return Err(
                "refused: that control is a password field; ask the user (with attention or ask) to enter their password themselves"
                    .into(),
            );
        }
    }
    Ok(())
}

// --------------------------------------------------- keyboard parsing ----

fn parse_key_combo(combo: &str) -> Result<(Vec<&'static str>, String), String> {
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
    let normalized_key = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => "Return".to_string(),
        "esc" | "escape" => "Escape".to_string(),
        "space" => "space".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "BackSpace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "insert" | "ins" => "Insert".to_string(),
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
    let mut parsed_mods = Vec::new();
    for m in mods {
        parsed_mods.push(modifier(m)?);
    }
    Ok((parsed_mods, normalized_key))
}

/// True if pressing `combo` would type into, edit, paste into, or submit a password field.
fn is_password_typing_key(combo: &str) -> bool {
    let Ok((mods, key)) = parse_key_combo(combo) else {
        return false;
    };
    let has_ctrl = mods.contains(&"ctrl");
    let has_alt_or_win = mods.contains(&"alt") || mods.contains(&"win");
    let has_shift = mods.contains(&"shift");
    if matches!(key.as_str(), "Return" | "BackSpace" | "Delete") {
        return true;
    }
    if has_ctrl && !has_alt_or_win && key.eq_ignore_ascii_case("v") {
        return true;
    }
    if (has_shift || has_ctrl) && !has_alt_or_win && key == "Insert" {
        return true;
    }
    if !has_ctrl && !has_alt_or_win && (key == "space" || key.chars().count() == 1) {
        return true;
    }
    false
}

/// "ctrl+shift+k" / "Return" as wtype arguments.
fn key_args(combo: &str) -> Result<Vec<String>, String> {
    let (pressed, key) = parse_key_combo(combo)?;
    let mut args = Vec::new();
    for m in &pressed {
        args.extend(["-M".to_string(), (*m).to_string()]);
    }
    args.extend(["-k".to_string(), key]);
    for m in pressed.iter().rev() {
        args.extend(["-m".to_string(), (*m).to_string()]);
    }
    Ok(args)
}

// ------------------------------------------- screenshot & coordinates ----

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScreenshotRequest {
    FullDesktop,
    Region { x: i64, y: i64, width: i64, height: i64 },
    FocusedWindow,
    WindowAddress(String),
    WindowMatch(String),
}

fn parse_screenshot_request(request: &Value) -> Result<ScreenshotRequest, String> {
    let has_region = ["x", "y", "width", "height"].iter().any(|k| !request[*k].is_null());
    let focused = if request["focused"].is_null() {
        false
    } else {
        request["focused"]
            .as_bool()
            .ok_or_else(|| "\"focused\" must be true or false".to_string())?
    };
    let address = if request["address"].is_null() {
        None
    } else {
        let s = request["address"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "\"address\" must be a non-empty string".to_string())?;
        Some(s.strip_prefix("address:").unwrap_or(s).to_string())
    };
    let matched = if request["match"].is_null() {
        None
    } else {
        let s = request["match"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "\"match\" must be a non-empty string".to_string())?;
        Some(s.to_string())
    };

    let modes = u8::from(has_region) + u8::from(focused) + u8::from(address.is_some()) + u8::from(matched.is_some());
    if modes > 1 {
        return Err(
            "pick one screenshot target: focused, address, match, or x/y/width/height (or omit all for the whole desktop)"
                .into(),
        );
    }
    if has_region {
        return match (
            request["x"].as_i64(),
            request["y"].as_i64(),
            request["width"].as_i64(),
            request["height"].as_i64(),
        ) {
            (Some(x), Some(y), Some(width), Some(height)) if width > 0 && height > 0 => {
                Ok(ScreenshotRequest::Region { x, y, width, height })
            }
            _ => Err("a region needs x, y, width and height together (with positive width and height)".into()),
        };
    }
    if focused {
        return Ok(ScreenshotRequest::FocusedWindow);
    }
    if let Some(addr) = address {
        return Ok(ScreenshotRequest::WindowAddress(addr));
    }
    if let Some(m) = matched {
        return Ok(ScreenshotRequest::WindowMatch(m));
    }
    Ok(ScreenshotRequest::FullDesktop)
}

/// Read `(width, height)` from a JPEG SOF marker (SOF0..SOF15 except DHT/JPG/DAC).
fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if len < 2 || i + len > bytes.len() {
            break;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof && len >= 7 {
            let height = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let width = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            if width > 0 && height > 0 {
                return Some((width, height));
            }
        }
        i += len;
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
struct CaptureCoords {
    origin_x: i64,
    origin_y: i64,
    width: i64,
    height: i64,
    image_width: u32,
    image_height: u32,
    scale: f64,
}

impl CaptureCoords {
    fn new(origin_x: i64, origin_y: i64, width: i64, height: i64, image_width: u32, image_height: u32) -> Self {
        let scale = if width > 0 && image_width > 0 {
            f64::from(image_width) / (width as f64)
        } else {
            1.0
        };
        Self { origin_x, origin_y, width, height, image_width, image_height, scale }
    }

    /// Map an image pixel `(px, py)` to global Hyprland logical `desktop_click` coordinates.
    #[cfg(test)]
    fn image_to_global(&self, px: f64, py: f64) -> (i64, i64) {
        let gx = if self.image_width > 0 {
            self.origin_x as f64 + px * (self.width as f64) / f64::from(self.image_width)
        } else {
            self.origin_x as f64 + px / self.scale
        };
        let gy = if self.image_height > 0 {
            self.origin_y as f64 + py * (self.height as f64) / f64::from(self.image_height)
        } else {
            self.origin_y as f64 + py / self.scale
        };
        (gx.round() as i64, gy.round() as i64)
    }

    fn format_metadata(&self) -> String {
        format!(
            "origin_x={} origin_y={} width={} height={} image_width={} image_height={} scale={:.4}\n\
             click formula: x = round(origin_x + px * width / image_width), y = round(origin_y + py * height / image_height) \
             (or round(origin_x + px / scale), round(origin_y + py / scale))",
            self.origin_x, self.origin_y, self.width, self.height, self.image_width, self.image_height, self.scale
        )
    }
}

struct ResolvedCapture {
    label: String,
    approval_detail: String,
    /// `Some((x, y, w, h))` for `grim -g`; `None` for whole desktop.
    region: Option<(i64, i64, i64, i64)>,
    /// Logical desktop bounding box `(origin_x, origin_y, width, height)` when known.
    logical: Option<(i64, i64, i64, i64)>,
}

fn resolve_capture(target: ScreenshotRequest) -> Result<ResolvedCapture, String> {
    match target {
        ScreenshotRequest::FullDesktop => {
            let mons = monitors();
            let logical = desktop_bounds(&mons);
            Ok(ResolvedCapture {
                label: "whole desktop".into(),
                approval_detail: "Whole desktop (everything currently visible on screen).".into(),
                region: None,
                logical,
            })
        }
        ScreenshotRequest::Region { x, y, width, height } => Ok(ResolvedCapture {
            label: format!("region {x},{y} {width}x{height}"),
            approval_detail: format!("Region: {x},{y} {width}x{height}"),
            region: Some((x, y, width, height)),
            logical: Some((x, y, width, height)),
        }),
        ScreenshotRequest::FocusedWindow => {
            let w = active_window().ok_or_else(|| "no window is currently focused; use desktop_windows to pick one".to_string())?;
            check_window_not_auth(&w)?;
            if w.size.0 <= 0 || w.size.1 <= 0 {
                return Err(format!("focused window {} has zero size", w.class));
            }
            Ok(ResolvedCapture {
                label: format!("window {} | {} ({},{} {}x{})", w.class, short(&w.title, 60), w.at.0, w.at.1, w.size.0, w.size.1),
                approval_detail: format!("Window: {} | {} (at {},{} size {}x{})", w.class, short(&w.title, 80), w.at.0, w.at.1, w.size.0, w.size.1),
                region: Some((w.at.0, w.at.1, w.size.0, w.size.1)),
                logical: Some((w.at.0, w.at.1, w.size.0, w.size.1)),
            })
        }
        ScreenshotRequest::WindowAddress(addr) => resolve_window_capture(Some(&addr), None),
        ScreenshotRequest::WindowMatch(needle) => resolve_window_capture(None, Some(&needle)),
    }
}

fn resolve_window_capture(address: Option<&str>, needle: Option<&str>) -> Result<ResolvedCapture, String> {
    let list = windows()?;
    let active = active_window();
    let active_addr = active.as_ref().map(|w| w.address.as_str());
    let w = find_window(&list, active_addr, address, needle)?;
    check_window_not_auth(w)?;
    if w.size.0 <= 0 || w.size.1 <= 0 {
        return Err(format!("window {} has zero size", w.class));
    }
    let mons = monitors();
    let visible_ws = visible_workspaces(&mons);
    if !window_is_visible(w, &visible_ws, active_addr) {
        return Err(format!(
            "window {} | {} is on workspace {} (not currently visible on screen); call desktop_focus first so unrelated windows are not captured",
            w.class,
            short(&w.title, 60),
            w.workspace
        ));
    }
    Ok(ResolvedCapture {
        label: format!("window {} | {} ({},{} {}x{})", w.class, short(&w.title, 60), w.at.0, w.at.1, w.size.0, w.size.1),
        approval_detail: format!("Window: {} | {} (at {},{} size {}x{})", w.class, short(&w.title, 80), w.at.0, w.at.1, w.size.0, w.size.1),
        region: Some((w.at.0, w.at.1, w.size.0, w.size.1)),
        logical: Some((w.at.0, w.at.1, w.size.0, w.size.1)),
    })
}

fn take_screenshot(capture: &ResolvedCapture) -> Result<(String, Option<String>), String> {
    let seq = SHOT_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("muse-desktop-{}-{seq}.jpg", std::process::id()));
    let region_arg = capture.region.map(|(x, y, w, h)| format!("{x},{y} {w}x{h}"));
    let mut last = String::new();
    let mut native_at_most_1x = false;

    // Sharp native capture first; drop to 1x logical, then lower quality/scale only if > 620 KiB.
    let attempts: &[(u8, Option<&str>)] = &[
        (80, None),
        (55, None),
        (70, Some("1")),
        (45, Some("1")),
        (65, Some("0.5")),
        (50, Some("0.35")),
    ];

    for (idx, &(quality, scale_str)) in attempts.iter().enumerate() {
        if native_at_most_1x && scale_str == Some("1") && quality >= 55 {
            continue;
        }
        let mut args = vec!["-t".to_string(), "jpeg".to_string(), "-q".to_string(), quality.to_string()];
        if let Some(scale) = scale_str {
            args.extend(["-s".to_string(), scale.to_string()]);
        }
        if let Some(region) = &region_arg {
            args.extend(["-g".to_string(), region.clone()]);
        }
        args.push(path.to_string_lossy().into_owned());
        if let Err(e) = helper("grim", &args) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("screenshot failed: {e}"));
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(format!("screenshot file: {e}"));
            }
        };
        let dims = jpeg_dimensions(&bytes);
        if idx == 0 {
            if let (Some((iw, _)), Some((_, _, lw, _))) = (dims, capture.logical) {
                if i64::from(iw) <= lw {
                    native_at_most_1x = true;
                }
            }
        }
        if bytes.len() <= MOST_IMAGE_BYTES {
            let _ = std::fs::remove_file(&path);
            let factor_override = scale_str.and_then(|s| s.parse::<f64>().ok());
            let (origin_x, origin_y, width, height, img_w, img_h) = match (capture.logical, dims) {
                (Some((ox, oy, lw, lh)), Some((iw, ih))) => (ox, oy, lw, lh, iw, ih),
                (Some((ox, oy, lw, lh)), None) => {
                    let f = factor_override.unwrap_or(1.0);
                    (ox, oy, lw, lh, ((lw as f64) * f).round().max(1.0) as u32, ((lh as f64) * f).round().max(1.0) as u32)
                }
                (None, Some((iw, ih))) => {
                    let f = factor_override.unwrap_or(1.0);
                    (0, 0, (f64::from(iw) / f).round().max(1.0) as i64, (f64::from(ih) / f).round().max(1.0) as i64, iw, ih)
                }
                (None, None) => (0, 0, 0, 0, 0, 0),
            };
            let coords = CaptureCoords::new(origin_x, origin_y, width, height, img_w, img_h);
            let summary = format!(
                "screenshot of {}, {} KiB jpeg\n{}",
                capture.label,
                bytes.len() / 1024,
                coords.format_metadata()
            );
            return Ok((summary, Some(base64(&bytes))));
        }
        last = format!("{} KiB", bytes.len() / 1024);
    }
    let _ = std::fs::remove_file(&path);
    Err(format!(
        "screenshot is still {last} at low quality (cap {} KiB); capture a single window (focused/address/match) or smaller region (x, y, width, height)",
        MOST_IMAGE_BYTES / 1024
    ))
}

// ----------------------------------------- controls & pointer parsing ----

#[derive(Debug, Clone, PartialEq, Eq)]
enum ControlsTarget {
    Focused,
    Address(String),
    Match(String),
}

fn parse_controls_request(request: &Value) -> Result<ControlsTarget, String> {
    let address = if request["address"].is_null() {
        None
    } else {
        let s = request["address"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "\"address\" must be a non-empty string".to_string())?;
        Some(s.strip_prefix("address:").unwrap_or(s).to_string())
    };
    let needle = if request["match"].is_null() {
        None
    } else {
        let s = request["match"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "\"match\" must be a non-empty string".to_string())?;
        Some(s.to_string())
    };
    match (address, needle) {
        (Some(_), Some(_)) => Err("give either \"address\" or \"match\", not both".into()),
        (Some(a), None) => Ok(ControlsTarget::Address(a)),
        (None, Some(m)) => Ok(ControlsTarget::Match(m)),
        (None, None) => Ok(ControlsTarget::Focused),
    }
}

fn format_controls_output(win: &Window, controls: &[Control], degraded: Option<&str>) -> String {
    let header = format!(
        "controls for {} | {} (at {},{} size {}x{}, {}): {} interactive",
        win.class,
        short(&win.title, 60),
        win.at.0,
        win.at.1,
        win.size.0,
        win.size.1,
        win.address,
        controls.len()
    );
    if controls.is_empty() {
        return match degraded {
            Some(reason) => format!(
                "{header}\n(AT-SPI unavailable: {}; use window-cropped desktop_screenshot or keyboard shortcuts)",
                short(reason, 160)
            ),
            None => format!(
                "{header}\n(app exposes no AT-SPI controls, common for Electron/Vesktop/Chromium/terminals; use window-cropped desktop_screenshot or keyboard shortcuts)"
            ),
        };
    }
    let mut out = format!("{header}\n");
    for c in controls {
        let mut flags = Vec::new();
        if c.focused {
            flags.push("focused");
        }
        if c.editable {
            flags.push("editable");
        }
        if c.password {
            flags.push("password");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" | {}", flags.join(", "))
        };
        let label = if c.name.is_empty() { "(unnamed)" } else { c.name.as_str() };
        out.push_str(&format!(
            "- {} | {}{} | center {},{} | bounds {},{} {}x{}\n",
            label, c.role, flag_str, c.x, c.y, c.bounds.0, c.bounds.1, c.bounds.2, c.bounds.3
        ));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PointerAction {
    Click { x: i64, y: i64, button: String, double: bool },
    Scroll { x: i64, y: i64, direction: String, steps: u32 },
}

fn parse_click_request(request: &Value) -> Result<PointerAction, String> {
    let (Some(x), Some(y)) = (request["x"].as_i64(), request["y"].as_i64()) else {
        return Err("give \"x\" and \"y\"".into());
    };
    crate::wayland_pointer::validate_coords(x, y)?;
    let scroll = if request["scroll"].is_null() {
        None
    } else {
        let s = request["scroll"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "scroll must be \"up\", \"down\", \"left\" or \"right\"".to_string())?;
        Some(s)
    };
    if let Some(dir) = scroll {
        if !request["button"].is_null() || !request["double"].is_null() {
            return Err("cannot combine \"scroll\" with \"button\" or \"double\"".into());
        }
        let direction = match dir.to_ascii_lowercase().as_str() {
            "up" => "up",
            "down" => "down",
            "left" => "left",
            "right" => "right",
            other => return Err(format!("scroll \"{other}\" is not up, down, left or right")),
        };
        let steps = if request["steps"].is_null() {
            3u32
        } else {
            let Some(n) = request["steps"].as_u64() else {
                return Err("steps must be a positive integer (1 to 30)".into());
            };
            if n == 0 || n > 30 {
                return Err("steps must be between 1 and 30".into());
            }
            n as u32
        };
        return Ok(PointerAction::Scroll { x, y, direction: direction.to_string(), steps });
    }
    if !request["steps"].is_null() {
        return Err("\"steps\" only applies when \"scroll\" is set".into());
    }
    let button = if request["button"].is_null() {
        "left"
    } else {
        let Some(b) = request["button"].as_str() else {
            return Err("button must be \"left\", \"right\" or \"middle\"".into());
        };
        match b {
            "left" | "right" | "middle" => b,
            other => return Err(format!("button \"{other}\" is not left, right or middle")),
        }
    };
    let double = if request["double"].is_null() {
        false
    } else {
        request["double"]
            .as_bool()
            .ok_or_else(|| "double must be true or false".to_string())?
    };
    Ok(PointerAction::Click { x, y, button: button.to_string(), double })
}

fn perform_pointer_action(action: &PointerAction) -> Result<String, String> {
    let env = session_env();
    match action {
        PointerAction::Click { x, y, button, double } => {
            crate::wayland_pointer::click(*x, *y, button, *double, &env)?;
            Ok(format!("clicked {button} at {x},{y}{}", if *double { " (double)" } else { "" }))
        }
        PointerAction::Scroll { x, y, direction, steps } => {
            crate::wayland_pointer::scroll(Some((*x, *y)), direction, *steps, &env)?;
            Ok(format!("scrolled {direction} ({steps} steps) at {x},{y}"))
        }
    }
}

// -------------------------------------------------------- tool dispatch ----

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
            let parsed = parse_screenshot_request(request)?;
            let capture = resolve_capture(parsed)?;
            confirm(app, account, name, "Muse wants a desktop screenshot", &capture.approval_detail, mode)?;
            take_screenshot(&capture)
        }
        "desktop_windows" => {
            let list = windows()?;
            let active = active_window().map(|w| w.address).unwrap_or_default();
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
        "desktop_controls" => {
            let target = parse_controls_request(request)?;
            let win = match target {
                ControlsTarget::Focused => active_window()
                    .ok_or_else(|| "no window is currently focused; pass \"address\" or \"match\" (from desktop_windows)".to_string())?,
                ControlsTarget::Address(addr) => {
                    let list = windows()?;
                    let active = active_window().map(|w| w.address);
                    find_window(&list, active.as_deref(), Some(&addr), None)?.clone()
                }
                ControlsTarget::Match(needle) => {
                    let list = windows()?;
                    let active = active_window().map(|w| w.address);
                    find_window(&list, active.as_deref(), None, Some(&needle))?.clone()
                }
            };
            check_window_not_auth(&win)?;
            let (controls, degraded) = probe_controls(&win);
            Ok((format_controls_output(&win, &controls, degraded.as_deref()), None))
        }
        "desktop_focus" => {
            let list = windows()?;
            let active = active_window().map(|w| w.address);
            let w = find_window(
                &list,
                active.as_deref(),
                request["address"].as_str(),
                request["match"].as_str(),
            )?;
            check_window_not_auth(w)?;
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
            let action = parse_click_request(request)?;
            let (x, y) = match &action {
                PointerAction::Click { x, y, .. } | PointerAction::Scroll { x, y, .. } => (*x, *y),
            };
            let active = active_window();
            let list = windows().unwrap_or_default();
            let mons = monitors();
            let visible_ws = visible_workspaces(&mons);
            let target_win = window_at(&list, &visible_ws, active.as_ref().map(|w| w.address.as_str()), x, y);
            let target_controls = target_win.map(|w| probe_controls(w).0).unwrap_or_default();
            check_click_safety(x, y, active.as_ref(), &list, &visible_ws, &target_controls)?;
            let (title, detail) = match &action {
                PointerAction::Click { x, y, button, double } => (
                    "Muse wants to click on your desktop",
                    format!("{}{} click at {x},{y}", if *double { "double " } else { "" }, button),
                ),
                PointerAction::Scroll { x, y, direction, steps } => (
                    "Muse wants to scroll on your desktop",
                    format!("scroll {direction} ({steps} steps) at {x},{y}"),
                ),
            };
            confirm(app, account, name, title, &detail, mode)?;
            let summary = perform_pointer_action(&action)?;
            Ok((summary, None))
        }
        "desktop_type" => {
            let text = text("text")?;
            if text.chars().count() > MAX_TYPE {
                return Err(format!("text is longer than {MAX_TYPE} characters; type it in parts"));
            }
            let active = active_window();
            let controls = active.as_ref().map(|w| probe_controls(w).0).unwrap_or_default();
            check_type_safety(active.as_ref(), &controls)?;
            confirm(
                app,
                account,
                name,
                "Muse wants to type on your desktop",
                &format!("Into the focused window:\n{}", short(text, 400)),
                mode,
            )?;
            helper("wtype", &["--".into(), text.to_string()])?;
            Ok((format!("typed {} characters", text.chars().count()), None))
        }
        "desktop_key" => {
            let combo = text("key")?;
            let args = key_args(combo)?;
            let active = active_window();
            let controls = if is_password_typing_key(combo) {
                active.as_ref().map(|w| probe_controls(w).0).unwrap_or_default()
            } else {
                Vec::new()
            };
            check_key_safety(combo, active.as_ref(), &controls)?;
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

    fn sample_window(addr: &str, class: &str, title: &str, ws: i64, at: (i64, i64), size: (i64, i64)) -> Window {
        Window {
            address: addr.into(),
            class: class.into(),
            initial_class: class.into(),
            title: title.into(),
            initial_title: title.into(),
            pid: 1234,
            workspace: ws,
            at,
            size,
            floating: false,
            pinned: false,
        }
    }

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
            {"address":"0xabc","class":"vesktop","initialClass":"vesktop","title":"Discord","workspace":{"id":4},"at":[21,60],"size":[1878,999],"pid":42,"mapped":true,"hidden":false},
            {"address":"0xdef","class":"ghost","title":"hidden","workspace":{"id":1},"at":[0,0],"size":[10,10],"mapped":false},
            {"address":"0xghi","class":"tray","title":"hidden2","workspace":{"id":1},"at":[0,0],"size":[10,10],"mapped":true,"hidden":true}
        ]);
        let list = parse_windows(&clients);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].class, "vesktop");
        assert_eq!(list[0].workspace, 4);
        assert_eq!(list[0].at, (21, 60));
        assert_eq!(list[0].pid, 42);
        assert!(parse_windows(&json!(null)).is_empty());
        assert!(parse_active_window(&json!({})).is_none());
        assert_eq!(parse_active_window(&clients[0]).unwrap().address, "0xabc");
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn monitors_handle_fractional_scale_rotation_and_multi_monitor_bounds() {
        let raw = json!([
            // Left 4K monitor scaled 1.5x at negative offset (-2560, 0) -> logical 2560x1440
            {"name":"DP-1","x":-2560,"y":0,"width":3840,"height":2160,"scale":1.5,"transform":0,"disabled":false,"focused":true,"activeWorkspace":{"id":1},"specialWorkspace":{"id":0}},
            // Center 1080p monitor at (0, 0) rotated 90 deg -> logical 1080x1920
            {"name":"HDMI-A-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":1,"disabled":false,"focused":false,"activeWorkspace":{"id":2},"specialWorkspace":{"id":-98}},
            // Disabled monitor ignored
            {"name":"eDP-1","x":5000,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":0,"disabled":true,"activeWorkspace":{"id":9}}
        ]);
        let mons = parse_monitors(&raw);
        assert_eq!(mons.len(), 2);
        assert_eq!((mons[0].width, mons[0].height), (2560, 1440));
        assert_eq!((mons[1].width, mons[1].height), (1080, 1920));
        assert_eq!(desktop_bounds(&mons), Some((-2560, 0, 3640, 1920)));
        assert_eq!(visible_workspaces(&mons), vec![1, 2, -98]);
    }

    #[test]
    fn capture_coords_map_fractional_scale_and_multi_monitor_offsets() {
        // Window on second monitor at (2560, 100), logical 1000x700, captured at 1.5x -> 1500x1050 JPEG
        let hidpi = CaptureCoords::new(2560, 100, 1000, 700, 1500, 1050);
        assert!((hidpi.scale - 1.5).abs() < 1e-6);
        assert_eq!(hidpi.image_to_global(0.0, 0.0), (2560, 100));
        assert_eq!(hidpi.image_to_global(750.0, 525.0), (3060, 450));
        assert_eq!(hidpi.image_to_global(1500.0, 1050.0), (3560, 800));

        // Downscaled full desktop starting at negative offset (-1920, -200), logical 3840x1280, -s 0.5 -> 1920x640
        let down = CaptureCoords::new(-1920, -200, 3840, 1280, 1920, 640);
        assert!((down.scale - 0.5).abs() < 1e-6);
        assert_eq!(down.image_to_global(0.0, 0.0), (-1920, -200));
        assert_eq!(down.image_to_global(960.0, 320.0), (0, 440));
        assert_eq!(down.image_to_global(1460.0, 420.0), (1000, 640));

        let meta = hidpi.format_metadata();
        assert!(meta.contains("origin_x=2560") && meta.contains("origin_y=100"));
        assert!(meta.contains("width=1000") && meta.contains("height=700"));
        assert!(meta.contains("image_width=1500") && meta.contains("image_height=1050"));
        assert!(meta.contains("scale=1.5000") && meta.contains("click formula:"));
    }

    #[test]
    fn jpeg_sof_dimensions_parse_valid_and_reject_invalid() {
        // Minimal JPEG header: SOI + APP0 (len 4) + SOF0 (len 11, precision 8, height 1050, width 1500) + EOI
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x04, 0x1A, 0x05, 0xDC, 0x01, 0x00, 0x00, 0x00]);
        jpg.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(jpeg_dimensions(&jpg), Some((1500, 1050)));
        assert_eq!(jpeg_dimensions(b"not a jpeg"), None);
        assert_eq!(jpeg_dimensions(&[0xFF, 0xD8, 0xFF, 0xD9]), None);
    }

    #[test]
    fn screenshot_argument_validation_and_backwards_compatibility() {
        assert_eq!(parse_screenshot_request(&json!({})).unwrap(), ScreenshotRequest::FullDesktop);
        assert_eq!(parse_screenshot_request(&json!({"focused": false})).unwrap(), ScreenshotRequest::FullDesktop);
        assert_eq!(parse_screenshot_request(&json!({"focused": true})).unwrap(), ScreenshotRequest::FocusedWindow);
        assert_eq!(
            parse_screenshot_request(&json!({"address": "address:0xabc"})).unwrap(),
            ScreenshotRequest::WindowAddress("0xabc".into())
        );
        assert_eq!(
            parse_screenshot_request(&json!({"match": "vesktop"})).unwrap(),
            ScreenshotRequest::WindowMatch("vesktop".into())
        );
        assert_eq!(
            parse_screenshot_request(&json!({"x": 10, "y": 20, "width": 300, "height": 200})).unwrap(),
            ScreenshotRequest::Region { x: 10, y: 20, width: 300, height: 200 }
        );
        // Reject partial region, zero size, or mixed modes.
        assert!(parse_screenshot_request(&json!({"x": 10, "y": 20})).is_err());
        assert!(parse_screenshot_request(&json!({"x": 0, "y": 0, "width": 0, "height": 100})).is_err());
        assert!(parse_screenshot_request(&json!({"focused": true, "match": "vesktop"})).is_err());
        assert!(parse_screenshot_request(&json!({"focused": true, "x": 0, "y": 0, "width": 10, "height": 10})).is_err());
        assert!(parse_screenshot_request(&json!({"focused": "yes"})).is_err());
    }

    #[test]
    fn controls_and_click_argument_validation() {
        assert_eq!(parse_controls_request(&json!({})).unwrap(), ControlsTarget::Focused);
        assert_eq!(
            parse_controls_request(&json!({"address": "0x123"})).unwrap(),
            ControlsTarget::Address("0x123".into())
        );
        assert_eq!(
            parse_controls_request(&json!({"match": "files"})).unwrap(),
            ControlsTarget::Match("files".into())
        );
        assert!(parse_controls_request(&json!({"address": "0x1", "match": "x"})).is_err());
        assert!(parse_controls_request(&json!({"address": ""})).is_err());

        assert_eq!(
            parse_click_request(&json!({"x": 100, "y": 200})).unwrap(),
            PointerAction::Click { x: 100, y: 200, button: "left".into(), double: false }
        );
        assert_eq!(
            parse_click_request(&json!({"x": 100, "y": 200, "button": "right", "double": true})).unwrap(),
            PointerAction::Click { x: 100, y: 200, button: "right".into(), double: true }
        );
        assert_eq!(
            parse_click_request(&json!({"x": 50, "y": 60, "scroll": "down"})).unwrap(),
            PointerAction::Scroll { x: 50, y: 60, direction: "down".into(), steps: 3 }
        );
        assert_eq!(
            parse_click_request(&json!({"x": 50, "y": 60, "scroll": "up", "steps": 8})).unwrap(),
            PointerAction::Scroll { x: 50, y: 60, direction: "up".into(), steps: 8 }
        );
        assert!(parse_click_request(&json!({"x": 50})).is_err());
        assert!(parse_click_request(&json!({"x": 50, "y": 60, "button": "extra"})).is_err());
        assert!(parse_click_request(&json!({"x": 50, "y": 60, "scroll": "down", "button": "left"})).is_err());
        assert!(parse_click_request(&json!({"x": 50, "y": 60, "scroll": "down", "steps": 0})).is_err());
        assert!(parse_click_request(&json!({"x": 50, "y": 60, "scroll": "down", "steps": 31})).is_err());
        assert!(parse_click_request(&json!({"x": 50, "y": 60, "steps": 5})).is_err());
        assert!(parse_click_request(&json!({"x": -1920, "y": 400})).is_ok());
        assert!(parse_click_request(&json!({"x": 100_000, "y": 0})).is_err());
    }

    #[test]
    fn atspi_coordinate_mapping_handles_wayland_csd_and_hidpi() {
        // 1. Native Wayland 1:1 window on second monitor at (1920, 60)
        let win = sample_window("0x1", "muse-client", "Muse", 1, (1920, 60), (1000, 700));
        let raw = vec![RawControl {
            role: "push button".into(),
            name: "Send".into(),
            x: 100,
            y: 50,
            w: 80,
            h: 30,
            editable: false,
            password: false,
            focused: false,
        }];
        let mapped = map_atspi_controls(&win, Some([0, 0, 1000, 700]), raw);
        assert_eq!(mapped[0].bounds, (2020, 110, 80, 30));
        assert_eq!((mapped[0].x, mapped[0].y), (2060, 125));

        // 2. Floating GTK CSD shadow margin: root is 824x624 around logical 800x600 (12px shadow each side)
        let floating = sample_window("0x2", "org.gnome.Nautilus", "Files", 1, (200, 100), (800, 600));
        let raw_csd = vec![RawControl {
            role: "push button".into(),
            name: "Open".into(),
            x: 32,
            y: 22,
            w: 60,
            h: 28,
            editable: false,
            password: false,
            focused: false,
        }];
        let mapped_csd = map_atspi_controls(&floating, Some([0, 0, 824, 624]), raw_csd);
        assert_eq!(mapped_csd[0].bounds, (220, 110, 60, 28));
        assert_eq!((mapped_csd[0].x, mapped_csd[0].y), (250, 124));

        // 3. Scaled toolkit reporting 1.5x physical extents (1200x900 for logical 800x600)
        let raw_scaled = vec![RawControl {
            role: "password text".into(),
            name: "Password".into(),
            x: 150,
            y: 300,
            w: 300,
            h: 60,
            editable: true,
            password: false,
            focused: true,
        }];
        let mapped_scaled = map_atspi_controls(&floating, Some([0, 0, 1200, 900]), raw_scaled);
        assert_eq!(mapped_scaled[0].bounds, (300, 300, 200, 40));
        assert_eq!((mapped_scaled[0].x, mapped_scaled[0].y), (400, 320));
        assert!(mapped_scaled[0].password && mapped_scaled[0].role == "password");
    }

    #[test]
    fn safety_refuses_polkit_auth_windows_and_focused_password_fields() {
        let normal = sample_window("0x1", "vesktop", "Discord", 1, (0, 0), (1920, 1080));
        let polkit = sample_window("0x2", "hyprpolkitagent", "Authentication Required", 1, (700, 400), (500, 260));
        let gcr = sample_window("0x3", "gcr-prompter", "Unlock Login Keyring", 1, (700, 400), (450, 220));
        let pinentry = sample_window("0x4", "pinentry-gtk-2", "pinentry", 1, (700, 400), (400, 200));
        let bw = sample_window("0x5", "Bitwarden", "Bitwarden", 1, (1920, 0), (800, 900));

        assert!(!is_auth_window(&normal));
        for w in [&polkit, &gcr, &pinentry, &bw] {
            assert!(is_auth_window(w), "should refuse {}", w.class);
            assert!(check_type_safety(Some(w), &[]).is_err());
            assert!(check_key_safety("Escape", Some(w), &[]).is_err());
            assert!(check_click_safety(w.at.0 + 20, w.at.1 + 20, Some(&normal), &[normal.clone(), w.clone()], &[1], &[]).is_err());
        }

        // Focused password field inside an ordinary window refuses typing, Return, paste, BackSpace, and clicking on it.
        let pw = Control {
            name: "Password".into(),
            role: "password".into(),
            focused: true,
            editable: true,
            password: true,
            x: 500,
            y: 300,
            bounds: (400, 280, 200, 40),
        };
        let btn = Control {
            name: "Cancel".into(),
            role: "push button".into(),
            focused: false,
            editable: false,
            password: false,
            x: 700,
            y: 300,
            bounds: (650, 280, 100, 40),
        };
        let ctrls = vec![pw, btn];
        assert!(check_type_safety(Some(&normal), &ctrls).is_err());
        assert!(check_key_safety("Return", Some(&normal), &ctrls).is_err());
        assert!(check_key_safety("a", Some(&normal), &ctrls).is_err());
        assert!(check_key_safety("ctrl+v", Some(&normal), &ctrls).is_err());
        assert!(check_key_safety("BackSpace", Some(&normal), &ctrls).is_err());
        assert!(check_key_safety("Escape", Some(&normal), &ctrls).is_ok());
        assert!(check_key_safety("Tab", Some(&normal), &ctrls).is_ok());
        assert!(check_click_safety(500, 300, Some(&normal), &[normal.clone()], &[1], &ctrls).is_err());
        assert!(check_click_safety(700, 300, Some(&normal), &[normal.clone()], &[1], &ctrls).is_ok());

        // Non-password focused field in same window allows typing.
        let user_field = Control {
            name: "Username".into(),
            role: "entry".into(),
            focused: true,
            editable: true,
            password: false,
            x: 500,
            y: 220,
            bounds: (400, 200, 200, 40),
        };
        let pw_unfocused = Control { focused: false, ..ctrls[0].clone() };
        assert!(check_type_safety(Some(&normal), &[user_field, pw_unfocused]).is_ok());
    }

    #[test]
    fn desktop_help_and_tools_registry_are_consistent() {
        for (name, _) in TOOLS {
            assert!(is_tool(name), "{name}");
            if *name != "desktop_help" {
                assert!(HELP.contains(name), "HELP should document {name}");
            }
        }
        assert!(is_tool("desktop_controls"));
        assert!(!is_tool("desktop_nonexistent"));
        assert!(HELP.contains("origin_x") && HELP.contains("zwlr_virtual_pointer_v1"));
    }

    #[test]
    fn find_window_prefers_active_and_checks_visibility() {
        let w1 = sample_window("0x1", "kitty", "shell 1", 1, (0, 0), (900, 1000));
        let w2 = sample_window("0x2", "kitty", "shell 2", 2, (900, 0), (900, 1000));
        let list = vec![w1.clone(), w2.clone()];
        assert_eq!(find_window(&list, Some("0x2"), None, Some("kitty")).unwrap().address, "0x2");
        assert_eq!(find_window(&list, Some("0x1"), Some("address:0x2"), None).unwrap().address, "0x2");
        assert!(find_window(&list, None, None, Some("nonexistent")).is_err());

        // Visibility check: workspace 1 visible, workspace 2 hidden unless active or pinned.
        assert!(window_is_visible(&w1, &[1], Some("0x1")));
        assert!(!window_is_visible(&w2, &[1], Some("0x1")));
        let mut pinned = w2.clone();
        pinned.pinned = true;
        assert!(window_is_visible(&pinned, &[1], Some("0x1")));
    }

    #[test]
    fn controls_output_formats_entries_and_degraded_zero_cases() {
        let win = sample_window("0x1", "vesktop", "Discord", 1, (21, 60), (1878, 999));
        let zero = format_controls_output(&win, &[], None);
        assert!(zero.contains("0 interactive") && zero.contains("Electron/Vesktop"));

        let degraded = format_controls_output(&win, &[], Some("python3 timed out after 850ms"));
        assert!(degraded.contains("AT-SPI unavailable") && degraded.contains("850ms"));

        let ctrl = Control {
            name: "Send".into(),
            role: "push button".into(),
            focused: true,
            editable: false,
            password: false,
            x: 500,
            y: 400,
            bounds: (460, 385, 80, 30),
        };
        let listed = format_controls_output(&win, &[ctrl], None);
        assert!(listed.contains("1 interactive") && listed.contains("Send | push button | focused | center 500,400 | bounds 460,385 80x30"));
    }

    #[test]
    fn atspi_probe_degrades_cleanly_within_subsecond_budget() {
        let fake = Window {
            pid: -999_999,
            ..sample_window("0xdead", "nonexistent-app-xyz", "No Such Window", 1, (0, 0), (400, 300))
        };
        let started = std::time::Instant::now();
        let (controls, _degraded) = probe_controls(&fake);
        assert!(controls.is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1_500),
            "AT-SPI probe exceeded bounded timeout: {:?}",
            started.elapsed()
        );
    }
}
