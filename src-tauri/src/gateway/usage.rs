// How much of its plan a Muse has used. muse.ai only serves this through a
// "server action" of its website, addressed by an id that changes when the
// site is updated; a changed id is read again from the site's own scripts.
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auth;
use super::error::{Error, Kind, Result};
use super::login;

const SITE: &str = "https://muse.ai";
/// The id at the time of writing.
const ACTION: &str = "406cd44441421b58cea8309747129141947de9f499";
const NAME: &str = "fetchSubscriptionAction";
/// Give up looking for a new id after this many scripts.
const MOST_SCRIPTS: usize = 900;

#[derive(Serialize, Debug, PartialEq)]
pub struct Meter {
    pub label: String,
    /// The website's own wording, such as "12% used".
    pub value: String,
    pub percent: Option<f64>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Usage {
    pub plan: String,
    pub main: Meter,
    /// Usage bought or granted on top of the plan.
    pub extra: Option<Meter>,
    /// When the limit resets, as the website words it.
    pub note: Option<String>,
    pub history: Option<History>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct History {
    today: String,
    /// Only days sampled on this device, in local calendar order.
    daily: BTreeMap<String, f64>,
    month: f64,
}

const MOST_LEDGER_DAYS: usize = 90;

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
struct DayEntry {
    delta: f64,
    last: f64,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
struct Ledger {
    days: HashMap<String, HashMap<String, DayEntry>>,
}

fn record_in(ledger: &mut Ledger, day: &str, account: &str, percent: f64) -> Option<f64> {
    let percent = percent.clamp(0.0, 100.0);
    let today = ledger.days.entry(day.to_string()).or_default();
    let entry = today.entry(account.to_string()).or_insert(DayEntry { delta: 0.0, last: percent });
    if percent > entry.last {
        entry.delta += percent - entry.last;
    }
    entry.last = percent;
    let delta = entry.delta;
    if ledger.days.len() > MOST_LEDGER_DAYS {
        let mut keys: Vec<String> = ledger.days.keys().cloned().collect();
        keys.sort();
        for old in keys.into_iter().take(ledger.days.len() - MOST_LEDGER_DAYS) {
            ledger.days.remove(&old);
        }
    }
    (delta > 0.0).then_some(delta)
}

fn history(ledger: &Ledger, today: &str, account: &str) -> History {
    let daily: BTreeMap<_, _> = ledger.days.iter()
        .filter(|(date, _)| date.starts_with(&today[..8]) && date.as_str() <= today)
        .filter_map(|(date, accounts)| Some((date.clone(), accounts.get(account)?.delta)))
        .collect();
    let month = daily.values().sum();
    History { today: today.to_string(), daily, month }
}

pub fn record_today(account: &str, percent: f64) -> Option<History> {
    // All accounts share one file. Hold the lock only for local I/O.
    static LEDGER: Mutex<()> = Mutex::new(());
    let _guard = LEDGER.lock().ok()?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let path = login::config_dir().join("usage-ledger.json");
    let mut ledger: Ledger = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ledger::default(),
        Err(_) => return None,
    };
    if ledger.days.get(&day).and_then(|row| row.get(account)).is_none_or(|entry| entry.last != percent) {
        record_in(&mut ledger, &day, account, percent);
        login::write_private(&path, serde_json::to_vec(&ledger).ok()?).ok()?;
    }
    Some(history(&ledger, &day, account))
}

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("usage", detail)
}

/// The answer is a stream of "<key>:<json>" lines; one holds the plan.
fn parse(reply: &str) -> Option<Usage> {
    let plan = reply
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.split_once(':')?.1).ok())
        .find_map(|mut v| v.get_mut("subscription").filter(|s| s.is_object()).map(Value::take))?;
    let text = |key: &str| plan[key].as_str().filter(|s| !s.is_empty()).map(String::from);
    let total = plan["topupTotal"].as_f64().filter(|t| *t > 0.0);
    let extra = text("topupRowValueLabel").map(|value| Meter {
        label: text("topupRowLabel").unwrap_or_else(|| "Additional usage".into()),
        value,
        percent: total
            .zip(plan["topupBalance"].as_f64())
            .map(|(total, left)| ((total - left) / total * 100.0).clamp(0.0, 100.0)),
    });
    Some(Usage {
        plan: plan["tier"]["name"].as_str().unwrap_or("Muse").to_string(),
        main: Meter {
            label: text("usageRowLabel").unwrap_or_else(|| "Plan usage".into()),
            value: text("usageRowValueLabel").unwrap_or_default(),
            percent: plan["usage"]["percentUsed"].as_f64().map(|p| p.clamp(0.0, 100.0)),
        },
        extra,
        note: text("statusSubtitle"),
        history: None,
    })
}

