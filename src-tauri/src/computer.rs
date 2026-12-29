// Computer tools: Muse reads, lists, writes and edits files and runs commands
// on this computer, from Work chats only, inside the folders the user allowed
// in Settings (none by default). Reads and a short list of read-only commands
// run on their own; writes and every other command ask the user, who sees
// exactly what will happen; destructive commands are marked and never run
// without a yes; sudo and its kind are never run. Secret files (keys, .env,
// credentials, this app's own data) are off limits even inside an allowed
// folder, and commands run without secret-looking environment variables.
// Every call is logged for the Debugger.
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::approvals::ApprovalMode;

/// Tool names, as the skill file lists them. `computer_help` gives the rest.
pub(crate) const TOOLS: &[(&str, &str)] = &[
    ("computer_help", "arguments of these tools, and the folders the user allowed"),
    ("read_file", "read a text file"),
    ("show_image", "display a local image file from an allowed folder directly in the chat"),
    ("list_dir", "list a folder"),
    ("write_file", "create or replace a file (asks the user)"),
    ("edit_file", "replace text in a file (asks the user)"),
    ("run_command", "run a program: read-only ones at once, others ask the user"),
    ("git_status", "git status of a repository"),
    ("git_diff", "git diff of a repository"),
];

const HELP: &str = r#"Computer tools (Work mode only). Paths may be absolute, ~/..., or relative to the first allowed folder. Anything outside the allowed folders is refused, and so are secret files (.env, keys, credentials, the app's own data).

| tool | arguments |
|---|---|
| read_file | path; offset? (characters, for the next part) |
| show_image | path; caption? — returns a `local://` markdown image tag you can paste in your reply so the image renders inline in chat |
| list_dir | path; offset? (entries) |
| write_file | path, content. Asks the user |
| edit_file | path, old, new; all? (replace every match; otherwise old must match exactly once). Asks the user |
| run_command | argv (["git", "log", "-5"]) or command ("git log -5"; no shell, so no pipes, redirects, ; or &&); cwd?; timeout_secs? (up to 120); offset? |
| git_status | repo |
| git_diff | repo; path?; staged?; offset? |

Read-only commands (ls, cat, head, tail, wc, grep, rg, find, tree, du, stat, diff, git status/diff/log/show/blame/ls-files) run at once. Any other command, and every write or edit, asks the user, who sees it exactly (unless the user set this chat to "Approve all in chat"). sudo is never run. Results are cut at about 3500 characters: ask again with the offset the result gives."#;

/// Characters of one result. Below apptools' cap, so its cut never hides
/// the "ask again with offset" line.
const PAGE: usize = 3_500;
const MAX_READ: u64 = 10 * 1024 * 1024;
const MAX_MEDIA_READ: u64 = 25 * 1024 * 1024;
const LOCAL_MEDIA_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "ico", "jfif",
];
const MAX_WRITE: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 2_000;

const NO_FOLDERS: &str = "no folders are allowed for computer tools. The user can add one in Settings (Computer access).";

pub(crate) fn is_tool(name: &str) -> bool {
    TOOLS.iter().any(|(n, _)| *n == name)
}

/// Programs the app never runs, whoever asks.
pub(crate) const NEVER: &[&str] = &["sudo", "sudoedit", "doas", "su", "pkexec", "run0"];
/// Programs that delete, overwrite, or change permissions or processes.
pub(crate) const DESTRUCTIVE: &[&str] = &[
    "rm", "rmdir", "mv", "cp", "dd", "shred", "chmod", "chown", "chgrp", "kill", "killall", "pkill", "truncate", "unlink",
    "ln", "fdisk", "parted", "wipefs", "systemctl", "reboot", "shutdown", "poweroff", "halt", "crontab", "install", "rsync",
];
/// Programs that only read, when used without the options below.
const READ_ONLY: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "pwd", "stat", "du", "tree", "grep", "rg", "find", "diff", "echo", "which",
    "realpath", "basename", "dirname",
];
/// Programs that run other programs: whatever they are given is looked at.
const WRAPPERS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "env", "xargs", "nice", "nohup", "timeout", "stdbuf", "ionice", "time",
    "watch", "flock", "setsid", "script", "busybox", "python", "python3", "perl", "ruby", "node",
];
/// find options that write or run something.
pub(crate) const FIND_ACTS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls"];
const GIT_READ: &[&str] = &["status", "diff", "log", "show", "ls-files", "rev-parse", "blame", "shortlog", "describe"];
pub(crate) const GIT_DESTRUCTIVE: &[&str] = &[
    "push", "reset", "clean", "checkout", "restore", "rm", "mv", "rebase", "filter-branch", "filter-repo", "gc", "prune",
    "reflog", "update-ref", "branch", "tag", "stash", "switch",
];
/// git branch options that only list.
const GIT_BRANCH_LIST: &[&str] = &["-a", "-r", "-v", "-vv", "--all", "--list", "--show-current", "--remotes", "--verbose"];
/// Repository config can make git run programs (core.fsmonitor, hooks,
/// external diff and textconv drivers); read-only git runs without them.
const GIT_SAFE: &[&str] = &["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"];

