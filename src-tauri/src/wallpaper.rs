// Dynamic wallpaper-adaptive dark theme.
// Detects the current desktop wallpaper, extracts a Material 3 / tonal dark
// palette via `matugen` (with ImageMagick, pywal, and neutral fallbacks), and
// broadcasts updates on `theme://wallpaper`.

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct WallpaperTheme {
    /// "matugen" | "image" | "pywal" | "fallback"
    pub(crate) source: String,
    pub(crate) wallpaper: Option<String>,
    pub(crate) canvas: String,
    pub(crate) panel: String,
    pub(crate) raised: String,
    pub(crate) high: String,
    pub(crate) text: String,
    pub(crate) soft: String,
    pub(crate) faint: String,
    pub(crate) primary: String,
    pub(crate) secondary: String,
    pub(crate) tertiary: String,
    pub(crate) primary_container: String,
    pub(crate) secondary_container: String,
    pub(crate) tertiary_container: String,
    pub(crate) error: String,
}

type Fingerprint = (Option<String>, Option<SystemTime>, Option<SystemTime>);

#[derive(Default)]
struct Cache {
    theme: Option<WallpaperTheme>,
    fingerprint: Fingerprint,
}

#[derive(Default)]
pub(crate) struct WallpaperState(Mutex<Cache>);

impl WallpaperTheme {
    fn fallback() -> Self {
        Self {
            source: "fallback".to_string(),
            wallpaper: None,
            canvas: "#0d1015".to_string(),
            panel: "#151921".to_string(),
            raised: "#1d232e".to_string(),
            high: "#343d4d".to_string(),
            text: "#eef2f8".to_string(),
            soft: "#c5cedc".to_string(),
            faint: "#98a4b8".to_string(),
            primary: "#8eb8ff".to_string(),
            secondary: "#9ce0d0".to_string(),
            tertiary: "#c5d9ff".to_string(),
            primary_container: "#243b61".to_string(),
            secondary_container: "#1c3f3d".to_string(),
            tertiary_container: "#2e3c56".to_string(),
            error: "#ff8a94".to_string(),
        }
    }

    fn colors(&self) -> [&str; 14] {
        [
            &self.canvas,
            &self.panel,
            &self.raised,
            &self.high,
            &self.text,
            &self.soft,
            &self.faint,
            &self.primary,
            &self.secondary,
            &self.tertiary,
            &self.primary_container,
            &self.secondary_container,
            &self.tertiary_container,
            &self.error,
        ]
    }
}

/// Encode the cached palette's 14 hex colors (no `#`) for `newtab.html?theme=wallpaper&c=...`.
pub(crate) fn compact_query(app: &AppHandle) -> Option<String> {
    let state = app.state::<WallpaperState>();
    let guard = state.0.lock().ok()?;
    let theme = guard.theme.as_ref()?;
    Some(
        theme
            .colors()
            .into_iter()
            .map(|c| c.trim_start_matches('#'))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn wal_json_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".cache").join("wal").join("colors.json"))
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn current_fingerprint(wallpaper: Option<&Path>) -> Fingerprint {
    let wp_str = wallpaper.map(|p| p.to_string_lossy().into_owned());
    let wp_mtime = wallpaper.and_then(file_mtime);
    let wal_mtime = wal_json_path().as_deref().and_then(file_mtime);
    (wp_str, wp_mtime, wal_mtime)
}

fn valid_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

fn run_stdout(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn existing_file(raw: &str) -> Option<PathBuf> {
    let clean = raw.trim().trim_matches('\'').trim_matches('"');
    let without_scheme = clean.strip_prefix("file://").unwrap_or(clean);
    let decoded = percent_decode_str(without_scheme).decode_utf8_lossy();
    let path = if let Some(rest) = decoded.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(rest)
    } else {
        PathBuf::from(decoded.as_ref())
    };
    path.is_file().then_some(path)
}

