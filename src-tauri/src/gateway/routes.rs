// The method table taken from the web app (routes.json), and how its client
// turns a method plus parameters into a request.
use std::collections::HashMap;
use std::sync::OnceLock;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::Value;

use super::error::{Error, Result};

#[derive(Deserialize, Clone, Debug)]
pub struct Route {
    pub method: String,
    pub http: String,
    pub path: String,
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default, rename = "requestBody")]
    pub request_body: Option<String>,
    #[serde(default, rename = "requestTimeoutMs")]
    pub timeout_ms: Option<f64>,
}

impl Route {
    pub fn service_id(&self) -> i32 {
        match self.service.as_deref() {
            Some("sentinel") => 1,
            Some("vault") => 2,
            Some("authd") => 3,
            Some("ssh_access") => 4,
            Some("yolk") => 5,
            _ => 0,
        }
    }
}

pub fn table() -> &'static HashMap<String, Route> {
    static TABLE: OnceLock<HashMap<String, Route>> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str::<Vec<Route>>(include_str!("routes.json"))
            .expect("bundled routes.json is valid")
            .into_iter()
            .map(|r| (r.method.clone(), r))
            .collect()
    })
}

pub fn find(method: &str) -> Result<&'static Route> {
    table().get(method).ok_or_else(|| Error::failed(method, "unknown gateway method"))
}

/// RFC 3986 unreserved characters stay as they are.
pub const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
const KEEP_SLASH: &AsciiSet = &KEEP.remove(b'/');

fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The path and body for `route` called with `params` (an object or null):
/// `{name}` parts of the path are filled from params; a GET sends the rest as
/// the query (lists as repeated keys); anything else sends all of params as
/// JSON, except routes that take no body.
pub fn request(route: &Route, params: &Value) -> Result<(String, Vec<u8>)> {
    let fail = |detail: String| Error::failed(&route.method, detail);
    let map = match params {
        Value::Null => serde_json::Map::new(),
        Value::Object(map) => map.clone(),
        _ => return Err(fail("parameters must be an object".into())),
    };
    let mut path = String::new();
    let mut used = Vec::new();
    let mut rest = route.path.as_str();
    while let Some(open) = rest.find('{') {
        let close = open + rest[open..].find('}').ok_or_else(|| fail("bad route path".into()))?;
        path.push_str(&rest[..open]);
        let slot = &rest[open + 1..close];
        let (name, set) = match slot.strip_prefix('*') {
            Some(name) => (name, KEEP_SLASH),
            None => (slot, KEEP),
        };
        let value = map
            .get(name)
            .map(plain)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| fail(format!("missing path parameter {name}")))?;
        if value.split('/').any(|part| part == ".." || part == ".") {
            return Err(fail(format!("bad path parameter {name}")));
        }
        path.extend(utf8_percent_encode(value.trim_start_matches('/'), set));
        used.push(name.to_string());
        rest = &rest[close + 1..];
    }
    path.push_str(rest);

    if route.http == "GET" {
        let mut query = Vec::new();
        for (key, value) in map.iter().filter(|(k, _)| !used.contains(k)) {
            let items = match value {
                Value::Null => continue,
                Value::Array(items) => items.iter().collect(),
                other => vec![other],
            };
            for item in items {
                query.push(format!(
                    "{}={}",
                    utf8_percent_encode(key, KEEP),
                    utf8_percent_encode(&plain(item), KEEP)
                ));
            }
        }
        if !query.is_empty() {
            path.push(if path.contains('?') { '&' } else { '?' });
            path.push_str(&query.join("&"));
        }
        return Ok((path, Vec::new()));
    }
    let body = if route.request_body.as_deref() == Some("empty") || params.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(&map).map_err(|e| fail(e.to_string()))?
    };
    Ok((path, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_whole_table_loads() {
        assert_eq!(table().len(), 457);
        assert_eq!(find("egress.approvals").unwrap().service_id(), 1);
        assert_eq!(find("chat.history").unwrap().http, "GET");
        assert!(find("nope.nothing").unwrap_err().to_string().contains("nope.nothing"));
    }

    #[test]
    fn get_params_become_the_query() {
        let route = find("chat.history").unwrap();
        let (path, body) = request(route, &json!({"limit": 5, "session_id": "a b", "x": null})).unwrap();
        assert_eq!(path, "/chat/history?limit=5&session_id=a%20b");
        assert!(body.is_empty());
    }

    #[test]
    fn path_params_are_filled_and_encoded() {
        let route = find("egress.approval.decide").unwrap();
        let (path, body) = request(route, &json!({"approval_id": "a/b", "decision": "deny"})).unwrap();
        assert_eq!(path, "/approvals/a%2Fb/decide");
        assert!(String::from_utf8(body).unwrap().contains("\"decision\":\"deny\""));
        assert!(request(route, &json!({"decision": "deny"})).is_err());
        let raw = find("fs.raw").unwrap();
        assert_eq!(request(raw, &json!({"path": "a/b c.txt"})).unwrap().0, "/fs/raw/a/b%20c.txt");
        assert!(request(raw, &json!({"path": "a/../../etc"})).is_err());
    }
}