/// None when the site no longer knows `action`.
async fn ask(client: &wreq::Client, cookies: &str, action: &str) -> Result<Option<Usage>> {
    let response = client
        .post(format!("{SITE}/"))
        .timeout(Duration::from_secs(20))
        .header("Next-Action", action)
        .header("Accept", "text/x-component")
        .header("Content-Type", "text/plain;charset=UTF-8")
        .header("Origin", SITE)
        .header("Referer", "https://muse.ai/")
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .header("Cookie", cookies)
        .body(r#"[{"includeAgreement":false}]"#)
        .send()
        .await
        .map_err(failed)?;
    match response.status().as_u16() {
        200 => Ok(parse(&response.text().await.map_err(failed)?)),
        404 => Ok(None),
        status @ (301..=399 | 401 | 403) => {
            Err(Error::new("usage", Kind::Auth, format!("HTTP {status}; sign in again")))
        }
        status => Err(Error::new("usage", Kind::Status(status), "muse.ai did not answer")),
    }
}

/// The id the script gives the usage action, if it defines it.
fn action_in(script: &str) -> Option<String> {
    let end = script.find(&format!("\"{NAME}\")"))?;
    let marker = "createServerReference)(\"";
    let start = script[..end].rfind(marker)? + marker.len();
    let id: String = script[start..].chars().take_while(char::is_ascii_hexdigit).collect();
    (id.len() >= 40).then_some(id)
}

/// Script file names mentioned in a page or another script.
fn scripts_in(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("static/immutable/chunks/").filter_map(|(at, marker)| {
        let rest = &text[at + marker.len()..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "_.~-".contains(c)))?;
        rest[..end].ends_with(".js").then_some(&rest[..end])
    })
}

async fn get(client: &wreq::Client, url: String, cookies: Option<&str>) -> Option<String> {
    let mut request = client.get(url).timeout(Duration::from_secs(30));
    if let Some(cookies) = cookies {
        request = request.header("Cookie", cookies);
    }
    request.send().await.ok()?.text().await.ok()
}

/// Walk the site's scripts, page first, until one names the action.
async fn find_action(client: &wreq::Client, cookies: &str) -> Option<String> {
    let page = get(client, format!("{SITE}/"), Some(cookies)).await?;
    let mut seen = HashSet::new();
    let mut queue: VecDeque<String> = scripts_in(&page).map(String::from).filter(|s| seen.insert(s.clone())).collect();
    let mut running = FuturesUnordered::new();
    loop {
        while running.len() < 8 {
            let Some(name) = queue.pop_front() else { break };
            // Scripts are public: no login goes with them.
            running.push(get(client, format!("{SITE}/_next/static/immutable/chunks/{name}"), None));
        }
        let script = running.next().await?.unwrap_or_default();
        if let Some(id) = action_in(&script) {
            return Some(id);
        }
        for name in scripts_in(&script) {
            if seen.len() < MOST_SCRIPTS && seen.insert(name.to_string()) {
                queue.push_back(name.to_string());
            }
        }
    }
}

/// Whether a failed usage ask is worth re-discovering the action id for.
/// The site answers 409 for an action id from an older deploy, and 404 when
/// it no longer knows it: either way the id is stale. A login that stopped
/// working needs the user, not a new id.
fn stale_id(error: &Error) -> bool {
    error.kind != Kind::Auth
}

