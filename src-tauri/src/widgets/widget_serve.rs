// Widget documents, served to the chat's sandbox frames from the app's own
// widget:// scheme.
//
// Why a scheme at all: a srcdoc document inherits the main window's
// Content-Security-Policy, and that policy (tauri.conf.json) allows scripts
// only from 'self' — no inline scripts. So every inline script in a widget
// was blocked, including the frame's own load reporter, and the frame stayed
// a silent blank box. That is what 0.2.7's sandbox fix ran into: the frame
// itself was fixed, but its scripts still never ran.
//
// A document served from widget:// is a real navigation to another origin,
// so it gets the policy in its own response headers instead of inheriting
// the window's, and its scripts run. The frame stays sandboxed
// (allow-scripts only), so it still cannot reach the chat, the app's
// commands, storage or cookies. The window's policy allows framing this
// scheme (frame-src in tauri.conf.json); nothing else changed there.
//
// What is served is only a small loader. The chat hands it the document in
// pieces (src/chat/sandbox.ts) and it writes them as they come, so a page of
// any size draws from the top while the rest is still arriving, and nothing
// is held here. Writing into the document keeps the policy it was served with.
use tauri::http::{Request, Response, StatusCode, header};

/// Writes what the chat sends, and says how long each piece took so the chat
/// can pace itself. Opening the document drops its listeners, so the loader
/// adds its own again before anything of the page's can run. `fired` ensures
/// the loader never re-announces itself after document.close() fires load.
const LOADER: &str = r#"<!doctype html><meta charset="utf-8"><title>Loading</title><script>(function(){var first=true,fired=false;function take(e){var d=e.data;if(e.source!==parent||!d||typeof d.feed!=="string")return;e.stopImmediatePropagation();var t=performance.now();if(first){first=false;document.open();addEventListener("message",take)}document.write(d.feed);if(d.end){removeEventListener("message",take);document.close()}parent.postMessage({fed:performance.now()-t},"*")}addEventListener("message",take);addEventListener("load",function(){if(!first||fired)return;fired=true;parent.postMessage({loader:true},"*")})})()</script>"#;

/// The widget's own content policy, served with the document. Same rules as
/// the sandbox's guarded() meta policy: inline scripts and styles only, no
/// network, no forms, no navigation.
const WIDGET_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'";

/// An HTML file Muse sent is a page, not a widget: scripts run and https
/// assets may load, still in an opaque sandbox with no app access. Without
/// this (the old srcdoc viewer) the window CSP blocked every inline script
/// and JS-rendered pages showed blank white.
const PAGE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline' https:; style-src 'unsafe-inline' https:; img-src data: blob: https:; font-src data: https:; media-src data: blob: https:; connect-src https:; frame-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'";

fn csp(page: bool) -> &'static str {
    if page { PAGE_CSP } else { WIDGET_CSP }
}

/// `/widget` or `/page`: the same loader under the policy of its kind.
pub(crate) fn serve(request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let page = match request.uri().path() {
        "/widget" => false,
        "/page" => true,
        _ => {
            let mut none = Response::new(Vec::new());
            *none.status_mut() = StatusCode::NOT_FOUND;
            return none;
        }
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header("Content-Security-Policy", csp(page))
        .body(LOADER.as_bytes().to_vec())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_documents_may_run_scripts_and_load_https_assets() {
        // Regression: HTML files rendered blank white because the viewer
        // used srcdoc (window CSP, no inline scripts) with sandbox="".
        let page = csp(true);
        assert!(page.contains("script-src 'unsafe-inline' https:"));
        assert!(page.contains("img-src data: blob: https:"));
        assert!(page.contains("frame-src 'none'"));
    }

    #[test]
    fn only_the_two_loaders_are_served() {
        let get = |path: &str| serve(&Request::builder().uri(format!("widget://localhost{path}")).body(Vec::new()).unwrap());
        let policy = |r: &Response<Vec<u8>>| r.headers()["Content-Security-Policy"].to_str().unwrap().to_string();
        assert_eq!(policy(&get("/widget")), WIDGET_CSP);
        assert_eq!(policy(&get("/page")), PAGE_CSP);
        assert_eq!(get("/other").status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn widgets_stay_offline() {
        let widget = csp(false);
        assert!(widget.contains("connect-src 'none'"));
        assert!(!widget.contains("https:"));
    }

    #[test]
    fn loader_announces_once_per_navigation() {
        assert!(LOADER.contains("if(!first||fired)return;fired=true;"));
    }
}
