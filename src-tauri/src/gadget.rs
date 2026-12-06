// Opt-in local IPC for the first Muse Gadget proof of concept.
use std::{
    fs::{self, DirBuilder},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    time::Duration,
};
use tauri::{AppHandle, Manager};
use url::Url;

const REQUEST: &[u8] = b"get_active_tab\n";
const PROOF_ORIGIN: &str = "https://example.com";
const ERROR: &[u8] = b"{\"ok\":false,\"error\":\"Select https://example.com in the opted-in Muse Client window first.\"}\n";
#[cfg(test)]
const SUCCESS: &[u8] = b"{\"ok\":true,\"payload\":{\"origin\":\"https://example.com\"}}\n";

fn socket_path() -> io::Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is required"))?;
    let parent = fs::symlink_metadata(&runtime)?;
    if !parent.is_dir() || parent.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "insecure runtime directory",
        ));
    }
    let dir = runtime.join("muse-client-gadget");
    match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != parent.uid() || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "insecure gadget directory",
        ));
    }
    // A per-process socket avoids replacing a live socket from another window.
    Ok(dir.join(format!("browser-{}.sock", std::process::id())))
}

struct SocketCleanup(PathBuf);

impl Drop for SocketCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn proof_allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.origin().ascii_serialization() == PROOF_ORIGIN
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
}

fn handle(mut stream: UnixStream, lookup: impl FnOnce(&[u8]) -> Vec<u8>) -> io::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_millis(350);
    stream.set_write_timeout(Some(Duration::from_millis(350)))?;
    let mut buf = [0; 128];
    let mut n = 0;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if n == buf.len() || remaining.is_zero() {
            return stream.write_all(ERROR);
        }
        stream.set_read_timeout(Some(remaining))?;
        let read = stream.read(&mut buf[n..])?;
        if read == 0 {
            break;
        }
        n += read;
    }
    stream.write_all(&lookup(&buf[..n]))
}

const IANA_PAGE: &str = "https://www.iana.org/help/example-domains";

fn allowed_command(request: &[u8]) -> bool {
    matches!(
        request,
        b"get_active_tab\n"
            | b"read_demo_page\n"
            | b"open_demo_page\n"
            | b"click_demo_link\n"
            | b"scroll_demo_page\n"
    )
}

fn demo_page(url: &Url) -> bool {
    proof_allowed(url) || url.as_str() == IANA_PAGE
}

fn demo_command(wv: &tauri::Webview, request: &[u8]) -> Vec<u8> {
    use serde_json::json;
    let Ok(url) = wv.url() else {
        return ERROR.to_vec();
    };
    // Absolute fail-closed boundary: no signed-in site or arbitrary URL can
    // be read, navigated from, or interacted with through these demo commands.
    if !demo_page(&url) {
        return ERROR.to_vec();
    }
    if request == REQUEST {
        let value = json!({"ok":true,"payload":{"origin":url.origin().ascii_serialization()}});
        return format!("{value}\n").into_bytes();
    }
    if request == b"open_demo_page\n" {
        // Safeguard: Muse never loads a URL into the current tab, which may
        // be the user's chat. Refused; sites open in a new tab via /navigate.
        let reply = json!({"ok":false,"error":"Muse never navigates the current tab"});
        return format!("{reply}\n").into_bytes();
    }
    let operation = match request {
        b"read_demo_page\n" => {
            "return {title:document.title.slice(0,120), text:(document.body?.innerText||'').slice(0,2000)};"
        }
        b"scroll_demo_page\n" => "window.scrollBy(0,300); return {scroll_y:window.scrollY};",
        b"click_demo_link\n" if proof_allowed(&url) => concat!(
            "const a=[...document.links].find(x=>{try{const u=new URL(x.href);",
            "return u.protocol==='https:' && ['iana.org','www.iana.org'].includes(u.hostname) && ",
            "['/domains/example','/help/example-domains'].includes(u.pathname) && !u.search && !u.hash && !u.username && !u.password && !u.port;",
            "}catch{return false;}});",
            "if(!a)return {error:'The public IANA link is not present.'};",
            "a.removeAttribute('target'); a.click(); return {click_dispatched:true};"
        ),
        _ => return ERROR.to_vec(),
    };
    let expected = json!(url.as_str());
    let js = format!(
        "(()=>{{if(location.href!=={expected})return {{error:'Demo page changed.'}};{operation}}})()"
    );
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if wv
        .eval_with_callback(js, move |raw| {
            let _ = tx.try_send(raw);
        })
        .is_err()
    {
        return ERROR.to_vec();
    }
    let Ok(raw) = rx.recv_timeout(Duration::from_secs(2)) else {
        return ERROR.to_vec();
    };
    if raw.len() > 8192 {
        return ERROR.to_vec();
    }
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return ERROR.to_vec();
    };
    if let Some(encoded) = value.as_str() {
        let Ok(v) = serde_json::from_str(encoded) else {
            return ERROR.to_vec();
        };
        value = v;
    }
    if !value.is_object() {
        return ERROR.to_vec();
    }
    let reply = if let Some(err) = value["error"].as_str() {
        json!({"ok":false,"error":err.chars().take(100).collect::<String>()})
    } else {
        json!({"ok":true,"payload":value})
    };
    format!("{reply}\n").into_bytes()
}

