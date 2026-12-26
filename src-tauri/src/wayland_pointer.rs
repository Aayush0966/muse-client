// Native Wayland pointer control (`zwlr_virtual_pointer_v1`) + Hyprland cursor
// positioning in pure Rust (`std` + `serde_json`), with `ydotool` fallback ONLY
// when `zwlr_virtual_pointer_manager_v1` is unavailable.
//
// No root, no `/dev/uinput`, and no daemon are needed on Hyprland or wlroots
// compositors. Every socket read/write and subprocess wait uses a bounded
// timeout so a missing protocol or stalled compositor can never hang the app.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(unix)]
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::time::Instant;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Linux evdev button codes (`linux/input-event-codes.h`).
pub(crate) const BTN_LEFT: u32 = 0x110;
pub(crate) const BTN_RIGHT: u32 = 0x111;
pub(crate) const BTN_MIDDLE: u32 = 0x112;

/// Wayland `wl_pointer_axis` values.
const AXIS_VERTICAL: u32 = 0;
const AXIS_HORIZONTAL: u32 = 1;
/// Wayland `wl_pointer_axis_source::wheel`.
const AXIS_SOURCE_WHEEL: u32 = 0;

/// Wayland core object IDs and opcodes.
const WL_DISPLAY_ID: u32 = 1;
const WL_DISPLAY_SYNC: u16 = 0;
const WL_DISPLAY_GET_REGISTRY: u16 = 1;
const WL_DISPLAY_ERROR_EVENT: u16 = 0;

const WL_REGISTRY_BIND: u16 = 0;
const WL_REGISTRY_GLOBAL_EVENT: u16 = 0;

const VIRTUAL_POINTER_MANAGER: &str = "zwlr_virtual_pointer_manager_v1";
const XDG_OUTPUT_MANAGER: &str = "zxdg_output_manager_v1";
const WL_OUTPUT_INTERFACE: &str = "wl_output";

/// `zwlr_virtual_pointer_manager_v1` request opcodes.
const VP_MANAGER_CREATE_VIRTUAL_POINTER: u16 = 0;
const VP_MANAGER_DESTROY: u16 = 1;

/// `zwlr_virtual_pointer_v1` request opcodes.
const VP_MOTION: u16 = 0;
const VP_MOTION_ABSOLUTE: u16 = 1;
const VP_BUTTON: u16 = 2;
const VP_FRAME: u16 = 4;
const VP_AXIS_SOURCE: u16 = 5;
const VP_AXIS_DISCRETE: u16 = 7;
const VP_DESTROY: u16 = 8;

/// `zxdg_output_manager_v1` request opcodes.
const XDG_OUTPUT_MANAGER_DESTROY: u16 = 0;
const XDG_OUTPUT_MANAGER_GET_XDG_OUTPUT: u16 = 1;

/// `zxdg_output_v1` request & event opcodes.
const XDG_OUTPUT_DESTROY: u16 = 0;
const XDG_OUTPUT_LOGICAL_POSITION_EVENT: u16 = 0;
const XDG_OUTPUT_LOGICAL_SIZE_EVENT: u16 = 1;

/// `wl_output` event opcodes.
const WL_OUTPUT_GEOMETRY_EVENT: u16 = 0;
const WL_OUTPUT_MODE_EVENT: u16 = 1;
const WL_OUTPUT_SCALE_EVENT: u16 = 3;
const WL_OUTPUT_MODE_CURRENT: u32 = 0x1;

/// Sanity bounds for global logical desktop coordinates. Negative values are
/// valid on multi-monitor layouts where a monitor sits left of or above (0, 0).
const MIN_COORD: i64 = -65_536;
const MAX_COORD: i64 = 65_536;

/// Bounded I/O and helper timeouts so nothing can hang indefinitely.
#[cfg(unix)]
const SOCKET_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(unix)]
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(5);
/// Cap buffered incoming wire data per roundtrip (1 MiB).
#[cfg(unix)]
const MAX_WIRE_BUFFER: usize = 1024 * 1024;
/// Cap Hyprland IPC response bytes (2 MiB).
#[cfg(unix)]
const MAX_IPC_RESPONSE: usize = 2 * 1024 * 1024;

/// Maximum wheel scroll notches per call.
const MAX_SCROLL_STEPS: u32 = 30;
/// Pixels per discrete wheel notch (matches standard Wayland / libinput 15px).
const WHEEL_PIXELS_PER_NOTCH: i32 = 15;

/// Timing between pointer warp/press/release/double-click.
#[cfg(unix)]
const SETTLE_AFTER_MOVE: Duration = Duration::from_millis(35);
#[cfg(unix)]
const BUTTON_HOLD_TIME: Duration = Duration::from_millis(25);
#[cfg(unix)]
const DOUBLE_CLICK_GAP: Duration = Duration::from_millis(60);
#[cfg(unix)]
const SCROLL_STEP_GAP: Duration = Duration::from_millis(12);

// ---------------------------------------------------------------------------
// Public (`pub(crate)`) API
// ---------------------------------------------------------------------------

/// Validate global logical desktop coordinates `(x, y)`.
///
/// Negative values are valid when a secondary monitor sits to the left of or
/// above the primary monitor's `(0, 0)` origin.
#[allow(dead_code)]
pub(crate) fn validate_coords(x: i64, y: i64) -> Result<(i32, i32), String> {
    if !(MIN_COORD..=MAX_COORD).contains(&x) || !(MIN_COORD..=MAX_COORD).contains(&y) {
        return Err(format!(
            "coordinates ({x}, {y}) are outside valid desktop range ({MIN_COORD}..={MAX_COORD})"
        ));
    }
    Ok((x as i32, y as i32))
}

/// Map a button name (`"left"`, `"right"`, `"middle"`) to its Linux evdev
/// button code (`BTN_LEFT = 0x110`, `BTN_RIGHT = 0x111`, `BTN_MIDDLE = 0x112`).
#[allow(dead_code)]
pub(crate) fn button_code(button: &str) -> Result<u32, String> {
    match button {
        "left" => Ok(BTN_LEFT),
        "right" => Ok(BTN_RIGHT),
        "middle" => Ok(BTN_MIDDLE),
        other => Err(format!("button \"{other}\" is not left, right or middle")),
    }
}

/// Validate a scroll direction (`"up"`, `"down"`, `"left"`, `"right"`).
#[allow(dead_code)]
pub(crate) fn validate_scroll(direction: &str) -> Result<(), String> {
    scroll_axis_sign(direction).map(|_| ())
}

/// Probe whether the active Wayland compositor advertises
/// `zwlr_virtual_pointer_manager_v1` without sending any pointer input.
#[allow(dead_code)]
pub(crate) fn has_virtual_pointer(session_env: &[String]) -> Result<bool, String> {
    #[cfg(not(unix))]
    {
        let _ = session_env;
        Err("desktop pointer is Linux/Wayland only for now".into())
    }
    #[cfg(unix)]
    {
        let env = SessionEnv::from_pairs(session_env);
        match WaylandPointer::connect(&env, SOCKET_TIMEOUT) {
            Ok(pointer) => {
                drop(pointer);
                Ok(true)
            }
            Err(ConnectError::Unavailable(_)) => Ok(false),
            Err(ConnectError::Failed(e)) => Err(e),
        }
    }
}

/// Move the mouse cursor to global logical desktop coordinates `(x, y)`.
///
/// Uses Hyprland cursor positioning when on Hyprland (handling both Lua and
/// classic dispatchers, followed by a 1px virtual-pointer nudge so apps update
/// hover state), or `zwlr_virtual_pointer_v1::motion_absolute` mapped over the
/// compositor's logical output layout. Falls back to `ydotool` ONLY when
/// `zwlr_virtual_pointer_manager_v1` is unavailable.
#[allow(dead_code)]
pub(crate) fn move_cursor(x: i64, y: i64, session_env: &[String]) -> Result<(), String> {
    let (x, y) = validate_coords(x, y)?;
    #[cfg(not(unix))]
    {
        let _ = (x, y, session_env);
        Err("desktop pointer is Linux/Wayland only for now".into())
    }
    #[cfg(unix)]
    {
        let env = SessionEnv::from_pairs(session_env);
        match WaylandPointer::connect(&env, SOCKET_TIMEOUT) {
            Ok(mut pointer) => {
                move_cursor_wayland(&mut pointer, x, y, &env)?;
                Ok(())
            }
            Err(ConnectError::Unavailable(wayland_reason)) => {
                ydotool_move(x, y, &env)
                    .map_err(|yerr| format_fallback_error(&wayland_reason, &yerr))
            }
            Err(ConnectError::Failed(e)) => Err(e),
        }
    }
}

/// Move the cursor to global logical desktop coordinates `(x, y)` and click
/// `button` (`"left"`, `"right"`, or `"middle"`), single or double.
///
/// Speaks `zwlr_virtual_pointer_v1` directly over the Wayland socket (with
/// Hyprland cursor positioning or virtual-pointer absolute extent positioning).
/// Falls back to `ydotool` ONLY when `zwlr_virtual_pointer_manager_v1` is
/// unavailable.
#[allow(dead_code)]
pub(crate) fn click(
    x: i64,
    y: i64,
    button: &str,
    double: bool,
    session_env: &[String],
) -> Result<(), String> {
    let (x, y) = validate_coords(x, y)?;
    let code = button_code(button)?;
    #[cfg(not(unix))]
    {
        let _ = (x, y, code, double, session_env);
        Err("desktop pointer is Linux/Wayland only for now".into())
    }
    #[cfg(unix)]
    {
        let env = SessionEnv::from_pairs(session_env);
        match WaylandPointer::connect(&env, SOCKET_TIMEOUT) {
            Ok(mut pointer) => {
                move_cursor_wayland(&mut pointer, x, y, &env)?;
                std::thread::sleep(SETTLE_AFTER_MOVE);
                pointer.click_code(code, if double { 2 } else { 1 })
            }
            Err(ConnectError::Unavailable(wayland_reason)) => {
                ydotool_click(x, y, button, double, &env)
                    .map_err(|yerr| format_fallback_error(&wayland_reason, &yerr))
            }
            Err(ConnectError::Failed(e)) => Err(e),
        }
    }
}