#[derive(Debug, PartialEq, Clone, Copy)]
enum Class {
    /// Read-only: runs without asking.
    Auto,
    /// Asks the user.
    Ask,
    /// Asks the user, marked as able to delete or change things.
    Destructive,
    /// Never runs.
    Never,
}

pub(crate) fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn classify(argv: &[String]) -> Class {
    let program = base(&argv[0]);
    let args = &argv[1..];
    let is = |list: &[&str], word: &str| list.contains(&word) || (list == DESTRUCTIVE && word.starts_with("mkfs"));
    // What a wrapper or shell is handed is a command too.
    let words: Vec<&str> = if WRAPPERS.contains(&program) {
        args.iter()
            .flat_map(|a| a.split(|c: char| c.is_whitespace() || ";|&()`'\"$<>".contains(c)))
            .filter(|w| !w.is_empty())
            .map(base)
            .chain([program])
            .collect()
    } else {
        vec![program]
    };
    if words.iter().any(|w| is(NEVER, w)) {
        return Class::Never;
    }
    if words.iter().any(|w| is(DESTRUCTIVE, w)) {
        return Class::Destructive;
    }
    if program == "git" {
        return git_class(args);
    }
    if program == "find" && args.iter().any(|a| FIND_ACTS.contains(&a.as_str())) {
        return Class::Destructive;
    }
    if !READ_ONLY.contains(&program) {
        return Class::Ask;
    }
    // rg --pre runs a program; --output and tree -o write files. Following
    // links (grep -R, find -L, ls -L, rg --follow, tree -l) could read
    // outside the allowed folders through a link inside them; ls -R does not
    // follow links.
    let follows = |a: &str| {
        a == "-follow"
            || a.starts_with("--follow")
            || a.starts_with("--dereference")
            || (a.starts_with('-') && !a.starts_with("--") && (a.contains('L') || (program == "grep" && a.contains('R'))))
            || (program == "tree" && a == "-l")
    };
    if args.iter().any(|a| a.starts_with("--pre") || a.starts_with("--output") || (program == "tree" && a == "-o") || follows(a)) {
        return Class::Ask;
    }
    Class::Auto
}

fn git_class(args: &[String]) -> Class {
    let Some(sub) = args.first() else { return Class::Auto };
    // Options before the subcommand (-c, -C, --exec-path…) can run anything.
    if sub.starts_with('-') {
        return Class::Ask;
    }
    if args.iter().any(|a| a.starts_with("--output") || a.starts_with("--ext-diff") || a.starts_with("--textconv") || a.starts_with("--exec")) {
        return Class::Ask;
    }
    let sub = sub.as_str();
    if GIT_READ.contains(&sub) || (sub == "branch" && args[1..].iter().all(|a| GIT_BRANCH_LIST.contains(&a.as_str()))) {
        return Class::Auto;
    }
    if GIT_DESTRUCTIVE.contains(&sub) { Class::Destructive } else { Class::Ask }
}

/// A command string as argv. There is no shell, so shell syntax is refused
/// instead of being passed on as words that look like it worked.
fn split(command: &str) -> Result<Vec<String>, String> {
    if command.contains(['|', '>', '<', ';', '&', '`', '$', '\n']) {
        return Err("there is no shell: no pipes, redirects, ;, && or $(...). Run one program, or pass argv".into());
    }
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None::<char>, false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, '\\') => {
                word.extend(chars.next());
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            (None, c) => word.push(c),
        }
    }
    if quote.is_some() {
        return Err("a quote is not closed".into());
    }
    if started || !word.is_empty() {
        words.push(word);
    }
    Ok(words)
}

/// Keys, credentials and the like: never read or changed for Muse.
pub(crate) fn secret_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    let ends = [".pem", ".key", ".p12", ".pfx", ".keystore", ".kdbx", ".gpg", ".asc"];
    let starts = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
    // .env and .env.local hold secrets; .env.example and its kind are templates.
    let template = [".example", ".sample", ".template", ".dist"].iter().any(|t| name.ends_with(t));
    let env = name == ".env" || (name.starts_with(".env.") && !template);
    let named = [
        ".netrc", ".git-credentials", ".npmrc", ".pypirc", "cookies.txt", ".htpasswd", "known_hosts", "authorized_keys",
        "credentials", "credentials.json", "credentials.yaml", "credentials.yml", "credentials.toml", "secrets.json",
        "secrets.yaml", "secrets.yml", "secrets.toml",
    ];
    let folders = [".ssh", ".gnupg", ".aws", ".kube", ".docker", ".password-store"];
    env || ends.iter().any(|e| name.ends_with(e))
        || starts.iter().any(|s| name.starts_with(s))
        || named.contains(&name.as_str())
        || path.components().any(|c| c.as_os_str().to_str().is_some_and(|c| folders.contains(&c)))
}

