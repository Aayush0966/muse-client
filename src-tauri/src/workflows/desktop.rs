// Desktop app steps for workflows: drive a real window (Vesktop…) by its
// Hyprland window class, visually, one step at a time.
//
// Proven on Vesktop (XWayland): wtype typing never reaches it, xdotool
// typing does but its modifiers do not — so shortcuts go through Hyprland
// `hl.dsp.send_shortcut`, plain keys/typing through xdotool, and the mouse
// is parked in a corner (hover hijacks list selection, clicks land offset
// on a second monitor). Seeing is screenshot (grim) + threshold OCR
// (tesseract): the highlighted list row is grey-on-grey and plain OCR
// misses it. Linux/Hyprland only; other desktops get a clear error.
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use super::model::Act;

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    for pair in crate::desktop::session_env() {
        if let Some((k, v)) = pair.split_once('=') {
            cmd.env(k, v);
        }
    }
    let out = cmd.output().map_err(|e| format!("{program} did not run: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(format!("{program} failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[derive(Clone, Debug)]
struct Window {
    title: String,
    at: (i64, i64),
    size: (i64, i64),
}

fn window(app: &str) -> Result<Window, String> {
    if !cfg!(target_os = "linux") {
        return Err("desktop app steps are Linux/Hyprland only for now".into());
    }
    let text = run("hyprctl", &["clients", "-j"])?;
    let clients: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    for c in clients.as_array().into_iter().flatten() {
        if c["class"].as_str() == Some(app) {
            let pair = |v: &Value| (v[0].as_i64().unwrap_or(0), v[1].as_i64().unwrap_or(0));
            return Ok(Window { title: c["title"].as_str().unwrap_or_default().into(), at: pair(&c["at"]), size: pair(&c["size"]) });
        }
    }
    Err(format!("no {app} window is open; open the app first, then run it again"))
}

fn park(win: &Window) {
    let _ = run("hyprctl", &["dispatch", &format!("hl.dsp.cursor.move({{ x = {}, y = {} }})", win.at.0 + 10, win.at.1 + 10)]);
}

fn focus(app: &str) -> Result<Window, String> {
    let win = window(app)?;
    run("hyprctl", &["dispatch", &format!("hl.dsp.focus({{ window = \"class:{app}\" }})")])?;
    for _ in 0..20 {
        pause(200);
        if let Ok(text) = run("hyprctl", &["activewindow", "-j"]) {
            let active: Value = serde_json::from_str(&text).unwrap_or_default();
            if active["class"].as_str() == Some(app) {
                park(&win);
                return window(app);
            }
        }
    }
    Err(format!("{app} did not become the active window"))
}

fn key(app: &str, key: &str) -> Result<String, String> {
    focus(app)?;
    let lower = key.to_lowercase();
    if let Some((mods, rest)) = lower.split_once('+') {
        let mods = match mods {
            "ctrl" | "control" => "CTRL",
            "alt" => "ALT",
            "shift" => "SHIFT",
            "super" => "SUPER",
            _ => return Err(format!("unknown modifier in key “{key}”")),
        };
        let name = rest.to_uppercase();
        run("hyprctl", &["dispatch", &format!("hl.dsp.send_shortcut({{ mods = \"{mods}\", key = \"{name}\", window = \"class:{app}\" }})")])?;
    } else {
        run("xdotool", &["key", key])?;
    }
    pause(600);
    Ok(format!("Pressed {key} in {app}"))
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Screenshot the window and OCR it (thresholded). Lines with their height
/// fraction in the window, top to bottom. `centre` crops to the middle,
/// where a quick-switcher list lives, so chat text behind it is not read.
fn ocr_lines(win: &Window, centre: bool) -> Result<Vec<(String, f64)>, String> {
    let shot = std::env::temp_dir().join(format!("muse-workflow-{}-{}.png", std::process::id(), win.at.0));
    let geom = format!("{},{} {}x{}", win.at.0, win.at.1, win.size.0, win.size.1);
    run("grim", &["-g", &geom, shot.to_str().unwrap_or_default()])?;
    let script = r#"
import json, subprocess, sys, csv, io
from PIL import Image
shot, centre = sys.argv[1], sys.argv[2] == "1"
im = Image.open(shot); w, h = im.size
box = (int(w*0.22), int(h*0.03), int(w*0.78), int(h*0.78)) if centre else (0, 0, w, h)
crop = im.crop(box).resize((int((box[2]-box[0])*1.5), int((box[3]-box[1])*1.5)))
path = shot + ".thresh.png"
crop.convert("L").point(lambda p: 255 if p > 90 else 0).save(path)
tsv = subprocess.run(["tesseract", path, "stdout", "tsv"], capture_output=True, text=True).stdout
lines = {}
for row in csv.DictReader(io.StringIO(tsv), delimiter="\t", quoting=csv.QUOTE_NONE):
    try:
        if int(float(row["conf"])) < 30 or not row["text"].strip(): continue
    except Exception: continue
    lines.setdefault((row["block_num"], row["par_num"], row["line_num"]), []).append(row)
out = []
for key in sorted(lines, key=lambda k: min(int(r["top"]) for r in lines[k])):
    words = sorted(lines[key], key=lambda r: int(r["left"]))
    text = " ".join(r["text"] for r in words).strip(" |_~`")
    top = min(int(r["top"]) for r in words)
    y = (box[1] + top / 1.5) / h
    if len(text) >= 2: out.append({"text": text, "y": y})
print(json.dumps(out))
"#;
    let out = run("python3", &["-c", script, shot.to_str().unwrap_or_default(), if centre { "1" } else { "0" }]);
    let _ = std::fs::remove_file(&shot);
    let _ = std::fs::remove_file(format!("{}.thresh.png", shot.display()));
    let parsed: Value = serde_json::from_str(&out?).map_err(|e| format!("screenshot reading failed: {e}"))?;
    Ok(parsed.as_array().into_iter().flatten().filter_map(|l| Some((l["text"].as_str()?.to_string(), l["y"].as_f64().unwrap_or(0.0)))).collect())
}

/// A quick-switcher row's identity: "@ Bona Rider qwerty_4019" is display
/// name "Bona Rider" plus username "qwerty_4019" (the last token). A
/// single-token row is both. Group rows ("Name, Name, …") and channel rows
/// ("# general …") have no single identity and are never picked.
fn row_identity(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.contains(',') || line.starts_with('#') {
        return None;
    }
    let mut tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.first() == Some(&"@") {
        tokens.remove(0);
    }
    let first = tokens.first_mut()?;
    *first = first.strip_prefix('@').unwrap_or(first);
    if tokens.iter().any(|t| norm(t).is_empty()) {
        return None;
    }
    match tokens.len() {
        0 => None,
        1 => Some((tokens[0].to_string(), tokens[0].to_string())),
        _ => Some((tokens[..tokens.len() - 1].join(" "), tokens[tokens.len() - 1].to_string())),
    }
}

/// Exact recipient match only: the requested name must equal the row's whole
/// display name or whole username (case- and punctuation-insensitive, an
/// optional leading "@" aside). Never substring, prefix or fuzzy: "L" and
/// "El" must not match Lohkey, and a similar name means stop and ask.
fn row_matches(line: &str, text: &str) -> bool {
    let want = norm(text.trim().strip_prefix('@').unwrap_or(text.trim()));
    if want.is_empty() {
        return false;
    }
    match row_identity(line) {
        Some((display, username)) => norm(&display) == want || norm(&username) == want,
        None => false,
    }
}

/// Indices of rows exactly matching `text`, identical OCR duplicate rows
/// counted once. More than one distinct exact row is ambiguous: the caller
/// stops and asks instead of guessing.
fn exact_rows(lines: &[String], text: &str) -> Vec<usize> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if row_matches(line, text) && !seen.contains(&norm(line)) {
            seen.push(norm(line));
            out.push(i);
        }
    }
    out
}

/// The opened DM's identity (window title after "@") must exactly equal the
/// picked row's display name or username before anything is typed.
fn dm_matches_picked(dm: &str, picked_line: &str) -> bool {
    match row_identity(picked_line) {
        Some((display, username)) => {
            let dm = norm(dm.trim().strip_prefix('@').unwrap_or(dm.trim()));
            !dm.is_empty() && (dm == norm(&display) || dm == norm(&username))
        }
        None => false,
    }
}

/// Only a "Search <identity>" field whose whole remainder exactly equals the
/// requested name proves that DM is already open.
fn search_line_matches(line: &str, text: &str) -> bool {
    let want = norm(text.trim().strip_prefix('@').unwrap_or(text.trim()));
    if want.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    tokens.iter().position(|t| t.eq_ignore_ascii_case("search")).is_some_and(|i| {
        i + 1 < tokens.len() && norm(&tokens[i + 1..].join(" ")) == want
    })
}

fn ask_error(app: &str, text: &str, reason: &str, shown: &[String]) -> String {
    format!(
        "{reason} “{text}” in {app}; nothing sent. Shown instead (ask the user which one, do not guess):\n{}",
        shown.iter().take(6).map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
    )
}

fn check(app: &str, text: &str, mode: &str) -> Result<(String, String), String> {
    let win = focus(app)?;
    // Close any list left open, so the window itself is what is read.
    let _ = run("xdotool", &["key", "Escape"]);
    pause(700);
    let win = window(app).unwrap_or(win);
    let yes = match mode {
        "title" => norm(&win.title).contains(&norm(text)),
        "search" => {
            // Only the "Search <username>" field proves whose DM is open;
            // the name mentioned in chat history must not count.
            ocr_lines(&win, false)?.iter().any(|(line, _)| search_line_matches(line, text))
        }
        _ => {
            let all = ocr_lines(&win, false)?.into_iter().map(|(l, _)| l).collect::<Vec<_>>().join(" ");
            norm(&all).contains(&norm(text))
        }
    };
    Ok((format!("Screenshot {app}: {} “{}”", if yes { "shows" } else { "does not show" }, super::short(text, 40)), if yes { "yes".into() } else { "no".into() }))
}

fn pick(app: &str, text: &str) -> Result<(String, String), String> {
    let want = norm(text);
    let skip = ["where would you like", "previous channels", "protip", "learn more", "text channels", "voice channels", "start searches"];
    let mut shown: Vec<String> = Vec::new();
    for _ in 0..3 {
        let win = focus(app)?;
        park(&win);
        pause(800);
        let lines: Vec<String> = ocr_lines(&win, true)?
            .into_iter()
            .filter(|(line, y)| *y > 0.39 && norm(line) != want && !skip.iter().any(|s| line.to_lowercase().contains(s)))
            .map(|(line, _)| line)
            .collect();
        shown = lines.clone();
        let exact = exact_rows(&lines, text);
        if exact.len() > 1 {
            let _ = run("xdotool", &["key", "Escape"]);
            let candidates: Vec<String> = exact.iter().map(|&i| lines[i].clone()).collect();
            return Err(ask_error(app, text, "more than one exact match for", &candidates));
        }
        if let Some(&index) = exact.first() {
            for _ in 0..index {
                run("xdotool", &["key", "Down"])?;
                pause(250);
            }
            run("xdotool", &["key", "Return"])?;
            pause(1500);
            let title = window(app)?.title;
            let dm = title.rsplit('@').next().unwrap_or(&title);
            if dm.contains(',') {
                return Err(format!("that opened a group, not “{text}”; nothing sent"));
            }
            if dm_matches_picked(dm, &lines[index]) {
                return Ok((format!("Picked “{}” in {app}", super::short(&lines[index], 60)), lines[index].clone()));
            }
            return Err(format!("opened “{dm}”, which does not match “{text}”; nothing sent"));
        }
        pause(800);
    }
    let _ = run("xdotool", &["key", "Escape"]);
    Err(ask_error(app, text, "did not find an exact match for", &shown))
}

/// Run one desktop step. Returns (note, output kept for {{save}}).
pub fn act(act: &Act) -> Result<(String, String), String> {
    match act {
        Act::AppFocus { app } => {
            let win = focus(app)?;
            Ok((format!("Focused {app}: {}", super::short(&win.title, 60)), win.title))
        }
        Act::AppKey { app, key: name } => Ok((key(app, name)?, String::new())),
        Act::AppType { app, text, submit } => {
            focus(app)?;
            run("xdotool", &["type", "--delay", "30", text])?;
            pause(500);
            if *submit {
                run("xdotool", &["key", "Return"])?;
                pause(800);
            }
            Ok((format!("Typed {} characters in {app}", text.chars().count()), String::new()))
        }
        Act::AppCheck { app, text, mode } => check(app, text, mode),
        Act::AppPick { app, text } => pick(app, text),
        _ => Err("not a desktop step".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_never_match_a_longer_name() {
        // Regression: friend "L" (boss meant El) substring-matched Lohkey.
        assert!(!row_matches("@ Lohkey lohkey0166", "L"));
        assert!(!row_matches("@ Lohkey lohkey0166", "El"));
        assert!(!row_matches("@ Lohkey lohkey0166", "Loh"));
        assert!(!row_matches("@ Lohkey lohkey0166", "lohkey016"));
        assert!(!search_line_matches("Search Lohkey", "L"));
        assert!(!search_line_matches("Search lohkey0166", "El"));
    }

    #[test]
    fn exact_display_name_and_username_match() {
        assert!(row_matches("@ Lohkey lohkey0166", "Lohkey"));
        assert!(row_matches("@ Lohkey lohkey0166", "lohkey0166"));
        assert!(row_matches("@ Bona Rider qwerty_4019", "Bona Rider"));
        assert!(row_matches("@ Bona Rider qwerty_4019", "bona rider"));
        assert!(row_matches("@ Bona Rider qwerty_4019", "@qwerty_4019"));
        assert!(row_matches("@ El el_99", "El"));
        assert!(!row_matches("@ Bona Rider qwerty_4019", "Bona"));
        assert!(!row_matches("@ Bona Rider qwerty_4019", "Rider"));
        assert!(!row_matches("@ Bona Rider qwerty_4019", "qwerty"));
    }

    #[test]
    fn similar_only_stops_and_lists_candidates() {
        let lines = vec!["@ Lohkey lohkey0166".to_string(), "@ Roshan roshan__7".to_string()];
        assert!(exact_rows(&lines, "El").is_empty());
        let err = ask_error("vesktop", "El", "did not find an exact match for", &lines);
        assert!(err.contains("nothing sent"));
        assert!(err.contains("ask the user which one, do not guess"));
        assert!(err.contains("- @ Lohkey lohkey0166"));
        // Two distinct exact rows are ambiguous, not a pick.
        let ambiguous = vec!["@ El el_99".to_string(), "@ Someone el".to_string()];
        assert_eq!(exact_rows(&ambiguous, "El").len(), 2);
    }

    #[test]
    fn group_and_channel_rows_are_rejected() {
        assert!(!row_matches("El, Lohkey, Roshan", "El"));
        assert!(!row_matches("# el announcements", "El"));
        assert!(exact_rows(&["El, Lohkey".to_string()], "El").is_empty());
    }

    #[test]
    fn opened_dm_must_exactly_match_the_picked_row() {
        assert!(dm_matches_picked("Lohkey", "@ Lohkey lohkey0166"));
        assert!(dm_matches_picked("lohkey0166", "@ Lohkey lohkey0166"));
        assert!(dm_matches_picked("Bona Rider", "@ Bona Rider qwerty_4019"));
        assert!(!dm_matches_picked("Lohkey", "@ El el_99"));
        assert!(!dm_matches_picked("El", "@ Lohkey lohkey0166"));
        assert!(search_line_matches("Search qwerty_4019", "qwerty_4019"));
        assert!(search_line_matches("Search Bona Rider", "Bona Rider"));
        assert!(!search_line_matches("Search Bona Rider", "Bona"));
    }
}