// ------------------------------------------------ wallpaper detection ----

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_gsettings_uri(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('\'').trim_matches('"');
    let s = s.strip_prefix("file://").unwrap_or(s);
    let decoded = percent_decode_str(s).decode_utf8_lossy().trim().to_string();
    (!decoded.is_empty()).then_some(decoded)
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_swww_query(raw: &str) -> Option<String> {
    for line in raw.lines() {
        if let Some((_, rest)) = line.split_once("image:") {
            let candidate = rest.trim();
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_hyprpaper_listactive(raw: &str) -> Option<String> {
    for line in raw.lines() {
        if let Some((_, rest)) = line.split_once('=') {
            let candidate = rest.trim();
            if !candidate.is_empty() && candidate != "none" {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_fehbg(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("feh ") {
            continue;
        }
        // Take the last quoted token if present, otherwise last whitespace token.
        let mut tokens = Vec::new();
        let mut chars = trimmed.chars().peekable();
        while let Some(c) = chars.next() {
            if c.is_whitespace() {
                continue;
            }
            if c == '\'' || c == '"' {
                let quote = c;
                let mut buf = String::new();
                for inner in chars.by_ref() {
                    if inner == quote {
                        break;
                    }
                    buf.push(inner);
                }
                tokens.push(buf);
            } else {
                let mut buf = String::from(c);
                while let Some(&peek) = chars.peek() {
                    if peek.is_whitespace() {
                        break;
                    }
                    buf.push(chars.next().unwrap());
                }
                tokens.push(buf);
            }
        }
        if let Some(last) = tokens.into_iter().rev().find(|t| !t.starts_with('-') && t != "feh") {
            return Some(last);
        }
    }
    None
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_kde_appletsrc(raw: &str) -> Option<String> {
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("Image=") {
            if let Some(path) = parse_gsettings_uri(rest) {
                return Some(path);
            }
        }
    }
    None
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_nitrogen_cfg(raw: &str) -> Option<String> {
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("file=") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn gsettings_wallpaper() -> Option<PathBuf> {
    for key in ["picture-uri-dark", "picture-uri"] {
        if let Some(out) = run_stdout("gsettings", &["get", "org.gnome.desktop.background", key]) {
            if let Some(path) = parse_gsettings_uri(&out).and_then(|s| existing_file(&s)) {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn kde_wallpaper() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let cfg = PathBuf::from(home).join(".config").join("plasma-org.kde.plasma.desktop-appletsrc");
    let text = std::fs::read_to_string(cfg).ok()?;
    parse_kde_appletsrc(&text).and_then(|s| existing_file(&s))
}

#[cfg(target_os = "linux")]
pub(crate) fn detect_wallpaper_path() -> Option<PathBuf> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_lowercase();
    let is_gnome = ["gnome", "ubuntu", "pop", "cinnamon", "mate", "budgie", "pantheon"]
        .iter()
        .any(|d| desktop.contains(d));
    let is_kde = desktop.contains("kde") || desktop.contains("plasma");

    if is_gnome {
        if let Some(p) = gsettings_wallpaper() {
            return Some(p);
        }
    }
    if is_kde {
        if let Some(p) = kde_wallpaper() {
            return Some(p);
        }
    }

    // Wayland / X11 wallpaper daemons
    if let Some(out) = run_stdout("awww", &["query"]) {
        if let Some(p) = parse_swww_query(&out).and_then(|s| existing_file(&s)) {
            return Some(p);
        }
    }
    if let Some(out) = run_stdout("swww", &["query"]) {
        if let Some(p) = parse_swww_query(&out).and_then(|s| existing_file(&s)) {
            return Some(p);
        }
    }
    if let Some(out) = run_stdout("hyprctl", &["hyprpaper", "listactive"]) {
        if let Some(p) = parse_hyprpaper_listactive(&out).and_then(|s| existing_file(&s)) {
            return Some(p);
        }
    }

    // Common config / cache files
    if let Some(wal) = wal_json_path() {
        if let Ok(text) = std::fs::read_to_string(wal) {
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if let Some(p) = val.get("wallpaper").and_then(Value::as_str).and_then(existing_file) {
                    return Some(p);
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(text) = std::fs::read_to_string(home.join(".fehbg")) {
            if let Some(p) = parse_fehbg(&text).and_then(|s| existing_file(&s)) {
                return Some(p);
            }
        }
        if let Ok(text) = std::fs::read_to_string(home.join(".config").join("nitrogen").join("bg-saved.cfg")) {
            if let Some(p) = parse_nitrogen_cfg(&text).and_then(|s| existing_file(&s)) {
                return Some(p);
            }
        }
    }

    // Fallback checks
    if !is_gnome {
        if let Some(p) = gsettings_wallpaper() {
            return Some(p);
        }
    }
    if !is_kde {
        if let Some(p) = kde_wallpaper() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn detect_wallpaper_path() -> Option<PathBuf> {
    let out = run_stdout(
        "osascript",
        &["-e", "tell application \"System Events\" to get picture of current desktop"],
    )?;
    existing_file(&out)
}

#[cfg(target_os = "windows")]
pub(crate) fn detect_wallpaper_path() -> Option<PathBuf> {
    let out = run_stdout("reg", &["query", r"HKCU\Control Panel\Desktop", "/v", "WallPaper"])?;
    for line in out.lines() {
        if let Some((_, rest)) = line.split_once("REG_SZ") {
            if let Some(p) = existing_file(rest.trim()) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn detect_wallpaper_path() -> Option<PathBuf> {
    None
}

// -------------------------------------------------- color conversion ----

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let s = hex.trim().strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some((r, g, b))
}

fn rgb_to_hex(r: f64, g: f64, b: f64) -> String {
    let ri = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let gi = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let bi = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{ri:02x}{gi:02x}{bi:02x}")
}

fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h * 360.0, s, l)
}

fn hsl_to_hex(h_deg: f64, s: f64, l: f64) -> String {
    let h = ((h_deg % 360.0) + 360.0) % 360.0 / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s < 1e-6 {
        return rgb_to_hex(l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue_to_rgb = |mut t: f64| -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    rgb_to_hex(hue_to_rgb(h + 1.0 / 3.0), hue_to_rgb(h), hue_to_rgb(h - 1.0 / 3.0))
}

fn synthesize_from_hues(
    source: &str,
    wallpaper: Option<String>,
    primary_h: f64,
    primary_s: f64,
    secondary_h: f64,
    secondary_s: f64,
) -> WallpaperTheme {
    let surf_s = (primary_s * 0.22).clamp(0.04, 0.20);
    let accent_s = primary_s.clamp(0.06, 0.72);
    let sec_s = secondary_s.clamp(0.06, 0.62);
    let tert_h = (primary_h + 62.0) % 360.0;
    WallpaperTheme {
        source: source.to_string(),
        wallpaper,
        canvas: hsl_to_hex(primary_h, surf_s, 0.055),
        panel: hsl_to_hex(primary_h, surf_s, 0.095),
        raised: hsl_to_hex(primary_h, surf_s, 0.135),
        high: hsl_to_hex(primary_h, surf_s * 0.85, 0.22),
        text: hsl_to_hex(primary_h, (surf_s * 0.6).min(0.14), 0.94),
        soft: hsl_to_hex(primary_h, (surf_s * 0.5).min(0.12), 0.80),
        faint: hsl_to_hex(primary_h, (surf_s * 0.4).min(0.10), 0.64),
        primary: hsl_to_hex(primary_h, accent_s, 0.78),
        secondary: hsl_to_hex(secondary_h, sec_s, 0.76),
        tertiary: hsl_to_hex(tert_h, (accent_s * 0.85).clamp(0.06, 0.66), 0.78),
        primary_container: hsl_to_hex(primary_h, (accent_s * 0.68).clamp(0.06, 0.48), 0.24),
        secondary_container: hsl_to_hex(secondary_h, (sec_s * 0.62).clamp(0.06, 0.44), 0.22),
        tertiary_container: hsl_to_hex(tert_h, (accent_s * 0.6).clamp(0.06, 0.42), 0.24),
        error: "#ffb4ab".to_string(),
    }
}

// ------------------------------------------------ extraction engines ----

fn parse_matugen_json(json_str: &str, wallpaper: Option<String>) -> Option<WallpaperTheme> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    let colors = val.get("colors")?;
    let role = |name: &str| -> Option<String> {
        // matugen v4: colors.<role>.dark.color
        let v4 = colors
            .get(name)
            .and_then(|r| r.get("dark"))
            .and_then(|d| d.get("color"))
            .and_then(Value::as_str)
            .and_then(valid_hex);
        if v4.is_some() {
            return v4;
        }
        // matugen v2/v3: colors.dark.<role>
        colors
            .get("dark")
            .and_then(|d| d.get(name))
            .and_then(Value::as_str)
            .and_then(valid_hex)
    };

    let primary = role("primary")?;
    let canvas = role("surface_container_lowest")
        .or_else(|| role("background"))
        .or_else(|| role("surface"))?;
    let panel = role("surface_container_low")
        .or_else(|| role("surface"))
        .unwrap_or_else(|| canvas.clone());
    let raised = role("surface_container").unwrap_or_else(|| panel.clone());
    let high = role("surface_container_highest")
        .or_else(|| role("surface_container_high"))
        .unwrap_or_else(|| raised.clone());
    let text = role("on_surface")
        .or_else(|| role("on_background"))
        .unwrap_or_else(|| "#f2f0f2".to_string());
    let soft = role("on_surface_variant").unwrap_or_else(|| "#cfc8cf".to_string());
    let faint = role("outline").unwrap_or_else(|| "#9d959d".to_string());
    let secondary = role("secondary").unwrap_or_else(|| primary.clone());
    let tertiary = role("tertiary").unwrap_or_else(|| secondary.clone());
    let primary_container = role("primary_container").unwrap_or_else(|| raised.clone());
    let secondary_container = role("secondary_container").unwrap_or_else(|| raised.clone());
    let tertiary_container = role("tertiary_container").unwrap_or_else(|| raised.clone());
    let error = role("error").unwrap_or_else(|| "#ffb4ab".to_string());

    Some(WallpaperTheme {
        source: "matugen".to_string(),
        wallpaper,
        canvas,
        panel,
        raised,
        high,
        text,
        soft,
        faint,
        primary,
        secondary,
        tertiary,
        primary_container,
        secondary_container,
        tertiary_container,
        error,
    })
}

fn extract_with_matugen(path: &Path) -> Option<WallpaperTheme> {
    let wp = path.to_string_lossy().into_owned();
    let v4_args = ["image", "--dry-run", "--quiet", "--json", "hex", "--mode", "dark", "--source-color-index", "0", &wp];
    if let Some(out) = run_stdout("matugen", &v4_args) {
        if let Some(theme) = parse_matugen_json(&out, Some(wp.clone())) {
            return Some(theme);
        }
    }
    let v3_args = ["image", "--dry-run", "--quiet", "--json", "hex", "--mode", "dark", &wp];
    if let Some(out) = run_stdout("matugen", &v3_args) {
        if let Some(theme) = parse_matugen_json(&out, Some(wp)) {
            return Some(theme);
        }
    }
    None
}

fn synthesize_from_rgb_bytes(bytes: &[u8], wallpaper: Option<String>) -> Option<WallpaperTheme> {
    if bytes.len() < 3 {
        return None;
    }
    let mut bins = [0.0f64; 12];
    let mut sat_sum = [0.0f64; 12];
    let mut hue_x = [0.0f64; 12];
    let mut hue_y = [0.0f64; 12];
    let mut total_chroma = 0.0f64;

    for chunk in bytes.chunks_exact(3) {
        let r = chunk[0] as f64 / 255.0;
        let g = chunk[1] as f64 / 255.0;
        let b = chunk[2] as f64 / 255.0;
        let (h, s, l) = rgb_to_hsl(r, g, b);
        if l < 0.06 || l > 0.94 || s < 0.12 {
            continue;
        }
        let weight = s * (1.0 - (l - 0.5).abs() * 1.4).max(0.15);
        let idx = ((h / 30.0).floor() as usize).min(11);
        bins[idx] += weight;
        sat_sum[idx] += s * weight;
        let rad = h.to_radians();
        hue_x[idx] += rad.cos() * weight;
        hue_y[idx] += rad.sin() * weight;
        total_chroma += weight;
    }

    if total_chroma < 1e-3 {
        // Nearly monochrome image
        return Some(synthesize_from_hues("image", wallpaper, 220.0, 0.05, 220.0, 0.05));
    }

    let (best_idx, _) = bins
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    let primary_h = hue_y[best_idx].atan2(hue_x[best_idx]).to_degrees().rem_euclid(360.0);
    let primary_s = (sat_sum[best_idx] / bins[best_idx]).clamp(0.18, 0.78);

    // Pick strongest hue bin at least 60° away (distance >= 2 bins)
    let mut sec_idx = None;
    let mut sec_score = 0.0;
    for (i, &w) in bins.iter().enumerate() {
        let diff = ((i as isize - best_idx as isize).unsigned_abs()).min(12 - ((i as isize - best_idx as isize).unsigned_abs()));
        if diff >= 2 && w > sec_score {
            sec_score = w;
            sec_idx = Some(i);
        }
    }
    let (secondary_h, secondary_s) = if let Some(si) = sec_idx.filter(|_| sec_score > 0.05 * bins[best_idx]) {
        (
            hue_y[si].atan2(hue_x[si]).to_degrees().rem_euclid(360.0),
            (sat_sum[si] / bins[si]).clamp(0.18, 0.70),
        )
    } else {
        ((primary_h + 155.0) % 360.0, (primary_s * 0.75).max(0.16))
    };

    Some(synthesize_from_hues("image", wallpaper, primary_h, primary_s, secondary_h, secondary_s))
}

fn extract_with_imagemagick(path: &Path) -> Option<WallpaperTheme> {
    let wp = path.to_string_lossy().into_owned();
    let args = [wp.as_str(), "-resize", "24x24!", "-depth", "8", "-colorspace", "sRGB", "rgb:-"];
    for bin in ["magick", "convert"] {
        if let Ok(out) = Command::new(bin).args(args).output() {
            if out.status.success() && out.stdout.len() >= 3 {
                if let Some(theme) = synthesize_from_rgb_bytes(&out.stdout, Some(wp.clone())) {
                    return Some(theme);
                }
            }
        }
    }
    None
}

fn parse_wal_json(json_str: &str) -> Option<WallpaperTheme> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    let wallpaper = val.get("wallpaper").and_then(Value::as_str).map(String::from);
    let colors = val.get("colors").and_then(Value::as_object);
    let special = val.get("special").and_then(Value::as_object);

    let mut usable: Vec<(String, f64, f64)> = Vec::new();
    if let Some(map) = colors {
        for i in 0..=15 {
            let key = format!("color{i}");
            if let Some(hex) = map.get(&key).and_then(Value::as_str).and_then(valid_hex) {
                if let Some((r, g, b)) = parse_hex_rgb(&hex) {
                    let (h, s, _) = rgb_to_hsl(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
                    usable.push((hex, h, s));
                }
            }
        }
    }
    let bg = special
        .and_then(|m| m.get("background"))
        .and_then(Value::as_str)
        .and_then(valid_hex)
        .or_else(|| {
            colors
                .and_then(|m| m.get("color0"))
                .and_then(Value::as_str)
                .and_then(valid_hex)
        });
    if usable.is_empty() && bg.is_none() {
        return None;
    }

    // Prefer chromatic entries for accent hue; otherwise stay monochrome.
    let mut chromatic: Vec<&(String, f64, f64)> = usable.iter().filter(|(_, _, s)| *s >= 0.14).collect();
    chromatic.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    if let Some(best) = chromatic.first() {
        let sec = chromatic.get(1).copied().unwrap_or(best);
        Some(synthesize_from_hues("pywal", wallpaper, best.1, best.2, sec.1, sec.2))
    } else {
        let mut theme = synthesize_from_hues("pywal", wallpaper, 220.0, 0.04, 220.0, 0.04);
        if let Some(bg_hex) = bg {
            theme.canvas = bg_hex;
        }
        Some(theme)
    }
}

fn extract_from_wal() -> Option<WallpaperTheme> {
    let text = std::fs::read_to_string(wal_json_path()?).ok()?;
    parse_wal_json(&text)
}

pub(crate) fn extract(custom_path: Option<&str>) -> WallpaperTheme {
    let path = custom_path
        .and_then(existing_file)
        .or_else(detect_wallpaper_path);

    if let Some(ref p) = path {
        if let Some(theme) = extract_with_matugen(p) {
            return theme;
        }
        if let Some(theme) = extract_with_imagemagick(p) {
            return theme;
        }
    }
    if let Some(theme) = extract_from_wal() {
        return theme;
    }
    WallpaperTheme::fallback()
}

fn update_cache(app: &AppHandle, theme: WallpaperTheme, fp: Fingerprint) {
    if let Ok(mut guard) = app.state::<WallpaperState>().0.lock() {
        guard.theme = Some(theme);
        guard.fingerprint = fp;
    }
}

#[tauri::command]
pub(crate) async fn get_wallpaper_theme(app: AppHandle) -> WallpaperTheme {
    if let Ok(guard) = app.state::<WallpaperState>().0.lock() {
        if let Some(ref cached) = guard.theme {
            return cached.clone();
        }
    }
    let app_clone = app.clone();
    let theme = tauri::async_runtime::spawn_blocking(move || {
        let path = detect_wallpaper_path();
        let fp = current_fingerprint(path.as_deref());
        let theme = extract(path.as_deref().and_then(|p| p.to_str()));
        update_cache(&app_clone, theme.clone(), fp);
        theme
    })
    .await
    .unwrap_or_else(|_| WallpaperTheme::fallback());
    theme
}

#[tauri::command]
pub(crate) async fn refresh_wallpaper_theme(app: AppHandle, path: Option<String>) -> WallpaperTheme {
    let app_clone = app.clone();
    let theme = tauri::async_runtime::spawn_blocking(move || {
        let resolved = path.as_deref().and_then(existing_file).or_else(detect_wallpaper_path);
        let fp = current_fingerprint(resolved.as_deref());
        let theme = extract(path.as_deref());
        update_cache(&app_clone, theme.clone(), fp);
        theme
    })
    .await
    .unwrap_or_else(|_| WallpaperTheme::fallback());
    let _ = app.emit("theme://wallpaper", theme.clone());
    theme
}

/// Called periodically by a background thread; only does work when the active
/// theme is `"wallpaper"` and the wallpaper path or file mtime changed.
pub(crate) fn poll_if_changed(app: &AppHandle) {
    if crate::agents::settings(app).theme != "wallpaper" {
        return;
    }
    let path = detect_wallpaper_path();
    let fp = current_fingerprint(path.as_deref());
    let changed = {
        let state = app.state::<WallpaperState>();
        let Ok(guard) = state.0.lock() else { return };
        guard.theme.is_none() || guard.fingerprint != fp
    };
    if !changed {
        return;
    }
    let theme = extract(path.as_deref().and_then(|p| p.to_str()));
    update_cache(app, theme.clone(), fp);
    let _ = app.emit("theme://wallpaper", theme);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_matugen_v4_json() {
        let sample = r##"{
          "colors": {
            "surface_container_lowest": { "dark": { "color": "#140c0d" } },
            "surface_container_low": { "dark": { "color": "#22191b" } },
            "surface_container": { "dark": { "color": "#261d1f" } },
            "surface_container_highest": { "dark": { "color": "#3c3234" } },
            "on_surface": { "dark": { "color": "#f0dee0" } },
            "on_surface_variant": { "dark": { "color": "#d6c2c4" } },
            "outline": { "dark": { "color": "#9f8c8e" } },
            "primary": { "dark": { "color": "#ffb2bf" } },
            "secondary": { "dark": { "color": "#e4bdc2" } },
            "tertiary": { "dark": { "color": "#ebbe90" } },
            "primary_container": { "dark": { "color": "#713341" } },
            "secondary_container": { "dark": { "color": "#5c3f44" } },
            "tertiary_container": { "dark": { "color": "#5f401d" } },
            "error": { "dark": { "color": "#ffb4ab" } }
          }
        }"##;
        let t = parse_matugen_json(sample, Some("/tmp/wall.png".to_string())).unwrap();
        assert_eq!(t.source, "matugen");
        assert_eq!(t.canvas, "#140c0d");
        assert_eq!(t.primary, "#ffb2bf");
        assert_eq!(t.high, "#3c3234");
        assert_eq!(t.wallpaper.as_deref(), Some("/tmp/wall.png"));
    }

    #[test]
    fn parses_matugen_v3_json() {
        let sample = r##"{
          "colors": {
            "dark": {
              "background": "#101418",
              "surface": "#151a1f",
              "surface_container": "#1d2329",
              "surface_container_highest": "#303841",
              "on_surface": "#e3e8ee",
              "primary": "#99ccff",
              "secondary": "#b7c9d9",
              "tertiary": "#d0bfe7"
            }
          }
        }"##;
        let t = parse_matugen_json(sample, None).unwrap();
        assert_eq!(t.source, "matugen");
        assert_eq!(t.canvas, "#101418");
        assert_eq!(t.primary, "#99ccff");
        assert_eq!(t.secondary, "#b7c9d9");
        assert_eq!(t.tertiary, "#d0bfe7");
    }

    #[test]
    fn parses_sparse_wal_json() {
        let sample = r##"{
          "wallpaper": "/home/user/Pictures/mono.jpg",
          "colors": {
            "color0": "#131313",
            "color1": "",
            "color2": "",
            "color3": "#ffffff",
            "color4": "",
            "color5": "#e2e2e2"
          }
        }"##;
        let t = parse_wal_json(sample).unwrap();
        assert_eq!(t.source, "pywal");
        assert_eq!(t.canvas, "#131313");
        assert_eq!(t.wallpaper.as_deref(), Some("/home/user/Pictures/mono.jpg"));
    }

    #[test]
    fn parses_wallpaper_sources() {
        assert_eq!(
            parse_gsettings_uri("'file:///home/me/My%20Wallpapers/pic.png'").as_deref(),
            Some("/home/me/My Wallpapers/pic.png")
        );
        assert_eq!(
            parse_swww_query("DP-1: 1920x1080, scale: 1, currently displaying: image: /tmp/a b.jpg").as_deref(),
            Some("/tmp/a b.jpg")
        );
        assert_eq!(
            parse_hyprpaper_listactive("DP-1 = /home/me/wall.webp").as_deref(),
            Some("/home/me/wall.webp")
        );
        assert_eq!(
            parse_fehbg("#!/bin/sh\nfeh --no-fehbg --bg-fill '/home/me/my wall.png'").as_deref(),
            Some("/home/me/my wall.png")
        );
        assert_eq!(
            parse_kde_appletsrc("[Wallpaper][org.kde.image][General]\nImage=file:///home/me/kde.png").as_deref(),
            Some("/home/me/kde.png")
        );
    }

    #[test]
    fn synthesizes_from_rgb_buffer() {
        // Strong teal-ish pixels
        let mut bytes = Vec::new();
        for _ in 0..64 {
            bytes.extend_from_slice(&[30, 180, 165]);
        }
        let t = synthesize_from_rgb_bytes(&bytes, Some("/tmp/teal.png".to_string())).unwrap();
        assert_eq!(t.source, "image");
        assert!(t.canvas.starts_with('#') && t.canvas.len() == 7);
        assert!(t.primary.starts_with('#') && t.primary.len() == 7);
        let c = t.colors().into_iter().map(|s| s.trim_start_matches('#')).collect::<Vec<_>>().join(",");
        assert_eq!(c.split(',').count(), 14);
    }
}