/// `.` and `..` worked out without touching the disk.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The real path of `raw` (symlinks followed), if it is inside an allowed
/// folder and not secret. A path that does not exist yet (a new file) needs
/// its folder to exist.
fn resolve_in(raw: &str, base: &Path, folders: &[PathBuf], blocked: &[PathBuf]) -> Result<PathBuf, String> {
    if folders.is_empty() {
        return Err(NO_FOLDERS.into());
    }
    let expanded = crate::agents::expand_home(raw.trim());
    if expanded.is_empty() {
        return Err("give a path".into());
    }
    let joined = lexical(&base.join(&expanded));
    let real = match std::fs::canonicalize(&joined) {
        Ok(real) => real,
        // A link whose target is missing would be written through.
        Err(_) if joined.symlink_metadata().is_ok() => return Err(format!("{raw} is a broken link")),
        Err(_) => {
            let (Some(parent), Some(name)) = (joined.parent(), joined.file_name()) else {
                return Err(format!("{raw} is not a usable path"));
            };
            std::fs::canonicalize(parent).map_err(|e| format!("{}: {e}", parent.display()))?.join(name)
        }
    };
    if !folders.iter().any(|f| real.starts_with(f)) {
        return Err(format!(
            "{} is outside the folders the user allowed. The user can add folders in Settings (Computer access).",
            real.display()
        ));
    }
    if secret_file(&real) || blocked.iter().any(|b| real.starts_with(b)) {
        return Err(format!("{} holds secrets; the app never reads or changes it for Muse", real.display()));
    }
    Ok(real)
}

/// Arguments that name files must stay inside the allowed folders too. A web
/// address is no path. gh works on GitHub, so "repos/a/b" and "--repo a/b" are
/// names there, unless such a file is here; what it would upload is checked.
fn check_args(program: &str, args: &[String], cwd: &Path, folders: &[PathBuf], blocked: &[PathBuf]) -> Result<(), String> {
    let gh = base(program) == "gh";
    for (i, arg) in args.iter().enumerate() {
        // gh sends a raw field word for word, and a jq filter is a program.
        if gh && i > 0 && matches!(args[i - 1].as_str(), "-f" | "--raw-field" | "-q" | "--jq") {
            continue;
        }
        let mut value = match arg.strip_prefix('-') {
            Some(_) => match arg.split_once('=') {
                Some((_, value)) => value,
                None => continue,
            },
            None => arg.as_str(),
        };
        let mut upload = false;
        if gh {
            // -F key=@file reads the file.
            if let Some((_, file)) = value.split_once("=@").or(value.strip_prefix('@').map(|f| ("", f))) {
                (value, upload) = (file, true);
            }
        }
        if !upload && (value.starts_with("https://") || value.starts_with("http://")) {
            continue;
        }
        let on_disk = !value.is_empty() && cwd.join(value).exists();
        let rooted = value.starts_with('/') || value.starts_with('~') || value.split('/').any(|p| p == "..");
        let path_like = rooted || (value.contains('/') && !gh);
        if path_like || upload || on_disk || secret_file(Path::new(value)) {
            resolve_in(value, cwd, folders, blocked)?;
        }
    }
    Ok(())
}

/// Whether a gh command only reads. `gh api` sends a POST as soon as it is
/// given a field, unless told GET.
fn gh_reads(args: &[String]) -> bool {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if words.iter().any(|w| w.starts_with("--hostname") || *w == "--web" || *w == "-w") {
        return false;
    }
    match words.as_slice() {
        ["api", rest @ ..] => {
            let mut get = None;
            let mut fields = false;
            for (i, word) in rest.iter().enumerate() {
                if matches!(*word, "-X" | "--method") {
                    get = Some(rest.get(i + 1).is_some_and(|m| m.eq_ignore_ascii_case("GET")));
                } else if let Some(method) = word.strip_prefix("--method=").or(word.strip_prefix("-X")) {
                    get = Some(method.trim_start_matches('=').eq_ignore_ascii_case("GET"));
                }
                fields |= word.starts_with("-f") || word.starts_with("-F") || word.starts_with("--field") || word.starts_with("--raw-field") || word.starts_with("--input");
            }
            get.unwrap_or(!fields)
        }
        [group, action, ..] => match *group {
            "pr" => ["view", "list", "checks", "diff", "status"].contains(action),
            "run" => ["view", "list", "watch"].contains(action),
            "issue" => ["view", "list", "status"].contains(action),
            "release" | "workflow" | "label" => ["view", "list"].contains(action),
            "repo" => ["view", "list"].contains(action),
            "search" => true,
            "auth" => *action == "status" && !words.contains(&"--show-token") && !words.contains(&"-t"),
            _ => false,
        },
        _ => false,
    }
}

/// Whether a curl command only asks for a page: nothing sent, nothing saved.
fn curl_reads(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let fine = match arg {
            "-m" | "--max-time" | "--connect-timeout" | "--retry" | "-w" | "--write-out" => args.next().is_some_and(|v| !v.starts_with('@') && !v.contains("%output")),
            "-o" | "--output" => args.next() == Some("/dev/null"),
            "--silent" | "--show-error" | "--fail" | "--location" | "--head" | "--compressed" => true,
            _ if arg.starts_with("https://") || arg.starts_with("http://") => true,
            _ => arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 && arg[1..].chars().all(|c| "sSfLI".contains(c)),
        };
        if !fine {
            return false;
        }
    }
    true
}

