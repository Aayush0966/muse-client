// Run a code block from the chat (its Run button), isolated with bubblewrap:
// no network, no home folder, no user files, a fresh /tmp, its own process
// tree that dies with the app, a time limit and an output cap. Only the
// system's programs are visible, read-only. HTML and browser JavaScript never
// come here: the chat page plays them in its own sandboxed frame.
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::io::AsyncReadExt;

/// The most code one run takes.
const MOST_CODE: usize = 16 * 1024 * 1024;
/// The most output kept from each stream.
const MOST_OUTPUT: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Serialize)]
pub(crate) struct Ran {
    stdout: String,
    stderr: String,
    /// The exit code, or null when it was stopped.
    code: Option<i32>,
    timed_out: bool,
    ms: u64,
}

/// The interpreter for a code block's language: (file name, program, arguments before the file).
fn interpreter(lang: &str) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    Some(match lang.trim().to_ascii_lowercase().as_str() {
        "python" | "py" | "python3" => ("main.py", "python3", &[]),
        "bash" | "shell" | "sh" | "zsh" | "console" => ("main.sh", "bash", &[]),
        "node" | "nodejs" | "mjs" => ("main.mjs", "node", &[]),
        "ruby" | "rb" => ("main.rb", "ruby", &[]),
        "perl" | "pl" => ("main.pl", "perl", &[]),
        "lua" => ("main.lua", "lua", &[]),
        "php" => ("main.php", "php", &[]),
        _ => return None,
    })
}

/// Whether the system has `program` where the sandbox can see it.
fn installed(program: &str) -> bool {
    ["/usr/bin", "/bin", "/usr/local/bin"].iter().any(|dir| std::path::Path::new(dir).join(program).exists())
}

/// Read at most MOST_OUTPUT bytes, then keep draining so the program never blocks on a full pipe.
async fn capped<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> (String, bool) {
    let mut kept = Vec::new();
    let mut buf = [0u8; 8192];
    let mut cut = false;
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = MOST_OUTPUT.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                cut |= n > room;
            }
        }
    }
    (String::from_utf8_lossy(&kept).into_owned(), cut)
}

fn sandbox_args(file: &std::path::Path, name: &str, program: &str, before: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = [
        "--unshare-all", "--die-with-parent", "--new-session", "--clearenv",
        "--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin",
        "--setenv", "HOME", "/tmp", "--setenv", "LANG", "C.UTF-8",
        "--ro-bind-try", "/usr", "/usr", "--ro-bind-try", "/bin", "/bin",
        "--ro-bind-try", "/lib", "/lib", "--ro-bind-try", "/lib64", "/lib64",
        "--ro-bind-try", "/etc/ld.so.cache", "/etc/ld.so.cache",
        "--ro-bind-try", "/etc/alternatives", "/etc/alternatives",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.extend(["--ro-bind".into(), file.display().to_string(), format!("/tmp/run/{name}")]);
    args.extend(["--chdir".into(), "/tmp/run".into(), program.into()]);
    args.extend(before.iter().map(|s| s.to_string()));
    args.push(name.into());
    args
}

/// Run `code` written in `lang`. Only a chat page may ask, for the user's click.
#[tauri::command]
pub(crate) async fn code_run(webview: tauri::Webview, lang: String, code: String) -> Result<Ran, String> {
    crate::gateway::service::own(&webview)?;
    if code.len() > MOST_CODE {
        return Err("this code is too long to run here".into());
    }
    let (name, program, before) = interpreter(&lang).ok_or_else(|| format!("{lang} code cannot be run here"))?;
    if !installed("bwrap") {
        return Err("Running code needs bubblewrap (bwrap) for isolation. Install it with your package manager, for example: sudo pacman -S bubblewrap, or sudo apt install bubblewrap.".into());
    }
    if !installed(program) {
        return Err(format!("{program} is not installed on this computer"));
    }
    let dir = std::env::temp_dir().join(format!("muse-run-{}-{}", std::process::id(), crate::gateway::conn::request_id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(name);
    std::fs::write(&file, &code).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let result = async {
        let mut child = tokio::process::Command::new("bwrap")
            .args(sandbox_args(&file, name, program, before))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("could not start the sandbox: {e}"))?;
        let out = tokio::spawn(capped(child.stdout.take().ok_or("no output")?));
        let err = tokio::spawn(capped(child.stderr.take().ok_or("no output")?));
        let (code, timed_out) = match tokio::time::timeout(TIMEOUT, child.wait()).await {
            Ok(status) => (status.map_err(|e| e.to_string())?.code(), false),
            Err(_) => {
                let _ = child.kill().await;
                (None, true)
            }
        };
        let (mut stdout, cut_out) = out.await.unwrap_or_default();
        let (mut stderr, cut_err) = err.await.unwrap_or_default();
        if cut_out {
            stdout.push_str("\n… (output cut)");
        }
        if cut_err {
            stderr.push_str("\n… (output cut)");
        }
        if timed_out {
            stderr.push_str(&format!("\nStopped after {} s.", TIMEOUT.as_secs()));
        }
        Ok(Ran { stdout, stderr, code, timed_out, ms: started.elapsed().as_millis() as u64 })
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_languages_run() {
        assert_eq!(super::interpreter("Python").map(|i| i.1), Some("python3"));
        assert_eq!(super::interpreter("sh").map(|i| i.1), Some("bash"));
        assert!(super::interpreter("html").is_none() && super::interpreter("javascript").is_none() && super::interpreter("rust").is_none());
    }

    #[test]
    fn the_sandbox_has_no_network_and_no_home() {
        let args = super::sandbox_args(std::path::Path::new("/tmp/x/main.py"), "main.py", "python3", &[]);
        assert!(args.contains(&"--unshare-all".to_string()) && args.contains(&"--clearenv".to_string()));
        assert!(!args.iter().any(|a| a == "/home" || a.starts_with("/home/") || a == "/root"));
        assert_eq!(&args[args.len() - 2..], ["python3", "main.py"]);
    }
}
