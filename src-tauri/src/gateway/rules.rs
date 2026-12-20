// "Always allow" rules for Muse's own approvals: the user said yes to a
// service or host for one Muse ("api.github.com" for Cosmo), and from then on
// requests to it are approved without a card, in every chat and across
// restarts. Kept in one file in the app's folder; Settings lists and removes
// them. Each automatic yes is still a one-time allow, so nothing is granted
// on Muse's side beyond the single request.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::AppHandle;

use super::chat::Approval;
use super::login;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Rule {
    pub id: String,
    /// The account (Muse) it applies to.
    pub account: String,
    /// What the approval reaches, as `Approval::target` names it.
    pub target: String,
    pub added_ms: i64,
}

/// One writer at a time: the chat page and Settings can both change the list.
static LOCK: Mutex<()> = Mutex::new(());

fn file() -> PathBuf {
    login::config_dir().join("approval-rules.json")
}

pub fn all() -> Vec<Rule> {
    std::fs::read_to_string(file()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save(rules: &[Rule]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(rules).map_err(|e| e.to_string())?;
    login::write_private(&file(), text).map_err(|e| e.to_string())
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Does a rule cover this approval for this account?
pub fn covers(rules: &[Rule], account: &str, approval: &Approval) -> bool {
    approval
        .target
        .as_deref()
        .is_some_and(|target| rules.iter().any(|r| r.account == account && same(&r.target, target)))
}

pub fn add(account: &str, target: &str) -> Result<Rule, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("this request names nothing to always allow".into());
    }
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    let mut rules = all();
    if let Some(found) = rules.iter().find(|r| r.account == account && same(&r.target, target)) {
        return Ok(found.clone());
    }
    let rule = Rule {
        id: super::conn::request_id()[..12].to_string(),
        account: account.to_string(),
        target: target.to_string(),
        added_ms: super::ops::now_ms(),
    };
    rules.push(rule.clone());
    save(&rules)?;
    Ok(rule)
}

pub fn remove(id: &str) -> Result<(), String> {
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    let mut rules = all();
    rules.retain(|r| r.id != id);
    save(&rules)
}

/// Settings: every rule.
#[tauri::command]
pub(crate) fn approval_rules() -> Vec<Rule> {
    all()
}

/// Settings: forget one rule. Requests it covered ask again.
#[tauri::command]
pub(crate) fn approval_rule_remove(app: AppHandle, id: String) -> Result<(), String> {
    remove(&id)?;
    super::service::publish_all(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_covers_its_target_for_its_muse_only() {
        let reply = json!({"pending_approvals": [
            {"approval_id": "a", "display": {"permission_question": {"text": "Allow {assistant} to perform this action on your GitHub account?"},
                                             "detail_rows": [{"label": "Host", "value": "api.github.com"}]}},
            {"approval_id": "b", "display": {"permission_question": {"text": "Send an email?"}}},
        ]});
        let waiting = super::super::chat::approvals(&reply, 0);
        assert_eq!(waiting[0].target.as_deref(), Some("api.github.com"));
        assert_eq!(waiting[1].target.as_deref(), Some("Send an email?"));
        let rules = vec![Rule { id: "r".into(), account: "cosmo".into(), target: "API.github.com".into(), added_ms: 0 }];
        assert!(covers(&rules, "cosmo", &waiting[0]));
        assert!(!covers(&rules, "bona", &waiting[0]));
        assert!(!covers(&rules, "cosmo", &waiting[1]));
    }
}