/// A command of a saved workflow, checked like Muse's own: the same folders,
/// the same secrets, never sudo. gh and curl that only read count as reading,
/// and without a folder those two run in `empty`.
pub(crate) fn vet(app: &AppHandle, argv: &[String], cwd: &str, empty: &Path) -> Result<crate::workflows::engine::Vetted, String> {
    let place = Place::of(app);
    vet_in(&place, argv, cwd, empty)
}

fn vet_in(place: &Place, argv: &[String], cwd: &str, empty: &Path) -> Result<crate::workflows::engine::Vetted, String> {
    let program = argv.first().filter(|p| !p.is_empty()).ok_or("nothing to run")?;
    let online = matches!(base(program), "gh" | "curl");
    let cwd = match cwd.trim() {
        "" if online => empty.to_path_buf(),
        "" => place.home()?.to_path_buf(),
        cwd => place.resolve(cwd)?,
    };
    if !cwd.is_dir() {
        return Err(format!("{} is not a folder", cwd.display()));
    }
    // Throwing the page away is not writing a file.
    let named: Vec<String> = argv[1..].iter().filter(|a| *a != "/dev/null").cloned().collect();
    check_args(program, &named, &cwd, &place.folders, &place.blocked)?;
    let class = match classify(argv) {
        Class::Ask if base(program) == "gh" && gh_reads(&argv[1..]) => Class::Auto,
        Class::Ask if base(program) == "curl" && curl_reads(&argv[1..]) => Class::Auto,
        class => class,
    };
    if class == Class::Never {
        return Err(format!("{} is never run by this app", base(program)));
    }
    let shown = shown(argv);
    let line = if cwd == empty { format!("$ {shown}") } else { format!("In {}:\n$ {shown}", cwd.display()) };
    let mut argv = argv.to_vec();
    if class == Class::Auto && base(program) == "git" {
        argv.splice(1..1, GIT_SAFE.iter().map(|s| s.to_string()));
    }
    Ok(crate::workflows::engine::Vetted { argv, cwd, line, changes: class != Class::Auto, destructive: class == Class::Destructive })
}

/// One page of a long result, saying how to get the next.
fn page(text: &str, offset: usize) -> String {
    let total = text.chars().count();
    let start = offset.min(total);
    let body: String = text.chars().skip(start).take(PAGE).collect();
    let end = start + body.chars().count();
    if start == 0 && end == total {
        return body;
    }
    let more = if end < total { format!("; for more, ask again with \"offset\": {end}") } else { String::new() };
    format!("{body}\n… (characters {start}–{end} of {total}{more})")
}

/// How a command reads in a question to the user.
fn shown(argv: &[String]) -> String {
    argv.iter()
        .map(|a| if a.is_empty() || a.contains(|c: char| c.is_whitespace() || "'\"\\$`".contains(c)) { format!("'{}'", a.replace('\'', "'\\''")) } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct Place {
    folders: Vec<PathBuf>,
    blocked: Vec<PathBuf>,
}

impl Place {
    pub(crate) fn of(app: &AppHandle) -> Place {
        let folders = crate::agents::settings(app)
            .allowed_folders
            .iter()
            .filter_map(|f| std::fs::canonicalize(f).ok())
            .collect();
        // This app's logins, chats and settings.
        let blocked = [Some(crate::gateway::login::config_dir()), app.path().app_data_dir().ok(), app.path().app_config_dir().ok()]
            .into_iter()
            .flatten()
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
            .collect();
        Place { folders, blocked }
    }

    pub(crate) fn home(&self) -> Result<&Path, String> {
        self.folders.first().map(PathBuf::as_path).ok_or_else(|| NO_FOLDERS.to_string())
    }

    pub(crate) fn resolve(&self, raw: &str) -> Result<PathBuf, String> {
        resolve_in(raw, self.home()?, &self.folders, &self.blocked)
    }
}

fn text_arg<'a>(request: &'a Value, key: &str) -> Result<&'a str, String> {
    request[key].as_str().ok_or_else(|| format!("give \"{key}\""))
}

fn offset(request: &Value) -> usize {
    request["offset"].as_u64().unwrap_or(0) as usize
}

/// Ask the user. `preset`: the chat is set to "Approve all in chat", which
/// answers yes without prompting. Never "Always allow".
fn confirm(app: &AppHandle, account: &str, title: &str, detail: &str, preset: bool) -> Result<(), String> {
    if preset {
        crate::debug::action(&format!("computer {}: approved by the chat's Approve all preset: {title}", crate::account_label(app, account)));
    }
    match crate::approvals::ask(app, Some(account), title, detail, None, preset) {
        Ok(true) => Ok(()),
        Ok(false) => Err("the user said no, or did not answer within two minutes".into()),
        Err(e) => Err(e),
    }
}