pub async fn read(cookies: &str) -> Result<Usage> {
    let client = auth::client()?;
    let kept = login::config_dir().join("usage-action");
    let known = std::fs::read_to_string(&kept).unwrap_or_else(|_| ACTION.into());
    match ask(&client, cookies, known.trim()).await {
        Ok(Some(usage)) => return Ok(usage),
        Ok(None) => {}
        Err(error) if stale_id(&error) => {}
        Err(error) => return Err(error),
    }
    let found = find_action(&client, cookies)
        .await
        .ok_or_else(|| failed("muse.ai changed how it reports usage"))?;
    let usage = ask(&client, cookies, &found).await?.ok_or_else(|| failed("muse.ai did not report usage"))?;
    let _ = login::write_private(&kept, &found);
    Ok(usage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_is_read_from_the_reply() {
        let reply = concat!(
            "0:{\"a\":\"$@1\"}\n",
            "1:{\"success\":true,\"subscription\":{\"tier\":{\"name\":\"Muse Free\"},\"usage\":{\"percentUsed\":12},",
            "\"statusSubtitle\":\"Weekly limit resets on Dec 12\",\"usageRowLabel\":\"Free plan\",\"usageRowValueLabel\":\"12% used\",",
            "\"topupTotal\":2000,\"topupBalance\":1500,\"topupRowLabel\":\"Additional tokens\",\"topupRowValueLabel\":\"25% used\"}}\n",
        );
        let usage = parse(reply).unwrap();
        assert_eq!(usage.plan, "Muse Free");
        assert_eq!(usage.main, Meter { label: "Free plan".into(), value: "12% used".into(), percent: Some(12.0) });
        assert_eq!(usage.extra.unwrap().percent, Some(25.0));
        assert!(parse("1:{\"success\":false}").is_none());
    }

    #[test]
    fn a_stale_action_id_is_retried_but_a_dead_login_is_not() {
        let stale = Error::new("usage", Kind::Status(409), "muse.ai did not answer");
        assert!(stale_id(&stale));
        let gone = Error::new("usage", Kind::Status(404), "x");
        assert!(stale_id(&gone));
        let auth = Error::new("usage", Kind::Auth, "HTTP 401; sign in again");
        assert!(!stale_id(&auth));
    }

    #[test]
    fn a_new_action_id_is_found_in_a_script() {
        let script = r#"x=(0,t.createServerReference)("00aa",t.callServer,void 0,t.f,"other");let n=(0,t.createServerReference)("406cd44441421b58cea8309747129141947de9f499",t.callServer,void 0,t.findSourceMapURL,"fetchSubscriptionAction");"#;
        assert_eq!(action_in(script).as_deref(), Some(ACTION));
        assert_eq!(action_in("nothing here"), None);
        let page = r#"<script src="/_next/static/immutable/chunks/0yz_g-tr0rx-k.js"></script>"#;
        assert_eq!(scripts_in(page).collect::<Vec<_>>(), ["0yz_g-tr0rx-k.js"]);
    }

    #[test]
    fn ledger_tracks_daily_deltas_and_survives_quota_resets() {
        let mut ledger = Ledger::default();
        assert_eq!(record_in(&mut ledger, "2026-12-23", "a", 20.0), None);
        assert_eq!(record_in(&mut ledger, "2026-12-23", "a", 28.5), Some(8.5));
        // Weekly reset drops percentage back down: today's delta is preserved.
        assert_eq!(record_in(&mut ledger, "2026-12-23", "a", 2.0), Some(8.5));
        assert_eq!(record_in(&mut ledger, "2026-12-23", "a", 5.0), Some(11.5));
        // Rolling retention caps old days.
        for i in 0..100 {
            record_in(&mut ledger, &format!("2026-01-{i:03}"), "a", 1.0);
        }
        assert!(ledger.days.len() <= MOST_LEDGER_DAYS);
    }

    #[test]
    fn month_is_local_to_the_account_and_preserves_small_changes() {
        let mut ledger = Ledger::default();
        for (date, account, values) in [
            ("2026-11-30", "a", [0.0, 5.0, 10.0]),
            ("2026-12-01", "b", [0.0, 30.0, 40.0]),
            ("2026-12-01", "a", [10.0, 10.04, 10.08]),
            ("2026-12-02", "a", [12.0, 15.0, 15.0]),
        ] {
            for value in values {
                record_in(&mut ledger, date, account, value);
            }
        }
        let summary = history(&ledger, "2026-12-02", "a");
        assert_eq!(summary.daily.len(), 2);
        assert_eq!(summary.daily[&summary.today], 3.0);
        assert!((summary.month - 3.08).abs() < 1e-8);
        assert!(history(&ledger, "2027-01-01", "a").daily.is_empty());
    }
}
