// Borrowing a muse.ai login that already exists on this computer: the
// account's own website view in this app, or a Firefox-family browser (their
// cookie values are stored unencrypted). Only muse.ai cookies are read, and
// they are kept in ~/.config/muse-client with mode 600.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::error::{Error, Kind, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    domain: String,
    name: String,
    value: String,
    /// Seconds since 1970; 0 for a session cookie.
    expires: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Source {
    /// "app" or the path of a cookies.sqlite.
    pub id: String,
    pub label: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(data) = std::env::var_os("APPDATA") {
            return PathBuf::from(data).join("muse-client");
        }
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
        .join("muse-client")
}

fn ours(domain: &str) -> bool {
    domain == "muse.ai" || domain == ".muse.ai"
}

fn usable(mut jar: Vec<Cookie>) -> Option<Vec<Cookie>> {
    let at = now();
    jar.retain(|c| ours(&c.domain) && (c.expires == 0 || c.expires > at));
    jar.iter().any(|c| c.name == "hatch_sess" && !c.value.is_empty()).then_some(jar)
}

/// A login from the cookies a webview holds: (domain, name, value).
pub fn from_webview<'a>(cookies: impl Iterator<Item = (&'a str, &'a str, &'a str)>) -> Option<Vec<Cookie>> {
    usable(
        cookies
            .map(|(domain, name, value)| Cookie {
                domain: domain.to_ascii_lowercase(),
                name: name.to_string(),
                value: value.to_string(),
                expires: 0,
            })
            .collect(),
    )
}