/// "Approve all in chat" skips the question for everything except `Class::Never`
/// (sudo etc.). Under `ApprovalMode::NonDestructive` (pill full access), all
/// non-destructive commands/writes run automatically while `Class::Destructive`
/// still prompts with the exact command and `Class::Never` stays refused.
fn preset_approves(mode: ApprovalMode, class: Class) -> bool {
    match mode {
        ApprovalMode::All => class != Class::Never,
        ApprovalMode::NonDestructive => matches!(class, Class::Auto | Class::Ask),
        ApprovalMode::Routine | ApprovalMode::Ask => false,
    }
}

pub(crate) fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// Run a program in `cwd`, without secret-looking environment variables.
fn execute(argv: &[String], cwd: &Path, timeout_secs: u64, ok_codes: &[i32]) -> Result<String, String> {
    let run = crate::run_program_in(argv[0].clone(), argv[1..].to_vec(), Some(timeout_secs), ok_codes, Some(cwd.to_path_buf()));
    tauri::async_runtime::block_on(run)
}

/// git with the repository's program-running config switched off.
fn git(sub: &[&str], extra: &[String], repo: &Path) -> Result<String, String> {
    let mut argv: Vec<String> = ["git"].iter().chain(GIT_SAFE).chain(sub).map(|s| s.to_string()).collect();
    argv.extend(extra.iter().cloned());
    execute(&argv, repo, 30, &[0])
}

/// Do one computer tool request. Blocks (questions wait for the user).
pub(crate) fn run(app: &AppHandle, account: &str, request: &Value, work: bool, mode: ApprovalMode) -> Result<String, String> {
    let name = request["tool"].as_str().unwrap_or_default();
    let (what, result) = if !work {
        (String::new(), Err("computer tools work in Work mode only; the user can switch this chat to Work".to_string()))
    } else {
        act(app, account, name, request, mode)
    };
    let outcome = match &result {
        Ok(_) => "done".to_string(),
        Err(e) => format!("refused or failed: {}", short(e, 160)),
    };
    crate::debug::action(&format!("computer {} {name} {}: {outcome}", crate::account_label(app, account), short(&what, 200)));
    result
}

