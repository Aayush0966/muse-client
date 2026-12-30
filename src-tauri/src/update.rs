// Updating from GitHub Releases: download the prebuilt binary for the latest
// release — the same asset install.sh installs — verify it when GitHub gives
// a checksum, and put it where this one runs from. Runs only when the user
// asks, from the app's own interface.
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};

use serde::Serialize;
use tauri::{AppHandle, Emitter, EventTarget, Manager};

/// Where releases are published: owner/repository on GitHub.
const REPOSITORY: &str = "Aayush0966/muse-client";
/// This build's version. Releases are tagged `v<version>`; bump the version
/// in tauri.conf.json and Cargo.toml when cutting one.
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Set by build.rs; non-empty when built with uncommitted changes.
const BUILT_DIRTY: &str = env!("MUSE_BUILD_DIRTY");
/// Lines of a failed step kept for the error.
const TAIL: usize = 12;

#[derive(Serialize, Clone, Default)]
pub(crate) struct State {
    /// "idle", "checking", "confirm", "downloading", "installed",
    /// "current", "blocked" or "failed".
    phase: &'static str,
    message: String,
    /// The newest line from the step that is running.
    detail: String,
    /// What the new version brings.
    changes: Vec<String>,
    version: String,
}

#[derive(Default)]
pub(crate) struct Updater(Mutex<State>);

fn set(app: &AppHandle, change: impl FnOnce(&mut State)) {
    if let Ok(mut state) = app.state::<Updater>().0.lock() {
        change(&mut state);
    }
    let _ = app.emit_to(EventTarget::webview("main"), "update://changed", ());
}

fn say(app: &AppHandle, phase: &'static str, message: impl Into<String>) {
    set(app, |s| {
        s.phase = phase;
        s.message = message.into();
        s.detail.clear();
    });
}

/// A helper program, without the bridge's secret.
fn tool(program: &str) -> Command {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new(program);
    command
        .env("PATH", format!("{path}:/usr/local/bin:/usr/bin:/bin"))
        .env_remove("MUSE_CLIENT_BRIDGE_TOKEN")
        // The AppImage runtime sets LD_LIBRARY_PATH to its bundled libs;
        // an old bundled libnghttp2 there breaks the system curl
        // (symbol lookup error), so helpers must run with the system
        // library path instead.
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD");
    command
}

/// Run to the end, handing each line of output to `line`.
fn run(command: &mut Command, mut line: impl FnMut(&str)) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("{name}: {e}"))?;
    let (tx, rx) = mpsc::channel::<String>();
    let streams: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ];
    for stream in streams.into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut bytes = Vec::new();
            while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
                let _ = tx.send(String::from_utf8_lossy(&bytes).trim_end().to_string());
                bytes.clear();
            }
        });
    }
    drop(tx);
    let mut tail = VecDeque::new();
    for text in rx {
        if text.trim().is_empty() {
            continue;
        }
        line(&text);
        tail.push_back(text);
        if tail.len() > TAIL {
            tail.pop_front();
        }
    }
    let status = child.wait().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        return Ok(());
    }
    Err(format!("{name} failed.\n{}", Vec::from(tail).join("\n")))
}

/// Run a helper and collect everything it prints.
fn capture(command: &mut Command) -> Result<String, String> {
    let mut lines = Vec::new();
    run(command, |line| lines.push(line.to_string()))?;
    Ok(lines.join("\n"))
}

/// "v1.2.3" or "1.2.3" as a comparable triple; anything else is not a version.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.split('-').next()?.parse::<u64>().ok();
    Some((next()?, next()?, next()?))
}

/// The release asset's architecture name for this machine, if one is built.
fn asset_arch() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

struct Release {
    tag: String,
    version: (u64, u64, u64),
    asset_url: String,
    /// SHA-256 of the asset, when GitHub reports one.
    sha256: Option<String>,
    /// Release notes, one short line each.
    notes: Vec<String>,
}

fn asset_name(arch: &str) -> String {
    format!("muse-client_linux_{arch}.tar.gz")
}

/// Release notes as a few plain lines for the settings screen.
fn note_lines(body: &str) -> Vec<String> {
    body.lines()
        .map(|line| line.trim().trim_start_matches(['#', '-', '*', '>', ' ']).trim())
        .filter(|line| !line.is_empty())
        .take(8)
        .map(|line| line.chars().take(120).collect())
        .collect()
}