/// Scroll `direction` (`"up"`, `"down"`, `"left"`, or `"right"`) by `steps`
/// wheel notches (clamped to `1..=30`), optionally moving the cursor to global
/// logical `(x, y)` first when `at` is `Some((x, y))`.
///
/// Falls back to `ydotool` ONLY when `zwlr_virtual_pointer_manager_v1` is
/// unavailable.
#[allow(dead_code)]
pub(crate) fn scroll(
    at: Option<(i64, i64)>,
    direction: &str,
    steps: u32,
    session_env: &[String],
) -> Result<(), String> {
    let target = match at {
        Some((x, y)) => Some(validate_coords(x, y)?),
        None => None,
    };
    let (axis, sign) = scroll_axis_sign(direction)?;
    let clamped_steps = clamp_scroll_steps(steps);
    #[cfg(not(unix))]
    {
        let _ = (target, axis, sign, clamped_steps, session_env);
        Err("desktop pointer is Linux/Wayland only for now".into())
    }
    #[cfg(unix)]
    {
        let env = SessionEnv::from_pairs(session_env);
        match WaylandPointer::connect(&env, SOCKET_TIMEOUT) {
            Ok(mut pointer) => {
                if let Some((x, y)) = target {
                    move_cursor_wayland(&mut pointer, x, y, &env)?;
                    std::thread::sleep(SETTLE_AFTER_MOVE);
                }
                pointer.scroll_axis(axis, sign, clamped_steps)
            }
            Err(ConnectError::Unavailable(wayland_reason)) => {
                ydotool_scroll(target, direction, clamped_steps, &env)
                    .map_err(|yerr| format_fallback_error(&wayland_reason, &yerr))
            }
            Err(ConnectError::Failed(e)) => Err(e),
        }
    }
}

// ---------------------------------------------------------------------------
// Button, Scroll & Fixed-Point Helpers (Pure)
// ---------------------------------------------------------------------------

fn ydotool_button_code(button: &str) -> Result<&'static str, String> {
    match button {
        "left" => Ok("0xC0"),
        "right" => Ok("0xC1"),
        "middle" => Ok("0xC2"),
        other => Err(format!("button \"{other}\" is not left, right or middle")),
    }
}

/// Map scroll direction to `(wl_pointer_axis, sign)`.
/// Wayland convention: vertical negative = up, vertical positive = down;
/// horizontal negative = left, horizontal positive = right.
fn scroll_axis_sign(direction: &str) -> Result<(u32, i32), String> {
    match direction {
        "up" => Ok((AXIS_VERTICAL, -1)),
        "down" => Ok((AXIS_VERTICAL, 1)),
        "left" => Ok((AXIS_HORIZONTAL, -1)),
        "right" => Ok((AXIS_HORIZONTAL, 1)),
        other => Err(format!(
            "scroll direction \"{other}\" is not up, down, left or right"
        )),
    }
}

fn clamp_scroll_steps(steps: u32) -> u32 {
    steps.clamp(1, MAX_SCROLL_STEPS)
}

/// Convert an integer pixel value into Wayland `wl_fixed_t` (24.8 signed fixed).
fn wl_fixed(value: i32) -> i32 {
    value.saturating_mul(256)
}

fn format_fallback_error(wayland_reason: &str, ydotool_error: &str) -> String {
    format!(
        "native Wayland pointer is unavailable ({wayland_reason}), and ydotool fallback failed: {ydotool_error}"
    )
}

// ---------------------------------------------------------------------------
// Session Environment Resolution
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SessionEnv {
    /// Explicit overrides from caller's `session_env` (`"KEY=VALUE"` pairs).
    /// An empty string explicitly suppresses fallback to `std::env`.
    overrides: HashMap<String, String>,
    /// Ordered `KEY=VALUE` list to forward to fallback subprocesses.
    pairs: Vec<String>,
}

impl SessionEnv {
    fn from_pairs(pairs: &[String]) -> Self {
        let mut overrides = HashMap::new();
        for pair in pairs {
            if let Some((k, v)) = pair.split_once('=') {
                if !k.is_empty() {
                    overrides.insert(k.to_string(), v.to_string());
                }
            }
        }
        Self {
            overrides,
            pairs: pairs.to_vec(),
        }
    }

    fn get(&self, key: &str) -> Option<String> {
        if let Some(val) = self.overrides.get(key) {
            return (!val.is_empty()).then(|| val.clone());
        }
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }

    /// Resolve the Wayland display socket path:
    /// - absolute `$WAYLAND_DISPLAY` is used directly
    /// - relative `$WAYLAND_DISPLAY` (or default `"wayland-0"`) is joined under `$XDG_RUNTIME_DIR`
    fn wayland_socket_path(&self) -> Result<PathBuf, String> {
        let display = self
            .get("WAYLAND_DISPLAY")
            .unwrap_or_else(|| "wayland-0".to_string());
        if display.starts_with('/') {
            return Ok(PathBuf::from(display));
        }
        let runtime = self.get("XDG_RUNTIME_DIR").ok_or_else(|| {
            "XDG_RUNTIME_DIR is not set and WAYLAND_DISPLAY is not an absolute path".to_string()
        })?;
        Ok(PathBuf::from(runtime).join(display))
    }

    /// Candidate Hyprland IPC socket paths if `HYPRLAND_INSTANCE_SIGNATURE` is set.
    fn hyprland_socket_paths(&self) -> Vec<PathBuf> {
        let Some(sig) = self.get("HYPRLAND_INSTANCE_SIGNATURE") else {
            return Vec::new();
        };
        if sig.contains('/') || sig.contains('\0') || sig == "." || sig == ".." {
            return Vec::new();
        }
        let mut paths = Vec::new();
        if let Some(runtime) = self.get("XDG_RUNTIME_DIR") {
            paths.push(PathBuf::from(runtime).join("hypr").join(&sig).join(".socket.sock"));
        }
        paths.push(PathBuf::from("/tmp/hypr").join(&sig).join(".socket.sock"));
        paths
    }
}

// ---------------------------------------------------------------------------
// Wayland Wire Protocol Encoding & Decoding (Pure, Native Endian)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct WireMessage {
    object_id: u32,
    opcode: u16,
    body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RegistryGlobal {
    name: u32,
    interface: String,
    version: u32,
}

/// Encode a Wayland wire string: 4-byte length (including trailing NUL),
/// UTF-8 bytes + NUL, padded with NUL bytes to a 4-byte boundary.
fn encode_wl_string(text: &str) -> Result<Vec<u8>, String> {
    let len_with_nul = text
        .len()
        .checked_add(1)
        .ok_or_else(|| "Wayland string length overflow".to_string())?;
    let len_u32 = u32::try_from(len_with_nul)
        .map_err(|_| "Wayland string exceeds u32 length".to_string())?;
    let padded = (len_with_nul + 3) & !3;
    let mut out = Vec::with_capacity(4 + padded);
    out.extend_from_slice(&len_u32.to_ne_bytes());
    out.extend_from_slice(text.as_bytes());
    out.push(0);
    while out.len() < 4 + padded {
        out.push(0);
    }
    Ok(out)
}

/// Decode a Wayland wire string starting at `offset` within `body`.
/// Returns `(decoded_string, next_offset)`.
fn decode_wl_string(body: &[u8], offset: usize) -> Result<(String, usize), String> {
    let header_end = offset
        .checked_add(4)
        .ok_or_else(|| "Wayland string offset overflow".to_string())?;
    if header_end > body.len() {
        return Err("truncated Wayland string length".into());
    }
    let size = u32::from_ne_bytes(
        body[offset..header_end]
            .try_into()
            .expect("slice length is 4"),
    ) as usize;
    if size == 0 {
        return Ok((String::new(), header_end));
    }
    let padded = size
        .checked_add(3)
        .map(|n| n & !3)
        .ok_or_else(|| "Wayland string size overflow".to_string())?;
    let data_end = header_end
        .checked_add(padded)
        .ok_or_else(|| "Wayland string end overflow".to_string())?;
    if data_end > body.len() {
        return Err(format!(
            "truncated Wayland string payload (need {padded} bytes, have {})",
            body.len() - header_end
        ));
    }
    let raw = &body[header_end..header_end + size - 1];
    Ok((String::from_utf8_lossy(raw).into_owned(), data_end))
}

/// Frame a Wayland request/event: 8-byte header (`object_id`, `(size << 16) | opcode`) + body.
fn encode_message(object_id: u32, opcode: u16, body: &[u8]) -> Result<Vec<u8>, String> {
    if body.len() % 4 != 0 {
        return Err(format!(
            "Wayland message body length {} is not 4-byte aligned",
            body.len()
        ));
    }
    let total = 8usize
        .checked_add(body.len())
        .ok_or_else(|| "Wayland message size overflow".to_string())?;
    if total > u16::MAX as usize {
        return Err(format!(
            "Wayland message size {total} exceeds 65535-byte wire limit"
        ));
    }
    let word = ((total as u32) << 16) | u32::from(opcode);
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&object_id.to_ne_bytes());
    out.extend_from_slice(&word.to_ne_bytes());
    out.extend_from_slice(body);
    Ok(out)
}

/// Pop the next complete Wayland message from `buf`, if available.
/// Rejects invalid frame sizes (`< 8` or not 4-byte aligned) so malformed input
/// cannot panic or cause an infinite loop.
fn decode_next_message(buf: &mut Vec<u8>) -> Result<Option<WireMessage>, String> {
    if buf.len() < 8 {
        return Ok(None);
    }
    let object_id = u32::from_ne_bytes(buf[0..4].try_into().expect("slice length is 4"));
    let word = u32::from_ne_bytes(buf[4..8].try_into().expect("slice length is 4"));
    let size = (word >> 16) as usize;
    let opcode = (word & 0xffff) as u16;
    if size < 8 || size % 4 != 0 {
        return Err(format!("invalid Wayland message frame size {size}"));
    }
    if buf.len() < size {
        return Ok(None);
    }
    let body = buf[8..size].to_vec();
    buf.drain(..size);
    Ok(Some(WireMessage {
        object_id,
        opcode,
        body,
    }))
}

fn read_u32(body: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "Wayland u32 offset overflow".to_string())?;
    if end > body.len() {
        return Err("truncated Wayland u32 argument".into());
    }
    Ok(u32::from_ne_bytes(
        body[offset..end].try_into().expect("slice length is 4"),
    ))
}