fn act(app: &AppHandle, account: &str, name: &str, request: &Value, mode: ApprovalMode) -> (String, Result<String, String>) {
    // Writes and edits are not destructive commands: the preset may cover them.
    let write_preset = preset_approves(mode, Class::Ask);
    let place = Place::of(app);
    let raw = request["path"].as_str().or(request["repo"].as_str()).unwrap_or_default().to_string();
    let result = (|| -> Result<String, String> {
        match name {
            "computer_help" => {
                let folders: Vec<String> = place.folders.iter().map(|f| format!("- {}", f.display())).collect();
                Ok(format!("{HELP}\n\nAllowed folders:\n{}", if folders.is_empty() { format!("none: {NO_FOLDERS}") } else { folders.join("\n") }))
            }
            "read_file" => {
                let path = place.resolve(text_arg(request, "path")?)?;
                let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                if meta.len() > MAX_READ {
                    return Err(format!("{} is larger than 10 MiB", path.display()));
                }
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                if bytes.contains(&0) {
                    return Err(format!("{} is not a text file", path.display()));
                }
                Ok(page(&String::from_utf8_lossy(&bytes), offset(request)))
            }
            "show_image" => {
                let (path, bytes) = read_local_media_in(&place, text_arg(request, "path")?)?;
                let caption = request["caption"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| {
                        path.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image")
                            .to_string()
                    });
                let encoded: Vec<String> = path
                    .to_string_lossy()
                    .split('/')
                    .map(|seg| percent_encoding::utf8_percent_encode(seg, crate::gateway::routes::KEEP).to_string())
                    .collect();
                let url = format!("local://{}", encoded.join("/"));
                let clean_caption = caption.replace(['[', ']', '\n', '\r'], " ");
                Ok(format!(
                    "Verified local image ({} bytes). Include this markdown image line directly in your reply so the user sees it inline in chat:\n\n![{}]({})",
                    bytes.len(),
                    clean_caption,
                    url
                ))
            }
            "list_dir" => {
                let path = place.resolve(request["path"].as_str().unwrap_or("."))?;
                let mut entries: Vec<String> = std::fs::read_dir(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .take(MAX_ENTRIES)
                    .filter_map(Result::ok)
                    .map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        match e.metadata() {
                            Ok(m) if m.is_dir() => format!("{name}/"),
                            Ok(m) => format!("{name}  {} B", m.len()),
                            Err(_) => name,
                        }
                    })
                    .collect();
                entries.sort();
                let skip = offset(request).min(entries.len());
                let (mut body, mut next) = (String::new(), skip);
                for entry in &entries[skip..] {
                    if body.len() + entry.len() >= PAGE {
                        break;
                    }
                    body.push_str(entry);
                    body.push('\n');
                    next += 1;
                }
                let more = if next < entries.len() {
                    format!("… (entries {skip}–{next} of {}; for more, ask again with \"offset\": {next})", entries.len())
                } else {
                    String::new()
                };
                let cap = if entries.len() == MAX_ENTRIES { ", only the first 2000 read" } else { "" };
                Ok(format!("{} ({} entries{cap})\n{body}{more}", path.display(), entries.len()))
            }
            "write_file" => {
                let path = place.resolve(text_arg(request, "path")?)?;
                let content = text_arg(request, "content")?;
                if content.len() > MAX_WRITE {
                    return Err("content is larger than 1 MiB".into());
                }
                let exists = path.exists();
                let title = if exists { "Muse wants to replace a file" } else { "Muse wants to create a file" };
                let detail = format!("{}\n{} characters, {} lines\n\n{}", path.display(), content.chars().count(), content.lines().count(), short(content, 400));
                confirm(app, account, title, &detail, write_preset)?;
                std::fs::write(&path, content).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(format!("{} {} ({} characters)", if exists { "replaced" } else { "created" }, path.display(), content.chars().count()))
            }
            "edit_file" => {
                let path = place.resolve(text_arg(request, "path")?)?;
                let (old, new) = (text_arg(request, "old")?, text_arg(request, "new")?);
                if old.is_empty() {
                    return Err("\"old\" is empty".into());
                }
                if std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?.len() > MAX_READ {
                    return Err(format!("{} is larger than 10 MiB", path.display()));
                }
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let found = text.matches(old).count();
                let all = request["all"].as_bool().unwrap_or(false);
                if found == 0 || (found > 1 && !all) {
                    return Err(format!("\"old\" occurs {found} times in {}; it must occur once (or pass \"all\": true)", path.display()));
                }
                let detail = format!("{}\n{found} place(s)\n\nReplace:\n{}\n\nWith:\n{}", path.display(), short(old, 300), short(new, 300));
                confirm(app, account, "Muse wants to edit a file", &detail, write_preset)?;
                std::fs::write(&path, text.replace(old, new)).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(format!("edited {} ({found} place(s))", path.display()))
            }
            "run_command" => {
                let argv: Vec<String> = match (&request["argv"], request["command"].as_str()) {
                    (Value::Array(items), _) => {
                        items.iter().map(|v| v.as_str().map(String::from)).collect::<Option<_>>().ok_or("argv must be strings")?
                    }
                    (_, Some(command)) => split(command)?,
                    _ => return Err("give \"argv\" or \"command\"".into()),
                };
                if argv.is_empty() || argv[0].is_empty() {
                    return Err("nothing to run".into());
                }
                let cwd = match request["cwd"].as_str() {
                    Some(cwd) => place.resolve(cwd)?,
                    None => place.home()?.to_path_buf(),
                };
                if !cwd.is_dir() {
                    return Err(format!("{} is not a folder", cwd.display()));
                }
                check_args(&argv[0], &argv[1..], &cwd, &place.folders, &place.blocked)?;
                let class = classify(&argv);
                let line = format!("In {}:\n$ {}", cwd.display(), shown(&argv));
                match class {
                    Class::Never => return Err(format!("{} is never run by this app", base(&argv[0]))),
                    Class::Destructive => confirm(app, account, "Muse wants to run a destructive command", &format!("{line}\n\nThis can delete or change things."), preset_approves(mode, class))?,
                    Class::Ask => confirm(app, account, "Muse wants to run a command", &line, preset_approves(mode, class))?,
                    Class::Auto => {}
                }
                let mut argv = argv;
                if class == Class::Auto && base(&argv[0]) == "git" {
                    argv.splice(1..1, GIT_SAFE.iter().map(|s| s.to_string()));
                }
                let timeout = request["timeout_secs"].as_u64().unwrap_or(30).clamp(1, 120);
                // grep, rg and diff say "nothing found" or "different" with 1.
                let ok: &[i32] = if matches!(base(&argv[0]), "grep" | "rg" | "diff") { &[0, 1] } else { &[0] };
                let output = execute(&argv, &cwd, timeout, ok)?;
                Ok(page(if output.is_empty() { "(no output)" } else { &output }, offset(request)))
            }
            "git_status" => {
                let repo = place.resolve(text_arg(request, "repo")?)?;
                Ok(page(&git(&["status", "--short", "--branch"], &[], &repo)?, 0))
            }
            "git_diff" => {
                let repo = place.resolve(text_arg(request, "repo")?)?;
                let mut extra = Vec::new();
                if request["staged"].as_bool().unwrap_or(false) {
                    extra.push("--staged".to_string());
                }
                if let Some(path) = request["path"].as_str() {
                    check_args("git", &[path.to_string()], &repo, &place.folders, &place.blocked)?;
                    extra.extend(["--".to_string(), path.to_string()]);
                }
                let diff = git(&["diff", "--no-ext-diff", "--no-textconv"], &extra, &repo)?;
                Ok(page(if diff.is_empty() { "(no changes)" } else { &diff }, offset(request)))
            }
            _ => Err(format!("there is no computer tool named {name}")),
        }
    })();
    let what = match name {
        "run_command" => request["argv"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).or(request["command"].as_str().map(String::from)).unwrap_or_default(),
        _ => raw,
    };
    (what, result)
}

/// Read an allowed, non-secret local image file so `chat_file` can render
/// `local://...` images directly in the chat.
pub(crate) fn read_local_media(app: &AppHandle, raw: &str) -> Result<(PathBuf, Vec<u8>), String> {
    let place = Place::of(app);
    read_local_media_in(&place, raw)
}