/// The latest release from the GitHub API: tag, notes, asset and checksum.
fn latest_from_api(arch: &str) -> Result<Release, String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let json = capture(tool("curl").args(["-fsSL", "-H", "Accept: application/vnd.github+json", &url]))?;
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| format!("GitHub's answer was not understood: {e}"))?;
    let tag = value["tag_name"].as_str().ok_or("GitHub's answer had no release tag")?.to_string();
    let version = parse_version(&tag).ok_or_else(|| format!("release tag {tag} is not a version"))?;
    let wanted = asset_name(arch);
    let asset = value["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|asset| asset["name"].as_str() == Some(wanted.as_str())))
        .ok_or_else(|| format!("release {tag} has no {wanted}"))?;
    let asset_url = asset["browser_download_url"].as_str().ok_or("the release asset has no download address")?.to_string();
    let sha256 = asset["digest"].as_str().and_then(|digest| digest.strip_prefix("sha256:")).map(str::to_string);
    let notes = note_lines(value["body"].as_str().unwrap_or_default());
    Ok(Release { tag, version, asset_url, sha256, notes })
}

/// The latest release without the API (which rate-limits): follow the
/// /releases/latest redirect to its tag and build the asset address.
fn latest_from_redirect(arch: &str) -> Result<Release, String> {
    let url = format!("https://github.com/{REPOSITORY}/releases/latest");
    let effective = capture(tool("curl").args(["-fsSLI", "-o", "/dev/null", "-w", "%{url_effective}", &url]))?;
    let tag = effective.trim().rsplit("/tag/").next().filter(|tag| parse_version(tag).is_some()).ok_or("could not tell what the latest release is")?.to_string();
    let version = parse_version(&tag).unwrap_or_default();
    let asset_url = format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{}", asset_name(arch));
    Ok(Release { tag, version, asset_url, sha256: None, notes: Vec::new() })
}

fn latest_release(arch: &str) -> Result<Release, String> {
    latest_from_api(arch).or_else(|_| latest_from_redirect(arch))
}

/// Put `new` where `running` is, keeping the old one beside it.
fn install(new: &Path, running: &Path, label: &str) -> Result<PathBuf, String> {
    let name = running.file_name().and_then(|n| n.to_str()).ok_or("this program has no file name")?;
    let backup = running.with_file_name(format!("{name}.before-{label}"));
    let staged = running.with_file_name(format!(".{name}.new"));
    let fail = |what: &str, e: std::io::Error| format!("Could not {what}: {e}");
    std::fs::copy(running, &backup).map_err(|e| fail("keep a copy of the old version", e))?;
    std::fs::copy(new, &staged).map_err(|e| fail("copy the new version", e))?;
    // A rename swaps it in one step, even while the old one is running.
    std::fs::rename(&staged, running).map_err(|e| fail("replace the program", e))?;
    Ok(backup)
}

/// The same swap with one password prompt, for a system-wide install the
/// user cannot write to directly (install.sh puts it in /usr/local/bin).
fn install_elevated(new: &Path, running: &Path, label: &str) -> Result<PathBuf, String> {
    let name = running.file_name().and_then(|n| n.to_str()).ok_or("this program has no file name")?;
    let backup = running.with_file_name(format!("{name}.before-{label}"));
    let staged = running.with_file_name(format!(".{name}.new"));
    run(
        tool("pkexec")
            .arg("sh")
            .arg("-c")
            .arg("cp \"$1\" \"$2\" && install -m755 \"$3\" \"$4\" && mv \"$4\" \"$5\"")
            .arg("sh")
            .arg(running)
            .arg(&backup)
            .arg(new)
            .arg(&staged)
            .arg(running),
        |_| {},
    )?;
    Ok(backup)
}