fn read_i32(body: &[u8], offset: usize) -> Result<i32, String> {
    Ok(read_u32(body, offset)? as i32)
}

fn decode_registry_global(body: &[u8]) -> Result<RegistryGlobal, String> {
    let name = read_u32(body, 0)?;
    let (interface, next) = decode_wl_string(body, 4)?;
    let version = read_u32(body, next)?;
    Ok(RegistryGlobal {
        name,
        interface,
        version,
    })
}

fn decode_display_error(body: &[u8]) -> Result<(u32, u32, String), String> {
    let object_id = read_u32(body, 0)?;
    let code = read_u32(body, 4)?;
    let (message, _) = decode_wl_string(body, 8)?;
    Ok((object_id, code, message))
}

fn encode_registry_bind(
    registry_id: u32,
    name: u32,
    interface: &str,
    version: u32,
    new_id: u32,
) -> Result<Vec<u8>, String> {
    let encoded_iface = encode_wl_string(interface)?;
    let mut body = Vec::with_capacity(12 + encoded_iface.len());
    body.extend_from_slice(&name.to_ne_bytes());
    body.extend_from_slice(&encoded_iface);
    body.extend_from_slice(&version.to_ne_bytes());
    body.extend_from_slice(&new_id.to_ne_bytes());
    encode_message(registry_id, WL_REGISTRY_BIND, &body)
}

fn encode_create_virtual_pointer(manager_id: u32, pointer_id: u32) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(8);
    body.extend_from_slice(&0u32.to_ne_bytes()); // seat = NULL
    body.extend_from_slice(&pointer_id.to_ne_bytes());
    encode_message(manager_id, VP_MANAGER_CREATE_VIRTUAL_POINTER, &body)
}

fn encode_motion(pointer_id: u32, time_ms: u32, dx_fixed: i32, dy_fixed: i32) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(12);
    body.extend_from_slice(&time_ms.to_ne_bytes());
    body.extend_from_slice(&dx_fixed.to_ne_bytes());
    body.extend_from_slice(&dy_fixed.to_ne_bytes());
    encode_message(pointer_id, VP_MOTION, &body)
}

fn encode_motion_absolute(
    pointer_id: u32,
    time_ms: u32,
    x: u32,
    y: u32,
    x_extent: u32,
    y_extent: u32,
) -> Result<Vec<u8>, String> {
    if x_extent == 0 || y_extent == 0 {
        return Err("motion_absolute requires non-zero x_extent and y_extent".into());
    }
    if x > x_extent || y > y_extent {
        return Err(format!(
            "motion_absolute position ({x}, {y}) exceeds extent ({x_extent}x{y_extent})"
        ));
    }
    let mut body = Vec::with_capacity(20);
    body.extend_from_slice(&time_ms.to_ne_bytes());
    body.extend_from_slice(&x.to_ne_bytes());
    body.extend_from_slice(&y.to_ne_bytes());
    body.extend_from_slice(&x_extent.to_ne_bytes());
    body.extend_from_slice(&y_extent.to_ne_bytes());
    encode_message(pointer_id, VP_MOTION_ABSOLUTE, &body)
}

fn encode_button(pointer_id: u32, time_ms: u32, button: u32, pressed: bool) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(12);
    body.extend_from_slice(&time_ms.to_ne_bytes());
    body.extend_from_slice(&button.to_ne_bytes());
    body.extend_from_slice(&u32::from(pressed).to_ne_bytes());
    encode_message(pointer_id, VP_BUTTON, &body)
}

fn encode_frame(pointer_id: u32) -> Result<Vec<u8>, String> {
    encode_message(pointer_id, VP_FRAME, &[])
}

fn encode_axis_source(pointer_id: u32, source: u32) -> Result<Vec<u8>, String> {
    encode_message(pointer_id, VP_AXIS_SOURCE, &source.to_ne_bytes())
}

fn encode_axis_discrete(
    pointer_id: u32,
    time_ms: u32,
    axis: u32,
    value_fixed: i32,
    discrete: i32,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(16);
    body.extend_from_slice(&time_ms.to_ne_bytes());
    body.extend_from_slice(&axis.to_ne_bytes());
    body.extend_from_slice(&value_fixed.to_ne_bytes());
    body.extend_from_slice(&discrete.to_ne_bytes());
    encode_message(pointer_id, VP_AXIS_DISCRETE, &body)
}

// ---------------------------------------------------------------------------
// Monitor & Output Layout Geometry (Pure)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct OutputRect {
    name: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Parse Hyprland `j/monitors` JSON into logical monitor rectangles, accounting
/// for fractional scaling and 90°/270° rotation (`transform % 2 == 1`).
fn parse_hyprland_monitors(json_text: &str) -> Vec<OutputRect> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json_text)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in items {
        if m["disabled"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(phys_w) = m["width"].as_f64() else { continue };
        let Some(phys_h) = m["height"].as_f64() else { continue };
        let scale = m["scale"].as_f64().unwrap_or(1.0);
        if phys_w <= 0.0 || phys_h <= 0.0 || !scale.is_finite() || scale <= 0.0 {
            continue;
        }
        let (mut w, mut h) = ((phys_w / scale).ceil() as i32, (phys_h / scale).ceil() as i32);
        if m["transform"].as_i64().unwrap_or(0) % 2 != 0 {
            std::mem::swap(&mut w, &mut h);
        }
        if w <= 0 || h <= 0 {
            continue;
        }
        let Some(x) = m["x"].as_i64().and_then(|v| i32::try_from(v).ok()) else {
            continue;
        };
        let Some(y) = m["y"].as_i64().and_then(|v| i32::try_from(v).ok()) else {
            continue;
        };
        let name = m["name"].as_str().unwrap_or("monitor").to_string();
        out.push(OutputRect { name, x, y, w, h });
    }
    out
}

/// Verify `(x, y)` falls on at least one active monitor rectangle when monitor
/// metadata is known.
fn validate_in_monitors(x: i32, y: i32, monitors: &[OutputRect]) -> Result<(), String> {
    if monitors.is_empty() {
        return Ok(());
    }
    let inside = monitors.iter().any(|m| {
        let right = i64::from(m.x) + i64::from(m.w);
        let bottom = i64::from(m.y) + i64::from(m.h);
        i64::from(x) >= i64::from(m.x)
            && i64::from(x) < right
            && i64::from(y) >= i64::from(m.y)
            && i64::from(y) < bottom
    });
    if inside {
        return Ok(());
    }
    let regions: Vec<String> = monitors
        .iter()
        .map(|m| format!("{}: {},{} {}x{}", m.name, m.x, m.y, m.w, m.h))
        .collect();
    Err(format!(
        "coordinates ({x}, {y}) are outside all connected monitors ({})",
        regions.join("; ")
    ))
}

/// Compute the combined bounding box of all logical Wayland outputs.
fn layout_bounds(outputs: &[OutputRect]) -> Option<OutputRect> {
    let mut min_x = i64::MAX;
    let mut min_y = i64::MAX;
    let mut max_x = i64::MIN;
    let mut max_y = i64::MIN;
    let mut any = false;
    for o in outputs {
        if o.w <= 0 || o.h <= 0 {
            continue;
        }
        any = true;
        min_x = min_x.min(i64::from(o.x));
        min_y = min_y.min(i64::from(o.y));
        max_x = max_x.max(i64::from(o.x) + i64::from(o.w));
        max_y = max_y.max(i64::from(o.y) + i64::from(o.h));
    }
    if !any || max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some(OutputRect {
        name: "layout".into(),
        x: i32::try_from(min_x).ok()?,
        y: i32::try_from(min_y).ok()?,
        w: i32::try_from(max_x - min_x).ok()?,
        h: i32::try_from(max_y - min_y).ok()?,
    })
}

/// Map a global logical `(x, y)` coordinate into `(rel_x, rel_y, x_extent, y_extent)`
/// suitable for `zwlr_virtual_pointer_v1::motion_absolute`.
fn map_to_layout_extent(x: i32, y: i32, bounds: &OutputRect) -> Result<(u32, u32, u32, u32), String> {
    if bounds.w <= 0 || bounds.h <= 0 {
        return Err("compositor reported an empty output layout".into());
    }
    let min_x = i64::from(bounds.x);
    let min_y = i64::from(bounds.y);
    let max_x = min_x + i64::from(bounds.w);
    let max_y = min_y + i64::from(bounds.h);
    if i64::from(x) < min_x || i64::from(x) >= max_x || i64::from(y) < min_y || i64::from(y) >= max_y
    {
        return Err(format!(
            "coordinates ({x}, {y}) are outside desktop layout bounds ({},{} {}x{})",
            bounds.x, bounds.y, bounds.w, bounds.h
        ));
    }
    Ok((
        (i64::from(x) - min_x) as u32,
        (i64::from(y) - min_y) as u32,
        bounds.w as u32,
        bounds.h as u32,
    ))
}

// ---------------------------------------------------------------------------
// Wayland Socket Client (`#[cfg(unix)]`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[derive(Debug)]
enum ConnectError {
    /// No Wayland socket or compositor does not advertise `zwlr_virtual_pointer_manager_v1`.
    /// Eligible for `ydotool` fallback.
    Unavailable(String),
    /// Protocol or unexpected runtime failure after the protocol was found.
    Failed(String),
}

#[cfg(unix)]
struct WaylandPointer {
    stream: UnixStream,
    read_buf: Vec<u8>,
    next_id: u32,
    registry_id: u32,
    manager_id: u32,
    pointer_id: u32,
    globals: Vec<RegistryGlobal>,
    started: Instant,
    timeout: Duration,
}