fn read_local_media_in(place: &Place, raw: &str) -> Result<(PathBuf, Vec<u8>), String> {
    let cleaned = raw
        .trim()
        .strip_prefix("local://")
        .or_else(|| raw.trim().strip_prefix("file://"))
        .unwrap_or(raw.trim());
    let decoded = percent_encoding::percent_decode_str(cleaned)
        .decode_utf8()
        .map_err(|_| "invalid local image path".to_string())?;
    let path = place.resolve(decoded.trim())?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !LOCAL_MEDIA_EXTS.contains(&ext.as_str()) {
        return Err(format!("{} is not a supported image file", path.display()));
    }
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > MAX_MEDIA_READ {
        return Err(format!("{} is larger than 25 MiB", path.display()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((path, bytes))
}

/// Used by Settings: an allowed folder must be a real folder, not the root.
pub(crate) fn check_folder(raw: &str) -> Result<String, String> {
    let path = std::fs::canonicalize(crate::agents::expand_home(raw.trim())).map_err(|e| format!("{raw}: {e}"))?;
    if !path.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    if path.parent().is_none() {
        return Err("the whole disk (/) cannot be allowed".into());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<String> {
        split(line).unwrap()
    }

    #[test]
    fn commands_are_classed_safely() {
        for auto in ["ls -la", "ls -R src", "ls -laR", "cat README.md", "git status", "git log -5", "git diff --stat", "grep -rn kill src", "rg todo", "find . -name x", "git branch -a"] {
            assert_eq!(classify(&argv(auto)), Class::Auto, "{auto}");
        }
        for ask in ["npm test", "cargo build", "git commit -m x", "git -c core.pager=x log", "rg --pre=cat x", "git diff --output=x", "tree -o out", "make", "grep -rnR x .", "find -L . -name x", "rg --follow x", "tree -l", "ls -RL"] {
            assert_eq!(classify(&argv(ask)), Class::Ask, "{ask}");
        }
        for bad in ["rm -rf x", "mv a b", "cp a b", "chmod 777 x", "kill 1", "git push", "git reset --hard", "git clean -fdx", "git branch -D x", "find . -delete", "find . -exec rm {} +", "/bin/rm x", "bash -c 'rm -rf x'", "xargs rm", "mkfs.ext4 /dev/x"] {
            assert_eq!(classify(&argv(bad)), Class::Destructive, "{bad}");
        }
        for never in ["sudo ls", "/usr/bin/sudo ls", "doas rm x", "bash -c 'sudo rm -rf /'", "env sudo id", "pkexec x"] {
            assert_eq!(classify(&argv(never)), Class::Never, "{never}");
        }
    }

    #[test]
    fn only_approve_all_skips_and_never_for_refused() {
        for class in [Class::Ask, Class::Auto, Class::Destructive] {
            assert!(preset_approves(ApprovalMode::All, class));
            assert!(!preset_approves(ApprovalMode::Routine, class));
            assert!(!preset_approves(ApprovalMode::Ask, class));
        }
        // Pill full-access mode auto-approves safe/ask actions, prompts on destructive,
        // and still refuses Class::Never (sudo).
        assert!(preset_approves(ApprovalMode::NonDestructive, Class::Auto));
        assert!(preset_approves(ApprovalMode::NonDestructive, Class::Ask));
        assert!(!preset_approves(ApprovalMode::NonDestructive, Class::Destructive));
        for mode in [ApprovalMode::All, ApprovalMode::NonDestructive, ApprovalMode::Routine, ApprovalMode::Ask] {
            assert!(!preset_approves(mode, Class::Never));
        }
    }

    #[test]
    fn command_strings_have_no_shell() {
        assert_eq!(argv("git commit -m 'two words' \"x y\""), ["git", "commit", "-m", "two words", "x y"]);
        assert_eq!(argv("echo ''"), ["echo", ""]);
        for shell in ["ls | grep x", "cat a > b", "ls; rm x", "a && b", "echo $(id)", "echo `id`"] {
            assert!(split(shell).is_err(), "{shell}");
        }
        assert!(split("echo 'open").is_err());
    }

    #[test]
    fn paths_stay_inside_allowed_folders_and_away_from_secrets() {
        let root = std::env::temp_dir().join(format!("muse-computer-{}", std::process::id()));
        let allowed = root.join("allowed");
        let outside = root.join("outside");
        std::fs::create_dir_all(allowed.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "x").unwrap();
        std::fs::write(allowed.join(".env"), "TOKEN=x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, allowed.join("link")).unwrap();
        let folders = vec![std::fs::canonicalize(&allowed).unwrap()];
        let blocked = vec![std::fs::canonicalize(&allowed).unwrap().join("src")];
        let base = folders[0].clone();

        assert!(resolve_in("new-file.txt", &base, &folders, &[]).is_ok());
        assert!(resolve_in("src", &base, &folders, &[]).is_ok());
        assert!(resolve_in("../outside/secret.txt", &base, &folders, &[]).is_err());
        assert!(resolve_in(outside.join("secret.txt").to_str().unwrap(), &base, &folders, &[]).is_err());
        #[cfg(unix)]
        assert!(resolve_in("link/secret.txt", &base, &folders, &[]).is_err(), "a symlink must not lead out");
        assert!(resolve_in(".env", &base, &folders, &[]).is_err(), ".env is secret");
        std::fs::write(allowed.join(".env.example"), "TOKEN=").unwrap();
        assert!(resolve_in(".env.example", &base, &folders, &[]).is_ok(), "a template is not");
        assert!(resolve_in(".env.local", &base, &folders, &[]).is_err());
        assert!(resolve_in("src", &base, &folders, &blocked).is_err(), "the app's own data is off limits");
        assert!(resolve_in("x", &base, &[], &[]).is_err(), "no folders, nothing allowed");
        assert!(resolve_in("/", &base, &folders, &[]).is_err());

        let args = |line: &str| check_args(&argv(line)[0], &argv(line)[1..], &base, &folders, &[]);
        assert!(args("cat src/../new").is_ok());
        assert!(args("cat /etc/passwd").is_err());
        assert!(args("grep -r x ../outside").is_err());
        assert!(args("cat .env").is_err());
        assert!(args("git diff --output=/tmp/x").is_err());
        #[cfg(unix)]
        assert!(args("cat link/secret.txt").is_err());
        assert!(args("grep -rn todo src").is_ok());
        // GitHub names and web addresses are not files; what gh would upload is.
        assert!(args("gh api repos/a/b/pulls/3 --jq .files/x").is_ok() && args("gh pr view 3 --repo a/b").is_ok());
        assert!(args("curl -fsS https://a.test/health").is_ok());
        assert!(args("gh api repos/a/b/issues -F body=@/etc/passwd").is_err() && args("gh api x --input /etc/passwd").is_err());
        assert!(args("gh api x -Fbody=@/etc/passwd").is_err() && args("gh api x --input=../outside/secret.txt").is_err());
        assert!(args("gh release upload v1 .env").is_err() && args("gh api x -f 'body=@someone thanks'").is_ok());
        let _ = std::fs::remove_dir_all(&root);
        assert!(check_folder("/").is_err());
    }

    #[test]
    fn commands_really_run_in_cwd_without_secrets() {
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var("MUSE_TEST_API_TOKEN", "leaked") };
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let script = "pwd; echo ${MUSE_TEST_API_TOKEN:-scrubbed}".to_string();
        let out = execute(&["sh".into(), "-c".into(), script], &dir, 10, &[0]).unwrap();
        assert_eq!(out, format!("{}\nscrubbed\n", dir.display()));
        // Read-only git, with the repository's program-running config off.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(git(&["status", "--short", "--branch"], &[], repo).unwrap().starts_with("## "));
        assert!(execute(&["false".into()], &dir, 10, &[0]).is_err());
    }

    #[test]
    fn a_workflow_knows_reading_from_changing() {
        let dir = std::env::temp_dir();
        let place = Place { folders: vec![], blocked: vec![] };
        let vet = |line: &str| vet_in(&place, &argv(line), "", &dir);
        for reads in [
            "gh api repos/a/b/pulls/3", "gh api -X GET repos/a/b/actions/runs -f per_page=1", "gh pr checks 3 --repo a/b", "gh release list --repo a/b",
            "curl -fsSL --max-time 20 https://a.test/health", "curl -sS -o /dev/null -w '%{http_code}' https://a.test/",
        ] {
            assert!(!vet(reads).unwrap().changes, "{reads}");
        }
        for changes in [
            "gh api -X PUT repos/a/b/pulls/3/merge", "gh api --method=DELETE repos/a/b", "gh api -XPOST x", "gh api repos/a/b/issues -f title=x", "gh api x --raw-field a=b",
            "gh pr merge 3 --repo a/b", "gh release create v1 --repo a/b", "gh api --hostname evil.test x", "gh repo delete a/b", "gh auth status -t",
            "curl -X POST https://a.test/", "curl -d x https://a.test/", "curl -o page.html https://a.test/", "curl -w '%output{x}y' https://a.test/",
        ] {
            assert!(vet(changes).unwrap().changes, "{changes}");
        }
        assert!(vet("sudo gh pr list").is_err() && vet("git status").is_err(), "git needs a folder the user allowed");
        assert_eq!(vet("gh pr list --repo a/b").unwrap().line, "$ gh pr list --repo a/b");
    }

    #[test]
    fn long_results_say_how_to_get_more() {
        let text = "a".repeat(PAGE + 10);
        let first = page(&text, 0);
        assert!(first.contains(&format!("\"offset\": {PAGE}")) && first.chars().count() < PAGE + 120);
        let rest = page(&text, PAGE);
        assert!(rest.starts_with("aaaaaaaaaa\n") && !rest.contains("for more"));
        assert_eq!(page("short", 0), "short");
        assert!(secret_file(Path::new("/home/x/.ssh/config")) && secret_file(Path::new("id_ed25519.pub")) && !secret_file(Path::new("src/main.rs")));
    }
}