fn update(app: &AppHandle, confirmed: bool) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Err("Updating from inside the app works on Linux only.".into());
    }
    let arch = asset_arch().ok_or("No prebuilt release is made for this computer's architecture.")?;
    for needed in ["curl", "tar"] {
        run(tool(needed).arg("--version"), |_| {}).map_err(|_| format!("Updating needs {needed}, which was not found."))?;
    }

    let release = latest_release(arch)?;
    let current = parse_version(CURRENT).unwrap_or_default();
    if release.version <= current {
        say(app, "current", format!("You have the latest release ({}).", release.tag));
        return Ok(());
    }
    let notes = if release.notes.is_empty() { vec![format!("Release {} is available.", release.tag)] } else { release.notes.clone() };
    set(app, |s| s.changes = notes);
    if !BUILT_DIRTY.is_empty() && !confirmed {
        say(
            app,
            "confirm",
            format!("Release {} is available. This build was made with uncommitted changes: updating replaces it with the release.", release.tag),
        );
        return Ok(());
    }

    let root = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("update");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let archive = root.join(asset_name(arch));
    say(app, "downloading", format!("Downloading {}…", release.tag));
    run(tool("curl").args(["-fsSL", "-o"]).arg(&archive).arg(&release.asset_url), |line| {
        set(app, |s| s.detail = line.chars().take(200).collect())
    })?;
    if let Some(expected) = &release.sha256 {
        let printed = capture(tool("sha256sum").arg(&archive))?;
        let actual = printed.split_whitespace().next().unwrap_or_default();
        if !actual.eq_ignore_ascii_case(expected) {
            return Err("The download did not match GitHub's checksum, so it was not installed.".into());
        }
    }
    run(tool("tar").arg("-xzf").arg(&archive).arg("-C").arg(&root), |_| {})?;
    let binary = root.join("muse-client");
    if !binary.is_file() {
        return Err("The release archive did not contain the program.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755));
    }
    let running = tauri::process::current_binary(&app.env()).map_err(|e| e.to_string())?;
    let backup = match install(&binary, &running, &release.tag) {
        Ok(backup) => backup,
        Err(direct) => install_elevated(&binary, &running, &release.tag).map_err(|_| {
            format!(
                "Could not replace {} ({direct}). Re-run the installer instead:\n  curl -fsSL https://raw.githubusercontent.com/{REPOSITORY}/main/install.sh | sh",
                running.display()
            )
        })?,
    };
    say(
        app,
        "installed",
        format!("Version {} is installed. Restart to use it. The old one is kept as {}.", release.tag, backup.display()),
    );
    Ok(())
}

#[tauri::command]
pub(crate) fn update_state(app: AppHandle) -> State {
    let mut state = app.state::<Updater>().0.lock().map(|s| s.clone()).unwrap_or_default();
    if state.phase.is_empty() {
        state.phase = "idle";
    }
    let dirty = if BUILT_DIRTY.is_empty() { "" } else { " with local changes" };
    state.version = format!("v{CURRENT}{dirty}");
    state
}

/// Check GitHub Releases and, if there is a newer one, download and install
/// its prebuilt binary. `confirmed` accepts replacing a locally changed build.
#[tauri::command]
pub(crate) fn update_run(app: AppHandle, confirmed: bool) -> Result<(), String> {
    {
        let updater = app.state::<Updater>();
        let mut state = updater.0.lock().map_err(|e| e.to_string())?;
        if matches!(state.phase, "checking" | "downloading" | "installed") {
            return Ok(());
        }
        *state = State { phase: "checking", message: "Checking GitHub…".into(), ..State::default() };
    }
    std::thread::spawn(move || {
        set(&app, |_| {});
        if let Err(error) = update(&app, confirmed) {
            say(&app, "failed", format!("{error}\nNothing was changed."));
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn update_restart(app: AppHandle) -> Result<(), String> {
    let installed = app.state::<Updater>().0.lock().is_ok_and(|s| s.phase == "installed");
    if !installed {
        return Err("there is no new version to restart into".into());
    }
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("muse-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn versions_compare_in_order() {
        assert_eq!(parse_version("v0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_version("1.10.0"), Some((1, 10, 0)));
        assert!(parse_version("v0.2.0") > parse_version("v0.1.9"));
        assert!(parse_version("v1.0.0") > parse_version("v0.9.9"));
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("v1.2"), None);
    }

    #[test]
    fn installing_keeps_the_old_program() {
        let folder = scratch("install");
        let (new, running) = (folder.join("new"), folder.join("muse-client"));
        std::fs::write(&new, "2").unwrap();
        std::fs::write(&running, "1").unwrap();
        let backup = install(&new, &running, "v0.1.3").unwrap();
        assert_eq!(std::fs::read_to_string(&running).unwrap(), "2");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "1");
        assert!(backup.ends_with("muse-client.before-v0.1.3"));
        assert!(install(&folder.join("missing"), &running, "x").is_err());
        assert_eq!(std::fs::read_to_string(&running).unwrap(), "2");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_failed_step_says_why() {
        let error = run(tool("sh").args(["-c", "echo broken >&2; exit 3"]), |_| {}).unwrap_err();
        assert!(error.contains("broken"));
    }
}
