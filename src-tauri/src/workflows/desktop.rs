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

/// How alike two short names are, 0..1 (OCR reads qwerty as querty).
fn alike(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])));
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / a.len().max(b.len()) as f64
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
            ocr_lines(&win, false)?.iter().any(|(line, _)| {
                line.split_whitespace().collect::<Vec<_>>().windows(2).any(|w| {
                    if !w[0].eq_ignore_ascii_case("search") {
                        return false;
                    }
                    let (want, got) = (norm(text), norm(w[1]));
                    got.starts_with(&want) || alike(&want, &got.chars().take(want.len()).collect::<String>()) > 0.7
                })
            })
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
        let at = lines.iter().position(|line| {
            if !norm(line).contains(&want) {
                return false;
            }
            if line.contains(',') && !text.contains(',') {
                // A group row is "Name, Name, …". Allow an OCR junk comma
                // when a username-like word contains the name (roshan__7).
                return line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|t| norm(t).starts_with(&want) && norm(t) != want);
            }
            true
        });
        if let Some(index) = at {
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
            if norm(&lines[index]).contains(&norm(dm)) || norm(dm).contains(&want) {
                return Ok((format!("Picked “{}” in {app}", super::short(&lines[index], 60)), lines[index].clone()));
            }
            return Err(format!("opened “{dm}”, which does not match “{text}”; nothing sent"));
        }
        pause(800);
    }
    let _ = run("xdotool", &["key", "Escape"]);
    Err(format!(
        "did not find “{text}” in {app}; nothing sent. Shown instead (ask the user which one, do not guess):\n{}",
        shown.iter().take(6).map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
    ))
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
    fn ocr_names_are_alike_enough() {
        assert!(norm("qwerty_4019").starts_with(&norm("Qwerty")));
        assert!(alike("qwerty", "querty") > 0.7);
        assert!(alike("roshan", "qwerty4019") < 0.7);
        assert_eq!(norm("Bona Rider!"), "bonarider");
    }
}