#[cfg(unix)]
impl WaylandPointer {
    fn connect(env: &SessionEnv, timeout: Duration) -> Result<Self, ConnectError> {
        let path = env
            .wayland_socket_path()
            .map_err(ConnectError::Unavailable)?;
        let stream = UnixStream::connect(&path).map_err(|e| {
            ConnectError::Unavailable(format!(
                "cannot connect to Wayland socket {}: {e}",
                path.display()
            ))
        })?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| ConnectError::Failed(format!("Wayland socket timeout setup failed: {e}")))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|e| ConnectError::Failed(format!("Wayland socket timeout setup failed: {e}")))?;

        let mut client = Self {
            stream,
            read_buf: Vec::with_capacity(4096),
            next_id: 2,
            registry_id: 0,
            manager_id: 0,
            pointer_id: 0,
            globals: Vec::new(),
            started: Instant::now(),
            timeout,
        };

        let registry_id = client.alloc_id();
        client.registry_id = registry_id;
        let get_reg = encode_message(
            WL_DISPLAY_ID,
            WL_DISPLAY_GET_REGISTRY,
            &registry_id.to_ne_bytes(),
        )
        .map_err(ConnectError::Failed)?;
        client.send_raw(&get_reg).map_err(ConnectError::Failed)?;

        let mut globals = Vec::new();
        client
            .roundtrip(|msg| {
                if msg.object_id == registry_id && msg.opcode == WL_REGISTRY_GLOBAL_EVENT {
                    if let Ok(global) = decode_registry_global(&msg.body) {
                        globals.push(global);
                    }
                }
            })
            .map_err(ConnectError::Failed)?;

        let Some(manager_global) = globals
            .iter()
            .find(|g| g.interface == VIRTUAL_POINTER_MANAGER)
            .cloned()
        else {
            return Err(ConnectError::Unavailable(format!(
                "compositor does not advertise {VIRTUAL_POINTER_MANAGER}"
            )));
        };

        let manager_id = client.alloc_id();
        let bind_msg = encode_registry_bind(
            registry_id,
            manager_global.name,
            VIRTUAL_POINTER_MANAGER,
            1,
            manager_id,
        )
        .map_err(ConnectError::Failed)?;
        client.send_raw(&bind_msg).map_err(ConnectError::Failed)?;

        let pointer_id = client.alloc_id();
        let create_msg =
            encode_create_virtual_pointer(manager_id, pointer_id).map_err(ConnectError::Failed)?;
        client.send_raw(&create_msg).map_err(ConnectError::Failed)?;

        client.manager_id = manager_id;
        client.pointer_id = pointer_id;
        client.globals = globals;

        client.roundtrip(|_| {}).map_err(ConnectError::Failed)?;
        Ok(client)
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn timestamp_ms(&self) -> u32 {
        (self.started.elapsed().as_millis() & 0xffff_ffff) as u32
    }

    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream
            .set_write_timeout(Some(self.timeout))
            .map_err(|e| format!("Wayland write timeout setup failed: {e}"))?;
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("Wayland write failed: {e}"))
    }

    /// Wait until the compositor finishes processing all prior requests, with a
    /// strict wall-clock deadline so a silent or flooding peer cannot hang.
    fn roundtrip<F: FnMut(&WireMessage)>(&mut self, mut on_event: F) -> Result<(), String> {
        let callback_id = self.alloc_id();
        let sync_msg =
            encode_message(WL_DISPLAY_ID, WL_DISPLAY_SYNC, &callback_id.to_ne_bytes())?;
        self.send_raw(&sync_msg)?;

        let deadline = Instant::now() + self.timeout;
        let mut chunk = [0u8; 8192];
        loop {
            while let Some(msg) = decode_next_message(&mut self.read_buf)? {
                if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_ERROR_EVENT {
                    if let Ok((obj, code, text)) = decode_display_error(&msg.body) {
                        return Err(format!(
                            "Wayland compositor error on object {obj} (code {code}): {text}"
                        ));
                    }
                    return Err("Wayland compositor refused the request".into());
                }
                if msg.object_id == callback_id {
                    return Ok(());
                }
                on_event(&msg);
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "Wayland compositor timed out after {}ms waiting for roundtrip",
                    self.timeout.as_millis()
                ));
            }
            self.stream
                .set_read_timeout(Some(remaining))
                .map_err(|e| format!("Wayland read timeout setup failed: {e}"))?;

            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("Wayland compositor closed the connection".into()),
                Ok(n) => {
                    if self.read_buf.len() + n > MAX_WIRE_BUFFER {
                        return Err("Wayland wire buffer exceeded safety limit".into());
                    }
                    self.read_buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
                {
                    return Err(format!(
                        "Wayland compositor timed out after {}ms waiting for roundtrip",
                        self.timeout.as_millis()
                    ));
                }
                Err(e) => return Err(format!("Wayland read failed: {e}")),
            }
        }
    }

    fn frame(&mut self) -> Result<(), String> {
        let msg = encode_frame(self.pointer_id)?;
        self.send_raw(&msg)?;
        self.roundtrip(|_| {})
    }

    /// Send a 1-pixel wiggle (`+1`, then `-1`) so Wayland/XWayland clients
    /// register hover focus at a compositor-warped cursor position.
    fn nudge(&mut self) -> Result<(), String> {
        for step in [1, -1] {
            let msg = encode_motion(self.pointer_id, self.timestamp_ms(), wl_fixed(step), 0)?;
            self.send_raw(&msg)?;
            self.frame()?;
        }
        Ok(())
    }

    fn motion_absolute(
        &mut self,
        x: u32,
        y: u32,
        x_extent: u32,
        y_extent: u32,
    ) -> Result<(), String> {
        let msg = encode_motion_absolute(
            self.pointer_id,
            self.timestamp_ms(),
            x,
            y,
            x_extent,
            y_extent,
        )?;
        self.send_raw(&msg)?;
        self.frame()
    }

    fn button(&mut self, code: u32, pressed: bool) -> Result<(), String> {
        let msg = encode_button(self.pointer_id, self.timestamp_ms(), code, pressed)?;
        self.send_raw(&msg)?;
        self.frame()
    }

    fn click_code(&mut self, code: u32, count: u32) -> Result<(), String> {
        for i in 0..count {
            if i > 0 {
                std::thread::sleep(DOUBLE_CLICK_GAP);
            }
            self.button(code, true)?;
            std::thread::sleep(BUTTON_HOLD_TIME);
            self.button(code, false)?;
        }
        Ok(())
    }

    fn scroll_axis(&mut self, axis: u32, sign: i32, steps: u32) -> Result<(), String> {
        let value = wl_fixed(WHEEL_PIXELS_PER_NOTCH * sign);
        for i in 0..steps {
            if i > 0 {
                std::thread::sleep(SCROLL_STEP_GAP);
            }
            let src = encode_axis_source(self.pointer_id, AXIS_SOURCE_WHEEL)?;
            let disc = encode_axis_discrete(
                self.pointer_id,
                self.timestamp_ms(),
                axis,
                value,
                sign,
            )?;
            self.send_raw(&src)?;
            self.send_raw(&disc)?;
            self.frame()?;
        }
        Ok(())
    }

    /// Query logical desktop output bounding box via `zxdg_output_manager_v1`
    /// (preferred, accounts for fractional scale & rotation) or `wl_output`.
    fn query_output_layout(&mut self) -> Result<Option<OutputRect>, String> {
        let wl_outputs: Vec<RegistryGlobal> = self
            .globals
            .iter()
            .filter(|g| g.interface == WL_OUTPUT_INTERFACE)
            .cloned()
            .collect();
        if wl_outputs.is_empty() {
            return Ok(None);
        }

        let xdg_mgr_global = self
            .globals
            .iter()
            .find(|g| g.interface == XDG_OUTPUT_MANAGER)
            .cloned();

        let xdg_mgr_id = if let Some(mgr) = xdg_mgr_global {
            let id = self.alloc_id();
            let bind = encode_registry_bind(
                self.registry_id,
                mgr.name,
                XDG_OUTPUT_MANAGER,
                mgr.version.min(3).max(1),
                id,
            )?;
            self.send_raw(&bind)?;
            Some(id)
        } else {
            None
        };

        #[derive(Default)]
        struct PendingOutput {
            xdg_pos: Option<(i32, i32)>,
            xdg_size: Option<(i32, i32)>,
            wl_pos: Option<(i32, i32)>,
            wl_mode: Option<(i32, i32)>,
            wl_scale: i32,
        }

        let mut wl_to_idx: HashMap<u32, usize> = HashMap::new();
        let mut xdg_to_idx: HashMap<u32, usize> = HashMap::new();
        let mut pending: Vec<PendingOutput> = Vec::with_capacity(wl_outputs.len());
        let mut xdg_ids: Vec<u32> = Vec::new();

        for global in &wl_outputs {
            let idx = pending.len();
            pending.push(PendingOutput {
                wl_scale: 1,
                ..Default::default()
            });
            let out_id = self.alloc_id();
            let bind = encode_registry_bind(
                self.registry_id,
                global.name,
                WL_OUTPUT_INTERFACE,
                global.version.min(2).max(1),
                out_id,
            )?;
            self.send_raw(&bind)?;
            wl_to_idx.insert(out_id, idx);

            if let Some(mgr_id) = xdg_mgr_id {
                let xdg_id = self.alloc_id();
                let mut body = Vec::with_capacity(8);
                body.extend_from_slice(&xdg_id.to_ne_bytes());
                body.extend_from_slice(&out_id.to_ne_bytes());
                let req = encode_message(mgr_id, XDG_OUTPUT_MANAGER_GET_XDG_OUTPUT, &body)?;
                self.send_raw(&req)?;
                xdg_to_idx.insert(xdg_id, idx);
                xdg_ids.push(xdg_id);
            }
        }

        self.roundtrip(|msg| {
            if let Some(&idx) = xdg_to_idx.get(&msg.object_id) {
                match msg.opcode {
                    XDG_OUTPUT_LOGICAL_POSITION_EVENT => {
                        if let (Ok(x), Ok(y)) = (read_i32(&msg.body, 0), read_i32(&msg.body, 4)) {
                            pending[idx].xdg_pos = Some((x, y));
                        }
                    }
                    XDG_OUTPUT_LOGICAL_SIZE_EVENT => {
                        if let (Ok(w), Ok(h)) = (read_i32(&msg.body, 0), read_i32(&msg.body, 4)) {
                            pending[idx].xdg_size = Some((w, h));
                        }
                    }
                    _ => {}
                }
            } else if let Some(&idx) = wl_to_idx.get(&msg.object_id) {
                match msg.opcode {
                    WL_OUTPUT_GEOMETRY_EVENT => {
                        if let (Ok(x), Ok(y)) = (read_i32(&msg.body, 0), read_i32(&msg.body, 4)) {
                            pending[idx].wl_pos = Some((x, y));
                        }
                    }
                    WL_OUTPUT_MODE_EVENT => {
                        if let (Ok(flags), Ok(w), Ok(h)) = (
                            read_u32(&msg.body, 0),
                            read_i32(&msg.body, 4),
                            read_i32(&msg.body, 8),
                        ) {
                            if flags & WL_OUTPUT_MODE_CURRENT != 0 {
                                pending[idx].wl_mode = Some((w, h));
                            }
                        }
                    }
                    WL_OUTPUT_SCALE_EVENT => {
                        if let Ok(scale) = read_i32(&msg.body, 0) {
                            if scale > 0 {
                                pending[idx].wl_scale = scale;
                            }
                        }
                    }
                    _ => {}
                }
            }
        })?;

        for xdg_id in xdg_ids {
            if let Ok(msg) = encode_message(xdg_id, XDG_OUTPUT_DESTROY, &[]) {
                let _ = self.send_raw(&msg);
            }
        }
        if let Some(mgr_id) = xdg_mgr_id {
            if let Ok(msg) = encode_message(mgr_id, XDG_OUTPUT_MANAGER_DESTROY, &[]) {
                let _ = self.send_raw(&msg);
            }
        }

        let rects: Vec<OutputRect> = pending
            .into_iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if let (Some((x, y)), Some((w, h))) = (p.xdg_pos, p.xdg_size) {
                    return Some(OutputRect {
                        name: format!("output-{i}"),
                        x,
                        y,
                        w,
                        h,
                    });
                }
                let (w, h) = p.wl_mode?;
                let (x, y) = p.wl_pos.unwrap_or((0, 0));
                let scale = p.wl_scale.max(1);
                Some(OutputRect {
                    name: format!("output-{i}"),
                    x,
                    y,
                    w: (w + scale - 1) / scale,
                    h: (h + scale - 1) / scale,
                })
            })
            .collect();

        Ok(layout_bounds(&rects))
    }
}