/// The Netscape cookie-jar format, which WebKitGTK also uses.
fn parse_jar(text: &str) -> Vec<Cookie> {
    text.lines()
        .filter_map(|line| {
            // HttpOnly cookies, hatch_sess among them, carry this prefix.
            let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
            if line.starts_with('#') {
                return None;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            (cols.len() >= 7).then(|| Cookie {
                domain: cols[0].to_ascii_lowercase(),
                expires: cols[4].parse().unwrap_or(0),
                name: cols[5].to_string(),
                value: cols[6].trim_end_matches('\r').to_string(),
            })
        })
        .collect()
}

pub fn header(jar: &[Cookie]) -> String {
    jar.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; ")
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Write a file only this user can read, replacing it in one step.
pub fn write_private(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", &super::conn::request_id()[..8]));
    let temporary = path.with_file_name(name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write = options.open(&temporary).and_then(|mut f| f.write_all(contents.as_ref()));
    if let Err(err) = write {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    if let Err(err) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    Ok(())
}

/// A browser keeps its database locked, so read a copy of it.
fn firefox_cookies(database: &Path) -> std::io::Result<Vec<Cookie>> {
    let scratch = config_dir().join(format!("tmp-{}", super::conn::request_id()));
    private_dir(&scratch)?;
    let read = || -> std::io::Result<Vec<Cookie>> {
        let copy = scratch.join("cookies.sqlite");
        fs::copy(database, &copy)?;
        let log = PathBuf::from(format!("{}-wal", database.display()));
        if log.exists() {
            fs::copy(log, scratch.join("cookies.sqlite-wal"))?;
        }
        let sql = |e: rusqlite::Error| std::io::Error::other(e.to_string());
        let db = rusqlite::Connection::open(&copy).map_err(sql)?;
        // The default container only.
        let mut query = db
            .prepare(
                "SELECT host, name, value, expiry FROM moz_cookies \
                 WHERE host IN ('muse.ai', '.muse.ai') AND originAttributes = ''",
            )
            .map_err(sql)?;
        let rows = query
            .query_map([], |row| {
                let expiry: i64 = row.get(3)?;
                // Current Firefox stores milliseconds, older releases seconds.
                let expiry = if expiry > 100_000_000_000 { expiry / 1000 } else { expiry };
                Ok(Cookie {
                    domain: row.get(0)?,
                    name: row.get(1)?,
                    value: row.get(2)?,
                    expires: expiry.max(0) as u64,
                })
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
    };
    let result = read();
    let _ = fs::remove_dir_all(&scratch);
    result
}

/// Folders that hold browser profiles, with the browser's name.
fn browser_roots() -> Vec<(&'static str, PathBuf)> {
    let home = home();
    let mut roots = Vec::new();
    for (name, relative) in [
        ("Firefox", ".mozilla/firefox"),
        ("Firefox", ".config/mozilla/firefox"),
        ("Firefox", "snap/firefox/common/.mozilla/firefox"),
        ("Firefox", ".var/app/org.mozilla.firefox/.mozilla/firefox"),
        ("Firefox", "Library/Application Support/Firefox/Profiles"),
        ("Firefox", "AppData/Roaming/Mozilla/Firefox/Profiles"),
        ("LibreWolf", ".librewolf"),
        ("LibreWolf", ".config/librewolf/librewolf"),
        ("LibreWolf", ".var/app/io.gitlab.librewolf-community/.librewolf"),
        ("Zen", ".zen"),
        ("Zen", ".config/zen"),
    ] {
        roots.push((name, home.join(relative)));
    }
    roots
}

/// Every login that could be used, the account's own website view first.
pub fn sources(app_jar: &Path) -> Vec<Source> {
    let mut found = Vec::new();
    if read(&Source { id: "app".into(), label: String::new() }, app_jar).is_ok() {
        found.push(Source { id: "app".into(), label: "Login saved in this app".into() });
    }
    for (browser, root) in browser_roots() {
        let Ok(profiles) = fs::read_dir(root) else { continue };
        let mut databases: Vec<PathBuf> = profiles
            .flatten()
            .map(|p| p.path().join("cookies.sqlite"))
            .filter(|p| p.is_file())
            .collect();
        databases.sort();
        for database in databases {
            if firefox_cookies(&database).ok().and_then(usable).is_some() {
                let profile = database
                    .parent()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                found.push(Source {
                    id: database.display().to_string(),
                    label: format!("{browser} ({profile})"),
                });
            }
        }
    }
    found
}

/// The muse.ai cookies of `source`; an error unless they hold a live login.
pub fn read(source: &Source, app_jar: &Path) -> Result<Vec<Cookie>> {
    let missing = || Error::new("sign in", Kind::Auth, "no live muse.ai login there; sign in on muse.ai first");
    let jar = if source.id == "app" {
        parse_jar(&fs::read_to_string(app_jar).map_err(|_| missing())?)
    } else {
        let path = PathBuf::from(&source.id);
        // Only a database that was offered: never an arbitrary file.
        let offered = path.file_name().is_some_and(|n| n == "cookies.sqlite")
            && browser_roots().iter().any(|(_, root)| path.parent().and_then(Path::parent) == Some(root.as_path()));
        if !offered {
            return Err(missing());
        }
        firefox_cookies(&path).map_err(|e| Error::failed("sign in", e))?
    };
    usable(jar).ok_or_else(missing)
}

pub fn save(path: &Path, jar: &[Cookie]) -> Result<()> {
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    for c in jar {
        let wide = if c.domain.starts_with('.') { "TRUE" } else { "FALSE" };
        text.push_str(&format!("{}\t{wide}\t/\tTRUE\t{}\t{}\t{}\n", c.domain, c.expires, c.name, c.value));
    }
    write_private(path, &text).map_err(|e| Error::failed("sign in", e))
}

pub fn load(path: &Path) -> Result<Vec<Cookie>> {
    let text = fs::read_to_string(path)
        .map_err(|_| Error::new("sign in", Kind::Auth, "this Muse is not signed in yet"))?;
    usable(parse_jar(&text))
        .ok_or_else(|| Error::new("sign in", Kind::Auth, "the saved login has expired; sign in again"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JAR: &str = "# Netscape HTTP Cookie File\n\
        #HttpOnly_.muse.ai\tTRUE\t/\tTRUE\t9999999999\thatch_sess\tabc\n\
        muse.ai\tFALSE\t/\tTRUE\t0\ttheme\tdark\n\
        muse.ai\tFALSE\t/\tTRUE\t1000\told\tgone\n\
        .google.com\tTRUE\t/\tTRUE\t9999999999\tSID\tsecret\n";

    #[test]
    fn only_live_muse_cookies_are_taken() {
        let jar = usable(parse_jar(JAR)).unwrap();
        assert_eq!(header(&jar), "hatch_sess=abc; theme=dark");
        assert!(usable(parse_jar("muse.ai\tFALSE\t/\tTRUE\t0\ttheme\tdark\n")).is_none());
    }

    #[test]
    fn saved_logins_are_private_and_reload() {
        let path = std::env::temp_dir().join(format!("muse-test-{}", super::super::conn::request_id())).join("cookies.txt");
        save(&path, &usable(parse_jar(JAR)).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(header(&load(&path).unwrap()), "hatch_sess=abc; theme=dark");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn only_offered_databases_can_be_read() {
        let source = Source { id: "/etc/passwd".into(), label: String::new() };
        assert!(read(&source, Path::new("/nonexistent")).is_err());
    }
}