pub(crate) fn start(app: AppHandle) -> io::Result<()> {
    let tab_mode = super::tab_session::requested();
    if !tab_mode && std::env::var("MUSE_CLIENT_GADGET").as_deref() != Ok("1") {
        return Ok(());
    }
    let path = socket_path()?;
    // Allow a reused PID to reclaim a stale socket, never an active one.
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket()
            || !matches!(UnixStream::connect(&path), Err(e) if e.kind() == io::ErrorKind::ConnectionRefused)
        {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "gadget socket unavailable",
            ));
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    app.manage(SocketCleanup(path.clone()));
    eprintln!("Muse Gadget proof socket: {}", path.display());

    std::thread::Builder::new()
        .name("muse-gadget".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                let Ok(stream) = incoming else { break };
                if tab_mode {
                    let _ = super::tab_session::handle(&app, stream);
                    continue;
                }
                let _ = handle(stream, |request| {
                    if !allowed_command(request) {
                        return ERROR.to_vec();
                    }
                    let id = app
                        .state::<super::AppState>()
                        .active_id
                        .lock()
                        .ok()
                        .and_then(|s| s.clone())
                        .map(|account| super::pages::shown_tab(&app, &account));
                    let Some(wv) = id
                        .as_deref()
                        .and_then(|id| super::webview_for(&app, id).ok())
                    else {
                        return ERROR.to_vec();
                    };
                    demo_command(&wv, request)
                });
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_public_proof_page_is_exportable() {
        assert!(demo_page(&Url::parse(IANA_PAGE).unwrap()));
        assert!(!demo_page(
            &Url::parse("https://www.iana.org/help/example-domains?private=1").unwrap()
        ));
        assert!(!demo_page(&Url::parse("https://muse.ai/").unwrap()));
        assert!(!allowed_command(b"type_text\n"));
        assert!(!allowed_command(b"open_url\n"));
        assert!(allowed_command(b"click_demo_link\n"));
        assert!(proof_allowed(&Url::parse("https://example.com/").unwrap()));
        for url in [
            "https://example.com/?token=private",
            "https://example.com/#secret",
            "https://example.com/path",
            "https://a:b@example.com/",
            "https://example.com.evil.test/",
            "https://example.com:444/",
            "http://example.com/",
            "file:///home/private",
            "https://muse.ai/",
        ] {
            assert!(!proof_allowed(&Url::parse(url).unwrap()), "{url}");
        }
    }

    #[test]
    fn socket_accepts_only_the_read_only_command() {
        use std::net::Shutdown;
        for (input, allow) in [
            (&b"get_active_tab\n"[..], true),
            (&b"get_active_tab x\n"[..], false),
            (&b"run_command\n"[..], false),
            (&b"get_active_tab\nX"[..], false),
        ] {
            let (mut client, server) = UnixStream::pair().unwrap();
            client.write_all(input).unwrap();
            client.shutdown(Shutdown::Write).unwrap();
            handle(server, |request| {
                if request == REQUEST {
                    SUCCESS.to_vec()
                } else {
                    ERROR.to_vec()
                }
            })
            .unwrap();
            let mut output = vec![];
            client.read_to_end(&mut output).unwrap();
            assert_eq!(output, if allow { SUCCESS } else { ERROR });
        }
    }
}
