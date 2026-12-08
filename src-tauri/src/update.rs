// Updating from GitHub: fetch the source of the main branch, build it, and put
// the new program where this one runs from. Only ever forward: the new version
// must include everything this one was built from, so unpushed work is never
// replaced. Runs only when the user asks, from the app's own interface.
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};

use serde::Serialize;
use tauri::{AppHandle, Emitter, EventTarget, Manager};

const REPOSITORY: &str = "https://github.com/Aayush0966/muse-client.git";
const BRANCH: &str = "main";
/// Set by build.rs; empty when built outside a git checkout.
const BUILT_FROM: &str = env!("MUSE_BUILD_COMMIT");
const BUILT_DIRTY: &str = env!("MUSE_BUILD_DIRTY");
/// Lines of a failed step kept for the error.
const TAIL: usize = 12;

#[derive(Serialize, Clone, Default)]
pub(crate) struct State {
    /// "idle", "checking", "confirm", "building", "installed", "current",
    /// "blocked" or "failed".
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

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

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

/// A build tool, without the bridge's secret and with cargo's folder on PATH.
fn tool(program: &str) -> Command {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new(program);
    command
        .env("PATH", format!("{path}:{home}/.cargo/bin:/usr/local/bin:/usr/bin"))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("CARGO_TERM_COLOR", "never")
        .env("NO_COLOR", "1")
        .env_remove("MUSE_CLIENT_BRIDGE_TOKEN");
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

fn git(folder: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    run(tool("git").arg("-C").arg(folder).args(args), |l| lines.push(l.to_string()))?;
    Ok(lines)
}

#[derive(PartialEq, Debug)]
enum Verdict {
    Current,
    Newer,
    /// The running build has commits GitHub's branch lacks.
    Diverged,
    /// GitHub does not know what the running build was made from.
    Unknown,
}

fn compare(folder: &Path, built: &str, latest: &str) -> Verdict {
    if built.is_empty() || git(folder, &["cat-file", "-e", &format!("{built}^{{commit}}")]).is_err() {
        Verdict::Unknown
    } else if built == latest {
        Verdict::Current
    } else if git(folder, &["merge-base", "--is-ancestor", built, latest]).is_ok() {
        Verdict::Newer
    } else {
        Verdict::Diverged
    }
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

fn update(app: &AppHandle, confirmed: bool) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Err("Updating from inside the app works on Linux only.".into());
    }
    let root = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("update");
    let source = root.join("source");
    let target = root.join("target");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    for needed in ["git", "npm", "cargo", "cmake"] {
        run(tool(needed).arg("--version"), |_| {}).map_err(|_| format!("Updating needs {needed}, which was not found."))?;
    }

    if source.join(".git").is_dir() {
        git(&source, &["remote", "set-url", "origin", REPOSITORY])?;
        git(&source, &["fetch", "--prune", "origin"])?;
    } else {
        let _ = std::fs::remove_dir_all(&source);
        run(tool("git").args(["clone", "--quiet", REPOSITORY]).arg(&source), |_| {})?;
    }
    let latest = git(&source, &["rev-parse", &format!("origin/{BRANCH}")])?.concat();
    match compare(&source, BUILT_FROM, &latest) {
        Verdict::Current => {
            let local = if BUILT_DIRTY.is_empty() { "" } else { " This build also has changes that are not on GitHub." };
            say(app, "current", format!("This is the latest version on GitHub.{local}"));
            return Ok(());
        }
        Verdict::Unknown => {
            say(app, "blocked", "This app was built from commits that are not on GitHub. Push them to main, then check again. Nothing was changed.");
            return Ok(());
        }
        Verdict::Diverged => {
            say(app, "blocked", "GitHub's main does not have everything this app has. Merge your work into main, then check again. Nothing was changed.");
            return Ok(());
        }
        Verdict::Newer => {}
    }
    let changes = git(&source, &["log", "--no-merges", "--format=%s", "-n", "12", &format!("{BUILT_FROM}..{latest}")])?;
    set(app, |s| s.changes = changes);
    if !BUILT_DIRTY.is_empty() && !confirmed {
        say(app, "confirm", "A newer version is on GitHub. This build was made with uncommitted changes: if they are not in that version, updating removes them.");
        return Ok(());
    }

    let step = |message: &str, command: &mut Command| {
        say(app, "building", message);
        run(command, |line| set(app, |s| s.detail = line.chars().take(200).collect()))
    };
    git(&source, &["checkout", "--force", "--detach", &latest])?;
    git(&source, &["clean", "-fdq", "-e", "node_modules"])?;
    step("Getting the new version's libraries…", tool("npm").args(["ci", "--no-audit", "--no-fund"]).current_dir(&source))?;
    step(
        "Building. This takes a few minutes; you can keep using the app.",
        tool("npm").args(["run", "tauri", "build", "--", "--no-bundle"]).current_dir(&source).env("CARGO_TARGET_DIR", &target),
    )?;
    let built = target.join("release").join("muse-client");
    if !built.is_file() {
        return Err("The build finished but produced no program.".into());
    }
    let running = tauri::process::current_binary(&app.env()).map_err(|e| e.to_string())?;
    let backup = install(&built, &running, short(&latest))?;
    say(
        app,
        "installed",
        format!("Version {} is installed. Restart to use it. The old one is kept as {}.", short(&latest), backup.display()),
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
    state.version = if BUILT_FROM.is_empty() { "unknown".into() } else { format!("{}{dirty}", short(BUILT_FROM)) };
    state
}

/// Check GitHub and, if there is something newer, build and install it.
/// `confirmed` accepts losing uncommitted changes in the running build.
#[tauri::command]
pub(crate) fn update_run(app: AppHandle, confirmed: bool) -> Result<(), String> {
    {
        let updater = app.state::<Updater>();
        let mut state = updater.0.lock().map_err(|e| e.to_string())?;
        if matches!(state.phase, "checking" | "building" | "installed") {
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
    fn only_a_version_that_has_everything_is_installed() {
        let repo = scratch("git");
        let run = |args: &[&str]| {
            let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"];
            all.extend(args);
            git(&repo, &all).unwrap().concat()
        };
        let commit = |message: &str| {
            run(&["commit", "-q", "--allow-empty", "-m", message]);
            run(&["rev-parse", "HEAD"])
        };
        run(&["init", "-q", "-b", "main"]);
        let first = commit("first");
        let second = commit("second");
        run(&["checkout", "-q", "-b", "side", &first]);
        let side = commit("side");
        assert_eq!(compare(&repo, &second, &second), Verdict::Current);
        assert_eq!(compare(&repo, &first, &second), Verdict::Newer);
        // Behind or beside the running build: left alone.
        assert_eq!(compare(&repo, &second, &first), Verdict::Diverged);
        assert_eq!(compare(&repo, &side, &second), Verdict::Diverged);
        assert_eq!(compare(&repo, &"0".repeat(40), &second), Verdict::Unknown);
        assert_eq!(compare(&repo, "", &second), Verdict::Unknown);
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn installing_keeps_the_old_program() {
        let folder = scratch("install");
        let (new, running) = (folder.join("new"), folder.join("muse-client"));
        std::fs::write(&new, "2").unwrap();
        std::fs::write(&running, "1").unwrap();
        let backup = install(&new, &running, "abc1234").unwrap();
        assert_eq!(std::fs::read_to_string(&running).unwrap(), "2");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "1");
        assert!(backup.ends_with("muse-client.before-abc1234"));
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