#[cfg(unix)]
impl Drop for WaylandPointer {
    fn drop(&mut self) {
        if self.pointer_id != 0 {
            if let Ok(msg) = encode_message(self.pointer_id, VP_DESTROY, &[]) {
                let _ = self.stream.write_all(&msg);
            }
        }
        if self.manager_id != 0 {
            if let Ok(msg) = encode_message(self.manager_id, VP_MANAGER_DESTROY, &[]) {
                let _ = self.stream.write_all(&msg);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Cursor Movement (Hyprland IPC / hyprctl + motion_absolute fallback)
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn move_cursor_wayland(
    pointer: &mut WaylandPointer,
    x: i32,
    y: i32,
    env: &SessionEnv,
) -> Result<(), String> {
    if env.get("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        match hyprland_move_cursor(x, y, env, SOCKET_TIMEOUT) {
            Ok(()) => {
                pointer.nudge()?;
                return Ok(());
            }
            Err(HyprlandMoveError::OutOfBounds(msg)) => return Err(msg),
            Err(HyprlandMoveError::Failed(hypr_err)) => {
                // If Hyprland IPC is unreachable (e.g. stale env var on another
                // wlroots compositor), try virtual pointer absolute positioning
                // before surfacing the Hyprland error.
                if let Ok(Some(bounds)) = pointer.query_output_layout() {
                    let (rx, ry, ex, ey) = map_to_layout_extent(x, y, &bounds)?;
                    return pointer.motion_absolute(rx, ry, ex, ey);
                }
                return Err(hypr_err);
            }
        }
    }

    let bounds = pointer.query_output_layout()?.ok_or_else(|| {
        "cannot position cursor: not on Hyprland and compositor reported no Wayland output geometry"
            .to_string()
    })?;
    let (rx, ry, ex, ey) = map_to_layout_extent(x, y, &bounds)?;
    pointer.motion_absolute(rx, ry, ex, ey)
}

#[cfg(unix)]
enum HyprlandMoveError {
    OutOfBounds(String),
    Failed(String),
}

#[cfg(unix)]
fn hyprland_socket_request(
    socket_path: &std::path::Path,
    command: &str,
    timeout: Duration,
) -> Result<String, String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|e| format!("cannot connect to Hyprland socket {}: {e}", socket_path.display()))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("Hyprland socket timeout setup failed: {e}"))?;
    stream
        .write_all(command.as_bytes())
        .map_err(|e| format!("Hyprland socket write failed: {e}"))?;

    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "Hyprland socket timed out after {}ms",
                timeout.as_millis()
            ));
        }
        stream
            .set_read_timeout(Some(remaining))
            .map_err(|e| format!("Hyprland socket timeout setup failed: {e}"))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() + n > MAX_IPC_RESPONSE {
                    return Err("Hyprland IPC response exceeded safety limit".into());
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                return Err(format!(
                    "Hyprland socket timed out after {}ms",
                    timeout.as_millis()
                ));
            }
            Err(e) => return Err(format!("Hyprland socket read failed: {e}")),
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(unix)]
fn hyprland_move_cursor(
    x: i32,
    y: i32,
    env: &SessionEnv,
    timeout: Duration,
) -> Result<(), HyprlandMoveError> {
    // Lua config (`hyprland.lua`) and classic config (`hyprland.conf`) accept
    // different dispatcher forms; both answer `"ok"` on success.
    let lua_cmd = format!("dispatch hl.dsp.cursor.move({{x={x},y={y}}})");
    let classic_cmd = format!("dispatch movecursor {x} {y}");

    let mut last_err = String::new();
    for path in env.hyprland_socket_paths() {
        if !path.exists() {
            continue;
        }
        if let Ok(monitors_json) = hyprland_socket_request(&path, "j/monitors", timeout) {
            let monitors = parse_hyprland_monitors(&monitors_json);
            if let Err(oob) = validate_in_monitors(x, y, &monitors) {
                return Err(HyprlandMoveError::OutOfBounds(oob));
            }
        }
        for cmd in [&lua_cmd, &classic_cmd] {
            match hyprland_socket_request(&path, cmd, timeout) {
                Ok(resp) if resp.trim() == "ok" => return Ok(()),
                Ok(resp) => last_err = format!("Hyprland refused cursor move: {}", resp.trim()),
                Err(e) => last_err = e,
            }
        }
    }

    // Fallback to `hyprctl dispatch` CLI in case the socket lives in a custom path.
    let lua_arg = format!("hl.dsp.cursor.move({{x={x},y={y}}})");
    let attempts: [&[&str]; 2] = [
        &["dispatch", &lua_arg],
        &["dispatch", "movecursor", &x.to_string(), &y.to_string()],
    ];
    for args in attempts {
        match run_bounded("hyprctl", args, env, SUBPROCESS_TIMEOUT) {
            Ok(out) if out.trim() == "ok" => return Ok(()),
            Ok(out) => last_err = format!("hyprctl refused cursor move: {}", out.trim()),
            Err(e) => last_err = e,
        }
    }

    Err(HyprlandMoveError::Failed(if last_err.is_empty() {
        "failed to move cursor via Hyprland".into()
    } else {
        last_err
    }))
}

// ---------------------------------------------------------------------------
// `ydotool` Fallback (ONLY when `zwlr_virtual_pointer_manager_v1` unavailable)
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn run_ydotool(args: &[&str], env: &SessionEnv) -> Result<(), String> {
    run_bounded("ydotool", args, env, SUBPROCESS_TIMEOUT)
        .map(|_| ())
        .map_err(|e| {
            if e.contains("not installed") || e.contains("No such file or directory") {
                "ydotool is not installed. Either use a Wayland compositor that supports zwlr_virtual_pointer_v1 (Hyprland, Sway, wlroots) or install ydotool and start ydotoold (systemctl --user enable --now ydotool).".to_string()
            } else if e.contains("socket") || e.contains("connect") {
                format!(
                    "ydotool daemon is not reachable: {e}. Start it with `systemctl --user enable --now ydotool`."
                )
            } else {
                e
            }
        })
}

#[cfg(unix)]
fn ydotool_move(x: i32, y: i32, env: &SessionEnv) -> Result<(), String> {
    let xs = x.to_string();
    let ys = y.to_string();
    run_ydotool(&["mousemove", "--absolute", "-x", &xs, "-y", &ys], env)
}

#[cfg(unix)]
fn ydotool_click(
    x: i32,
    y: i32,
    button: &str,
    double: bool,
    env: &SessionEnv,
) -> Result<(), String> {
    let code = ydotool_button_code(button)?;
    ydotool_move(x, y, env)?;
    if double {
        run_ydotool(&["click", "--repeat", "2", "--next-delay", "120", code], env)
    } else {
        run_ydotool(&["click", code], env)
    }
}

#[cfg(unix)]
fn ydotool_scroll(
    at: Option<(i32, i32)>,
    direction: &str,
    steps: u32,
    env: &SessionEnv,
) -> Result<(), String> {
    if let Some((x, y)) = at {
        ydotool_move(x, y, env)?;
    }
    let steps_i = steps as i32;
    let (dx, dy) = match direction {
        "up" => (0, steps_i),
        "down" => (0, -steps_i),
        "left" => (-steps_i, 0),
        "right" => (steps_i, 0),
        other => {
            return Err(format!(
                "scroll direction \"{other}\" is not up, down, left or right"
            ));
        }
    };
    let xs = dx.to_string();
    let ys = dy.to_string();
    run_ydotool(&["mousemove", "--wheel", "-x", &xs, "-y", &ys], env)
}

// ---------------------------------------------------------------------------
// Pure-`std` Bounded Subprocess Helper (`#[cfg(unix)]`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn is_secret_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("MUSE_CLIENT_")
        || [
            "TOKEN",
            "SECRET",
            "PASSWORD",
            "PASSWD",
            "API_KEY",
            "APIKEY",
            "CREDENTIAL",
            "PRIVATE_KEY",
            "COOKIE",
        ]
        .iter()
        .any(|word| upper.contains(word))
}

