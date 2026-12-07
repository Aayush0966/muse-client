// The HTTPS half: saved cookies -> assigned VM, access token, gateway token.
use std::time::Duration;

use serde_json::{Value, json};
use wreq_util::Emulation;

use super::error::{Error, Kind, Result};

const SITE: &str = "https://muse.ai";

/// A client that looks like Chrome on the wire; the gateway resets plain TLS.
pub fn client() -> Result<wreq::Client> {
    wreq::Client::builder()
        .emulation(Emulation::Chrome149)
        .redirect(wreq::redirect::Policy::none())
        .build()
        .map_err(|e| Error::failed("connect", e))
}

async fn call(
    client: &wreq::Client,
    name: &str,
    cookies: &str,
    token: Option<&str>,
    body: Option<Option<Value>>,
    timeout: u64,
) -> Result<Value> {
    let url = format!("{SITE}{name}");
    // `body`: None is a GET, Some(None) a POST without a body.
    let mut request = match &body {
        None => client.get(&url),
        Some(_) => client.post(&url),
    };
    request = request
        .timeout(Duration::from_secs(timeout))
        .header("Referer", "https://muse.ai/")
        .header("Origin", SITE)
        // POSTs without these answer 403.
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("Cookie", cookies);
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    if let Some(body) = body {
        request = request.body(body.map(|b| b.to_string()).unwrap_or_default());
    }
    let response = request.send().await.map_err(|e| {
        let kind = if e.is_timeout() { Kind::Timeout } else { Kind::Failed };
        Error::new(name, kind, e.to_string())
    })?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(|e| Error::failed(name, e))?;
    if status != 200 {
        let kind = match status {
            301..=399 | 401 | 403 => Kind::Auth,
            502..=504 => Kind::Unavailable,
            other => Kind::Status(other),
        };
        let detail = if kind == Kind::Auth {
            format!("HTTP {status}; the saved login is no longer accepted")
        } else {
            text
        };
        return Err(Error::new(name, kind, detail));
    }
    serde_json::from_str(&text).map_err(|_| Error::failed(name, format!("not JSON: {text}")))
}

fn field(name: &str, value: &Value, key: &str) -> Result<String> {
    value[key]
        .as_str()
        .map(String::from)
        .ok_or_else(|| Error::failed(name, format!("no {key} in the reply")))
}

/// The user's personal VM.
pub async fn vm_id(client: &wreq::Client, cookies: &str) -> Result<String> {
    let name = "/api/session";
    let info = call(client, name, cookies, None, None, 20).await?;
    info["vm_id"].as_str().map(String::from).ok_or_else(|| {
        Error::new(name, Kind::Unavailable, format!("the Muse computer is unavailable: {info}"))
    })
}

pub async fn access_token(client: &wreq::Client, cookies: &str) -> Result<String> {
    let name = "/api/auth/check";
    field(name, &call(client, name, cookies, None, Some(None), 20).await?, "access_token")
}

pub async fn hatch_token(
    client: &wreq::Client,
    cookies: &str,
    access: &str,
    vm: &str,
) -> Result<String> {
    let name = "/api/hatch/token";
    let body = json!({"vmAddress": format!("wss://{vm}.metaaivm.com/"), "vmName": vm});
    field(name, &call(client, name, cookies, Some(access), Some(Some(body)), 20).await?, "token")
}

/// A short-lived pass for the speech service.
pub async fn dictation_token(client: &wreq::Client, cookies: &str) -> Result<String> {
    let name = "/api/hatch/voice/voyager-token";
    field(name, &call(client, name, cookies, None, Some(None), 20).await?, "token")
}

/// Ask for a sleeping VM to be started. Best effort.
pub async fn wake(client: &wreq::Client, cookies: &str, access: &str, vm: &str) {
    let body = json!({"vm_id": vm, "retry_count": 0});
    let _ = call(client, "/api/hatch/vm/wake", cookies, Some(access), Some(Some(body)), 15).await;
}
