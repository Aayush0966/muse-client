// Checks against the real gateway with this computer's own login. They are
// ignored by default; run one with
//   MUSE_LIVE_JAR=<path to a cookie jar> cargo test live_ -- --ignored --nocapture
// They print shapes and counts, never message text or tokens.
use std::path::PathBuf;

use serde_json::json;

use super::{conn::Gateway, login};

async fn connect() -> Gateway {
    let jar = PathBuf::from(std::env::var("MUSE_LIVE_JAR").expect("set MUSE_LIVE_JAR"));
    let source = login::Source { id: "app".into(), label: String::new() };
    let cookies = login::read(&source, &jar).expect("a live login");
    Gateway::connect(&login::header(&cookies)).await.expect("connect")
}

#[tokio::test]
#[ignore]
async fn live_history() {
    let gateway = connect().await;
    let history = gateway.call("chat.history", json!({"limit": 40})).await.expect("history");
    let events = history["chat_events"].as_array().expect("chat_events");
    println!("events: {}", events.len());
    let mut shapes = std::collections::BTreeSet::new();
    for event in events {
        let keys = |v: &serde_json::Value| {
            v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(",")).unwrap_or_default()
        };
        shapes.insert(format!(
            "{} kind={} payload[{}] data[{}]",
            event["event_name"].as_str().unwrap_or("?"),
            event["payload"]["kind"].as_str().unwrap_or("-"),
            keys(&event["payload"]),
            keys(&event["payload"]["data"]),
        ));
    }
    for shape in shapes {
        println!("{shape}");
    }
}

/// Sends one real message into the main chat and waits for the answer.
#[tokio::test]
#[ignore]
async fn live_send() {
    let gateway = connect().await;
    let started = std::time::Instant::now();
    let text = "muse-client connection test: ask me to pick Red or Blue using quick-reply option buttons. Nothing else needed.";
    let baseline = super::ops::send(&gateway, "muse-client-test", None, text, None).await.expect("send");
    println!("sent after {:?}", started.elapsed());
    let reply = super::ops::wait_for_reply(&gateway, baseline, std::time::Duration::from_secs(150)).await.expect("reply");
    println!("reply after {:?}", started.elapsed());
    // Only shapes: other messages can land in the same window.
    for message in &reply {
        println!(
            "seq +{} {} chars={} files={} choices={} card={}",
            message.seq - baseline,
            message.role,
            message.text.len(),
            message.files.len(),
            message.choices.len(),
            message.card.is_some(),
        );
    }
}