/// Run a helper program with a strict timeout, scrubbed secret env vars, and
/// `session_env` applied. Does not depend on Tokio so it works from any thread.
#[cfg(unix)]
fn run_bounded(
    program: &str,
    args: &[&str],
    env: &SessionEnv,
    timeout: Duration,
) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (k, _) in std::env::vars_os() {
        if k.to_str().is_none_or(is_secret_env) {
            cmd.env_remove(k);
        }
    }
    for pair in &env.pairs {
        if let Some((k, v)) = pair.split_once('=') {
            if !k.is_empty() && !is_secret_env(k) {
                cmd.env(k, v);
            }
        }
    }

    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            format!("{program} is not installed or not on PATH: {e}")
        } else {
            format!("failed to run {program}: {e}")
        }
    })?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let (status_res, stdout_bytes, stderr_bytes) = std::thread::scope(|scope| {
        let out_reader = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stdout_pipe.take() {
                let _ = pipe.by_ref().take(65_536).read_to_end(&mut buf);
            }
            buf
        });
        let err_reader = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stderr_pipe.take() {
                let _ = pipe.by_ref().take(65_536).read_to_end(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + timeout;
        let status_res = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!(
                            "{program} timed out after {}s",
                            timeout.as_secs()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("failed waiting for {program}: {e}"));
                }
            }
        };

        let out = out_reader.join().unwrap_or_default();
        let err = err_reader.join().unwrap_or_default();
        (status_res, out, err)
    });

    let status = status_res?;
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        if stderr.is_empty() {
            Err(format!("{program} exited with status {status}"))
        } else {
            Err(stderr)
        }
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_string_padding_and_roundtrip() {
        for (text, expected_total_len) in [
            ("", 8),                                  // 4 (len=1) + 1 ('\0') + 3 pad
            ("a", 8),                                 // 4 (len=2) + 2 + 2 pad
            ("ab", 8),                                // 4 (len=3) + 3 + 1 pad
            ("abc", 8),                               // 4 (len=4) + 4 + 0 pad
            ("abcd", 12),                             // 4 (len=5) + 5 + 3 pad
            ("wl_output", 16),                        // 4 (len=10) + 10 + 2 pad
            ("zwlr_virtual_pointer_manager_v1", 36),  // 4 (len=32) + 32 + 0 pad
            ("zwlr_virtual_pointer_manager_v1x", 40), // 4 (len=33) + 33 + 3 pad
        ] {
            let encoded = encode_wl_string(text).unwrap();
            assert_eq!(encoded.len(), expected_total_len, "for {text:?}");
            assert_eq!(encoded.len() % 4, 0);
            let declared_len = u32::from_ne_bytes(encoded[0..4].try_into().unwrap()) as usize;
            assert_eq!(declared_len, text.len() + 1);
            assert_eq!(encoded[4 + text.len()], 0, "must be NUL-terminated");
            assert!(
                encoded[4 + text.len()..].iter().all(|&b| b == 0),
                "padding bytes must be zero"
            );
            let (decoded, next) = decode_wl_string(&encoded, 0).unwrap();
            assert_eq!(decoded, text);
            assert_eq!(next, encoded.len());
        }

        // Null Wayland string (length = 0) decodes cleanly to empty string.
        let (decoded, next) = decode_wl_string(&0u32.to_ne_bytes(), 0).unwrap();
        assert_eq!(decoded, "");
        assert_eq!(next, 4);

        // Truncated string payloads fail safely instead of panicking.
        assert!(decode_wl_string(&[1, 0], 0).is_err());
        let mut bad = Vec::new();
        bad.extend_from_slice(&10u32.to_ne_bytes());
        bad.extend_from_slice(b"short");
        assert!(decode_wl_string(&bad, 0).is_err());
    }

    #[test]
    fn wire_message_encoding_decoding_and_validation() {
        let mut body = Vec::new();
        body.extend_from_slice(&42u32.to_ne_bytes());
        body.extend_from_slice(&(-5i32).to_ne_bytes());

        let wire = encode_message(7, 3, &body).unwrap();
        assert_eq!(wire.len(), 16);
        assert_eq!(u32::from_ne_bytes(wire[0..4].try_into().unwrap()), 7);
        let word = u32::from_ne_bytes(wire[4..8].try_into().unwrap());
        assert_eq!(word >> 16, 16);
        assert_eq!(word & 0xffff, 3);

        // Fragmented reads return None until complete.
        let mut buf = wire[..6].to_vec();
        assert_eq!(decode_next_message(&mut buf).unwrap(), None);
        buf.extend_from_slice(&wire[6..12]);
        assert_eq!(decode_next_message(&mut buf).unwrap(), None);
        buf.extend_from_slice(&wire[12..]);
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.object_id, 7);
        assert_eq!(msg.opcode, 3);
        assert_eq!(msg.body, body);
        assert!(buf.is_empty());

        // Unaligned outgoing body is rejected.
        assert!(encode_message(1, 0, &[1, 2, 3]).is_err());

        // Malformed incoming frame sizes (< 8 or unaligned) return Err, never panic.
        let mut zero_size = Vec::new();
        zero_size.extend_from_slice(&1u32.to_ne_bytes());
        zero_size.extend_from_slice(&0u32.to_ne_bytes());
        assert!(decode_next_message(&mut zero_size).is_err());

        let mut unaligned_size = Vec::new();
        unaligned_size.extend_from_slice(&1u32.to_ne_bytes());
        unaligned_size.extend_from_slice(&(10u32 << 16).to_ne_bytes());
        assert!(decode_next_message(&mut unaligned_size).is_err());
    }

    #[test]
    fn registry_global_bind_and_display_error_wire_format() {
        // Encode a wl_registry.global event and decode it back.
        let mut global_body = Vec::new();
        global_body.extend_from_slice(&19u32.to_ne_bytes());
        global_body.extend_from_slice(&encode_wl_string(VIRTUAL_POINTER_MANAGER).unwrap());
        global_body.extend_from_slice(&2u32.to_ne_bytes());
        let parsed = decode_registry_global(&global_body).unwrap();
        assert_eq!(
            parsed,
            RegistryGlobal {
                name: 19,
                interface: VIRTUAL_POINTER_MANAGER.into(),
                version: 2,
            }
        );

        // Verify wl_registry.bind layout matches Wayland untyped new_id spec.
        let bind_wire = encode_registry_bind(2, 19, VIRTUAL_POINTER_MANAGER, 1, 3).unwrap();
        let mut buf = bind_wire;
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.object_id, 2);
        assert_eq!(msg.opcode, WL_REGISTRY_BIND);
        assert_eq!(read_u32(&msg.body, 0).unwrap(), 19);
        let (iface, next) = decode_wl_string(&msg.body, 4).unwrap();
        assert_eq!(iface, VIRTUAL_POINTER_MANAGER);
        assert_eq!(read_u32(&msg.body, next).unwrap(), 1);
        assert_eq!(read_u32(&msg.body, next + 4).unwrap(), 3);

        // Verify wl_display.error decoding.
        let mut err_body = Vec::new();
        err_body.extend_from_slice(&5u32.to_ne_bytes());
        err_body.extend_from_slice(&1u32.to_ne_bytes());
        err_body.extend_from_slice(&encode_wl_string("invalid axis").unwrap());
        assert_eq!(
            decode_display_error(&err_body).unwrap(),
            (5, 1, "invalid axis".to_string())
        );
    }

    #[test]
    fn virtual_pointer_request_encodings() {
        let mut buf = encode_button(4, 1234, BTN_RIGHT, true).unwrap();
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.object_id, 4);
        assert_eq!(msg.opcode, VP_BUTTON);
        assert_eq!(read_u32(&msg.body, 0).unwrap(), 1234);
        assert_eq!(read_u32(&msg.body, 4).unwrap(), BTN_RIGHT);
        assert_eq!(read_u32(&msg.body, 8).unwrap(), 1);

        let mut buf = encode_motion(4, 55, wl_fixed(-1), wl_fixed(2)).unwrap();
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.opcode, VP_MOTION);
        assert_eq!(read_u32(&msg.body, 0).unwrap(), 55);
        assert_eq!(read_i32(&msg.body, 4).unwrap(), -256);
        assert_eq!(read_i32(&msg.body, 8).unwrap(), 512);

        let mut buf = encode_motion_absolute(4, 99, 400, 300, 1920, 1080).unwrap();
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.opcode, VP_MOTION_ABSOLUTE);
        assert_eq!(read_u32(&msg.body, 0).unwrap(), 99);
        assert_eq!(read_u32(&msg.body, 4).unwrap(), 400);
        assert_eq!(read_u32(&msg.body, 8).unwrap(), 300);
        assert_eq!(read_u32(&msg.body, 12).unwrap(), 1920);
        assert_eq!(read_u32(&msg.body, 16).unwrap(), 1080);

        // Zero extent or out-of-extent motion_absolute must be rejected.
        assert!(encode_motion_absolute(4, 0, 0, 0, 0, 1080).is_err());
        assert!(encode_motion_absolute(4, 0, 2000, 10, 1920, 1080).is_err());

        let mut buf = encode_axis_discrete(4, 77, AXIS_VERTICAL, wl_fixed(-15), -1).unwrap();
        let msg = decode_next_message(&mut buf).unwrap().unwrap();
        assert_eq!(msg.opcode, VP_AXIS_DISCRETE);
        assert_eq!(read_u32(&msg.body, 0).unwrap(), 77);
        assert_eq!(read_u32(&msg.body, 4).unwrap(), AXIS_VERTICAL);
        assert_eq!(read_i32(&msg.body, 8).unwrap(), -15 * 256);
        assert_eq!(read_i32(&msg.body, 12).unwrap(), -1);
    }

    #[test]
    fn button_and_scroll_mapping() {
        assert_eq!(button_code("left").unwrap(), 0x110);
        assert_eq!(button_code("right").unwrap(), 0x111);
        assert_eq!(button_code("middle").unwrap(), 0x112);
        assert!(button_code("back").is_err());
        assert!(button_code("").is_err());

        assert_eq!(ydotool_button_code("left").unwrap(), "0xC0");
        assert_eq!(ydotool_button_code("right").unwrap(), "0xC1");
        assert_eq!(ydotool_button_code("middle").unwrap(), "0xC2");
        assert!(ydotool_button_code("side").is_err());

        assert_eq!(scroll_axis_sign("up").unwrap(), (AXIS_VERTICAL, -1));
        assert_eq!(scroll_axis_sign("down").unwrap(), (AXIS_VERTICAL, 1));
        assert_eq!(scroll_axis_sign("left").unwrap(), (AXIS_HORIZONTAL, -1));
        assert_eq!(scroll_axis_sign("right").unwrap(), (AXIS_HORIZONTAL, 1));
        assert!(validate_scroll("up").is_ok());
        assert!(validate_scroll("diagonal").is_err());

        assert_eq!(clamp_scroll_steps(0), 1);
        assert_eq!(clamp_scroll_steps(5), 5);
        assert_eq!(clamp_scroll_steps(999), MAX_SCROLL_STEPS);
    }

    #[test]
    fn coordinate_and_monitor_bounds_validation() {
        assert_eq!(validate_coords(0, 0).unwrap(), (0, 0));
        assert_eq!(validate_coords(-1920, -1080).unwrap(), (-1920, -1080));
        assert_eq!(validate_coords(3839, 2159).unwrap(), (3839, 2159));
        assert!(validate_coords(i64::MAX, 0).is_err());
        assert!(validate_coords(0, i64::MIN).is_err());
        assert!(validate_coords(100_000, 0).is_err());
        assert!(validate_coords(0, -100_000).is_err());

        // Multi-monitor Hyprland JSON with negative offset, fractional scale, rotation, and disabled output.
        let json = r#"[
            {"name":"HDMI-A-1","x":-1920,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":0,"disabled":false},
            {"name":"eDP-1","x":0,"y":0,"width":2560,"height":1600,"scale":1.6,"transform":0,"disabled":false},
            {"name":"DP-2","x":1600,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":1,"disabled":false},
            {"name":"OFF","x":5000,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":0,"disabled":true}
        ]"#;
        let monitors = parse_hyprland_monitors(json);
        assert_eq!(monitors.len(), 3);
        assert_eq!(monitors[1].w, 1600);
        assert_eq!(monitors[1].h, 1000);
        // Rotated 90° monitor swaps 1920x1080 -> 1080x1920.
        assert_eq!((monitors[2].w, monitors[2].h), (1080, 1920));

        assert!(validate_in_monitors(-1920, 0, &monitors).is_ok());
        assert!(validate_in_monitors(-1, 1079, &monitors).is_ok());
        assert!(validate_in_monitors(1599, 999, &monitors).is_ok());
        assert!(validate_in_monitors(2679, 1919, &monitors).is_ok());
        // Dead gap below HDMI-A-1 (y=1500) and disabled monitor at x=5000 are rejected.
        assert!(validate_in_monitors(-500, 1500, &monitors).is_err());
        assert!(validate_in_monitors(5100, 100, &monitors).is_err());

        // Layout bounding box + motion_absolute coordinate mapping with negative origin.
        let bounds = layout_bounds(&monitors[..2]).unwrap();
        assert_eq!((bounds.x, bounds.y, bounds.w, bounds.h), (-1920, 0, 3520, 1080));
        assert_eq!(
            map_to_layout_extent(-1920, 0, &bounds).unwrap(),
            (0, 0, 3520, 1080)
        );
        assert_eq!(
            map_to_layout_extent(800, 500, &bounds).unwrap(),
            (2720, 500, 3520, 1080)
        );
        assert!(map_to_layout_extent(-1921, 0, &bounds).is_err());
        assert!(map_to_layout_extent(1600, 0, &bounds).is_err());
    }

    #[test]
    fn socket_path_resolution() {
        let env = SessionEnv::from_pairs(&[
            "XDG_RUNTIME_DIR=/run/user/1000".into(),
            "WAYLAND_DISPLAY=wayland-1".into(),
        ]);
        assert_eq!(
            env.wayland_socket_path().unwrap(),
            PathBuf::from("/run/user/1000/wayland-1")
        );

        let abs = SessionEnv::from_pairs(&[
            "XDG_RUNTIME_DIR=".into(),
            "WAYLAND_DISPLAY=/tmp/custom-wl.sock".into(),
        ]);
        assert_eq!(
            abs.wayland_socket_path().unwrap(),
            PathBuf::from("/tmp/custom-wl.sock")
        );

        let default_display = SessionEnv::from_pairs(&[
            "XDG_RUNTIME_DIR=/run/user/42".into(),
            "WAYLAND_DISPLAY=".into(),
        ]);
        assert_eq!(
            default_display.wayland_socket_path().unwrap(),
            PathBuf::from("/run/user/42/wayland-0")
        );

        let missing_runtime = SessionEnv::from_pairs(&[
            "XDG_RUNTIME_DIR=".into(),
            "WAYLAND_DISPLAY=wayland-1".into(),
        ]);
        assert!(missing_runtime.wayland_socket_path().is_err());
    }

    #[cfg(unix)]
    mod unix_socket_tests {
        use super::*;
        use std::os::unix::net::UnixListener;
        use std::sync::{Arc, Mutex};
        use std::thread;

        struct TempDir(PathBuf);

        impl TempDir {
            fn new(tag: &str) -> Self {
                static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!(
                    "muse-wl-ptr-{}-{}-{n}",
                    tag,
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                Self(dir)
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// Spawn a mock Wayland compositor over a Unix socket and record every client message.
        fn spawn_mock_wayland(
            sock_path: PathBuf,
            advertise_vp: bool,
            advertise_output: Option<(i32, i32, i32, i32)>,
        ) -> (Arc<Mutex<Vec<WireMessage>>>, thread::JoinHandle<()>) {
            let listener = UnixListener::bind(&sock_path).unwrap();
            let received = Arc::new(Mutex::new(Vec::new()));
            let rec_clone = Arc::clone(&received);

            let handle = thread::spawn(move || {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut registry_id = 0u32;
                let mut xdg_mgr_id = 0u32;

                while let Ok(n) = stream.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    while let Ok(Some(msg)) = decode_next_message(&mut buf) {
                        rec_clone.lock().unwrap().push(msg.clone());
                        if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_GET_REGISTRY {
                            registry_id = read_u32(&msg.body, 0).unwrap();
                            if advertise_vp {
                                let mut g = Vec::new();
                                g.extend_from_slice(&1u32.to_ne_bytes());
                                g.extend_from_slice(
                                    &encode_wl_string(VIRTUAL_POINTER_MANAGER).unwrap(),
                                );
                                g.extend_from_slice(&2u32.to_ne_bytes());
                                let ev = encode_message(registry_id, WL_REGISTRY_GLOBAL_EVENT, &g)
                                    .unwrap();
                                let _ = stream.write_all(&ev);
                            }
                            if advertise_output.is_some() {
                                for (name, iface, ver) in [
                                    (2u32, WL_OUTPUT_INTERFACE, 2u32),
                                    (3u32, XDG_OUTPUT_MANAGER, 3u32),
                                ] {
                                    let mut g = Vec::new();
                                    g.extend_from_slice(&name.to_ne_bytes());
                                    g.extend_from_slice(&encode_wl_string(iface).unwrap());
                                    g.extend_from_slice(&ver.to_ne_bytes());
                                    let ev =
                                        encode_message(registry_id, WL_REGISTRY_GLOBAL_EVENT, &g)
                                            .unwrap();
                                    let _ = stream.write_all(&ev);
                                }
                            }
                        } else if msg.object_id == registry_id && msg.opcode == WL_REGISTRY_BIND {
                            let name = read_u32(&msg.body, 0).unwrap();
                            let (_, next) = decode_wl_string(&msg.body, 4).unwrap();
                            let new_id = read_u32(&msg.body, next + 4).unwrap();
                            if name == 3 {
                                xdg_mgr_id = new_id;
                            }
                        } else if xdg_mgr_id != 0
                            && msg.object_id == xdg_mgr_id
                            && msg.opcode == XDG_OUTPUT_MANAGER_GET_XDG_OUTPUT
                        {
                            let xdg_out_id = read_u32(&msg.body, 0).unwrap();
                            if let Some((ox, oy, ow, oh)) = advertise_output {
                                let mut pos = Vec::new();
                                pos.extend_from_slice(&ox.to_ne_bytes());
                                pos.extend_from_slice(&oy.to_ne_bytes());
                                let _ = stream.write_all(
                                    &encode_message(
                                        xdg_out_id,
                                        XDG_OUTPUT_LOGICAL_POSITION_EVENT,
                                        &pos,
                                    )
                                    .unwrap(),
                                );
                                let mut sz = Vec::new();
                                sz.extend_from_slice(&ow.to_ne_bytes());
                                sz.extend_from_slice(&oh.to_ne_bytes());
                                let _ = stream.write_all(
                                    &encode_message(
                                        xdg_out_id,
                                        XDG_OUTPUT_LOGICAL_SIZE_EVENT,
                                        &sz,
                                    )
                                    .unwrap(),
                                );
                            }
                        } else if msg.object_id == WL_DISPLAY_ID && msg.opcode == WL_DISPLAY_SYNC {
                            let cb = read_u32(&msg.body, 0).unwrap();
                            let done = encode_message(cb, 0, &0u32.to_ne_bytes()).unwrap();
                            let _ = stream.write_all(&done);
                        }
                    }
                }
            });

            (received, handle)
        }

        fn spawn_mock_hyprland(
            hypr_sock: PathBuf,
            lua_mode: bool,
        ) -> (Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
            let listener = UnixListener::bind(&hypr_sock).unwrap();
            let heard = Arc::new(Mutex::new(Vec::new()));
            let heard_clone = Arc::clone(&heard);
            let handle = thread::spawn(move || {
                let _ = listener.set_nonblocking(false);
                // Handle up to 4 IPC requests (j/monitors + lua attempt + optional classic attempt).
                for _ in 0..4 {
                    let Ok((mut s, _)) = listener.accept() else {
                        break;
                    };
                    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut buf = [0u8; 1024];
                    let Ok(n) = s.read(&mut buf) else { continue };
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    heard_clone.lock().unwrap().push(req.clone());
                    if req == "j/monitors" {
                        let body = r#"[{"name":"HDMI-A-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":0,"disabled":false}]"#;
                        let _ = s.write_all(body.as_bytes());
                    } else {
                        let is_lua = req.contains("hl.dsp");
                        let reply = if is_lua == lua_mode {
                            b"ok".as_slice()
                        } else {
                            b"Invalid dispatcher".as_slice()
                        };
                        let _ = s.write_all(reply);
                        if is_lua == lua_mode {
                            break;
                        }
                    }
                }
            });
            (heard, handle)
        }

        #[test]
        fn hyprland_classic_and_lua_click_over_virtual_pointer() {
            for lua_mode in [true, false] {
                let tmp = TempDir::new(if lua_mode { "hypr-lua" } else { "hypr-classic" });
                let wl_sock = tmp.0.join("wayland-test");
                let hypr_dir = tmp.0.join("hypr/sig1");
                std::fs::create_dir_all(&hypr_dir).unwrap();
                let hypr_sock = hypr_dir.join(".socket.sock");

                let (wl_msgs, wl_thread) = spawn_mock_wayland(wl_sock, true, None);
                let (hypr_cmds, hypr_thread) = spawn_mock_hyprland(hypr_sock, lua_mode);

                let env = vec![
                    format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                    "WAYLAND_DISPLAY=wayland-test".into(),
                    "HYPRLAND_INSTANCE_SIGNATURE=sig1".into(),
                ];
                click(640, 360, "left", false, &env).unwrap();

                wl_thread.join().unwrap();
                hypr_thread.join().unwrap();

                let cmds = hypr_cmds.lock().unwrap();
                if lua_mode {
                    assert!(cmds
                        .iter()
                        .any(|c| c == "dispatch hl.dsp.cursor.move({x=640,y=360})"));
                } else {
                    assert!(cmds.iter().any(|c| c == "dispatch movecursor 640 360"));
                }

                let msgs = wl_msgs.lock().unwrap();
                // Must have 2 relative nudge motions (+1, -1) and 2 button events (down, up).
                let motions: Vec<i32> = msgs
                    .iter()
                    .filter(|m| m.opcode == VP_MOTION && m.object_id > 2 && m.body.len() == 12)
                    .map(|m| read_i32(&m.body, 4).unwrap())
                    .collect();
                assert_eq!(motions, vec![256, -256]);

                let buttons: Vec<(u32, u32)> = msgs
                    .iter()
                    .filter(|m| m.opcode == VP_BUTTON && m.object_id > 2 && m.body.len() == 12)
                    .map(|m| (read_u32(&m.body, 4).unwrap(), read_u32(&m.body, 8).unwrap()))
                    .collect();
                assert_eq!(buttons, vec![(BTN_LEFT, 1), (BTN_LEFT, 0)]);
            }
        }

        #[test]
        fn non_hyprland_motion_absolute_uses_xdg_output_extent() {
            let tmp = TempDir::new("xdg-abs");
            let wl_sock = tmp.0.join("wayland-abs");
            let (wl_msgs, wl_thread) =
                spawn_mock_wayland(wl_sock, true, Some((-1920, 0, 3840, 1080)));

            let env = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-abs".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=".into(),
            ];
            click(-920, 540, "middle", false, &env).unwrap();
            wl_thread.join().unwrap();

            let msgs = wl_msgs.lock().unwrap();
            let abs = msgs
                .iter()
                .find(|m| m.opcode == VP_MOTION_ABSOLUTE && m.body.len() == 20)
                .expect("expected motion_absolute request");
            assert_eq!(read_u32(&abs.body, 4).unwrap(), 1000); // -920 - (-1920)
            assert_eq!(read_u32(&abs.body, 8).unwrap(), 540);
            assert_eq!(read_u32(&abs.body, 12).unwrap(), 3840);
            assert_eq!(read_u32(&abs.body, 16).unwrap(), 1080);

            let buttons: Vec<(u32, u32)> = msgs
                .iter()
                .filter(|m| m.opcode == VP_BUTTON && m.body.len() == 12)
                .map(|m| (read_u32(&m.body, 4).unwrap(), read_u32(&m.body, 8).unwrap()))
                .collect();
            assert_eq!(buttons, vec![(BTN_MIDDLE, 1), (BTN_MIDDLE, 0)]);
        }

        #[test]
        fn missing_virtual_pointer_does_not_hang_and_reports_clear_fallback_error() {
            let tmp = TempDir::new("no-vp");
            let wl_sock = tmp.0.join("wayland-no-vp");
            let (_msgs, wl_thread) = spawn_mock_wayland(wl_sock, false, None);

            // Empty PATH guarantees ydotool fallback is absent so both paths fail clearly.
            let env = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-no-vp".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=".into(),
                "PATH=".into(),
            ];
            let start = Instant::now();
            let err = click(100, 100, "left", false, &env).unwrap_err();
            wl_thread.join().unwrap();

            assert!(start.elapsed() < Duration::from_secs(2));
            assert!(err.contains(VIRTUAL_POINTER_MANAGER), "err was: {err}");
            assert!(err.contains("ydotool"), "err was: {err}");
        }

        #[test]
        fn stalled_compositor_hits_bounded_timeout() {
            let tmp = TempDir::new("stall");
            let wl_sock = tmp.0.join("wayland-stall");
            let listener = UnixListener::bind(&wl_sock).unwrap();

            // Accept the connection and intentionally send nothing until dropped.
            let server = thread::spawn(move || {
                let Ok((_stream, _)) = listener.accept() else {
                    return;
                };
                thread::sleep(Duration::from_millis(500));
            });

            let env = SessionEnv::from_pairs(&[
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-stall".into(),
            ]);
            let start = Instant::now();
            let err = match WaylandPointer::connect(&env, Duration::from_millis(120)) {
                Ok(_) => panic!("stalled socket must time out"),
                Err(ConnectError::Failed(e)) => e,
                Err(ConnectError::Unavailable(e)) => panic!("expected timeout failure, got {e}"),
            };
            assert!(err.contains("timed out"), "err was: {err}");
            assert!(start.elapsed() < Duration::from_millis(450));
            let _ = server.join();
        }

        #[test]
        fn double_click_and_scroll_over_virtual_pointer() {
            let tmp = TempDir::new("dbl-scroll");
            let wl_sock = tmp.0.join("wayland-dbl");
            let (wl_msgs, wl_thread) =
                spawn_mock_wayland(wl_sock, true, Some((0, 0, 1920, 1080)));

            let env = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-dbl".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=".into(),
            ];
            click(500, 300, "right", true, &env).unwrap();
            wl_thread.join().unwrap();

            let msgs = wl_msgs.lock().unwrap();
            let buttons: Vec<(u32, u32)> = msgs
                .iter()
                .filter(|m| m.opcode == VP_BUTTON && m.object_id > 2 && m.body.len() == 12)
                .map(|m| (read_u32(&m.body, 4).unwrap(), read_u32(&m.body, 8).unwrap()))
                .collect();
            assert_eq!(
                buttons,
                vec![
                    (BTN_RIGHT, 1),
                    (BTN_RIGHT, 0),
                    (BTN_RIGHT, 1),
                    (BTN_RIGHT, 0),
                ]
            );

            // Now test scroll (no cursor move needed).
            let wl_sock2 = tmp.0.join("wayland-scroll");
            let (scroll_msgs, scroll_thread) = spawn_mock_wayland(wl_sock2, true, None);
            let env2 = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-scroll".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=".into(),
            ];
            scroll(None, "down", 3, &env2).unwrap();
            scroll_thread.join().unwrap();

            let msgs2 = scroll_msgs.lock().unwrap();
            let sources: Vec<u32> = msgs2
                .iter()
                .filter(|m| m.opcode == VP_AXIS_SOURCE && m.object_id > 2 && m.body.len() == 4)
                .map(|m| read_u32(&m.body, 0).unwrap())
                .collect();
            assert_eq!(sources, vec![AXIS_SOURCE_WHEEL; 3]);

            let axes: Vec<(u32, i32, i32)> = msgs2
                .iter()
                .filter(|m| m.opcode == VP_AXIS_DISCRETE && m.object_id > 2 && m.body.len() == 16)
                .map(|m| {
                    (
                        read_u32(&m.body, 4).unwrap(),
                        read_i32(&m.body, 8).unwrap(),
                        read_i32(&m.body, 12).unwrap(),
                    )
                })
                .collect();
            assert_eq!(axes, vec![(AXIS_VERTICAL, wl_fixed(15), 1); 3]);
        }

        #[test]
        fn ydotool_fallback_invoked_only_when_virtual_pointer_unavailable() {
            use std::os::unix::fs::PermissionsExt;

            let tmp = TempDir::new("ydotool-fb");
            let bin_dir = tmp.0.join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let log_path = tmp.0.join("ydotool.log");
            let fake_ydotool = bin_dir.join("ydotool");
            std::fs::write(
                &fake_ydotool,
                format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\n", log_path.display()),
            )
            .unwrap();
            let mut perms = std::fs::metadata(&fake_ydotool).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&fake_ydotool, perms).unwrap();

            // Case 1: Compositor omits zwlr_virtual_pointer_manager_v1 -> ydotool fallback runs.
            let wl_sock = tmp.0.join("wayland-no-vp");
            let (_msgs, wl_thread) = spawn_mock_wayland(wl_sock, false, None);
            let env = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-no-vp".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=".into(),
                format!("PATH={}", bin_dir.display()),
            ];
            click(120, 240, "right", true, &env).unwrap();
            wl_thread.join().unwrap();

            let logged = std::fs::read_to_string(&log_path).unwrap();
            let lines: Vec<&str> = logged.lines().collect();
            assert_eq!(
                lines,
                vec![
                    "mousemove --absolute -x 120 -y 240",
                    "click --repeat 2 --next-delay 120 0xC1",
                ]
            );

            // Case 2: Compositor HAS zwlr_virtual_pointer_manager_v1, but coords are out of
            // Hyprland monitor bounds -> fails directly and NEVER invokes ydotool.
            let _ = std::fs::remove_file(&log_path);
            let wl_sock2 = tmp.0.join("wayland-with-vp");
            let hypr_dir = tmp.0.join("hypr/sig2");
            std::fs::create_dir_all(&hypr_dir).unwrap();
            let hypr_sock = hypr_dir.join(".socket.sock");

            let (_msgs2, wl_thread2) = spawn_mock_wayland(wl_sock2, true, None);
            let (_hypr_cmds, hypr_thread) = spawn_mock_hyprland(hypr_sock, true);
            let env2 = vec![
                format!("XDG_RUNTIME_DIR={}", tmp.0.display()),
                "WAYLAND_DISPLAY=wayland-with-vp".into(),
                "HYPRLAND_INSTANCE_SIGNATURE=sig2".into(),
                format!("PATH={}", bin_dir.display()),
            ];
            let err = click(5000, 5000, "left", false, &env2).unwrap_err();
            wl_thread2.join().unwrap();
            drop(hypr_thread);

            assert!(err.contains("outside all connected monitors"), "err was: {err}");
            assert!(
                !log_path.exists(),
                "ydotool must NOT be invoked when zwlr_virtual_pointer_manager_v1 is available"
            );
        }
    }
}
