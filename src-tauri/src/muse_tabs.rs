// Tabs Muse opens for a task are closed when the task is done. The Work rule
// is "a new app tab for each website task, closed when done"; Muse forgets
// the second half, so the app does it. A tab the user took over, or one
// where Muse asked the user to look (login, CAPTCHA), is the user's and stays.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::AppHandle;

/// Muse must be idle this long before its tabs close: it often pauses
/// between steps of one task.
const GRACE: Duration = Duration::from_secs(25);

/// Tab -> the account whose Muse opened it.
static OPENED: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// Account -> since when its Muse has been idle.
static IDLE: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Muse opened `tab` for `account` (open_tab).
pub(crate) fn opened(account: &str, tab: &str) {
    if let Ok(mut map) = OPENED.lock() {
        map.get_or_insert_with(HashMap::new).insert(tab.to_string(), account.to_string());
    }
}

/// Every second, from the tab monitor: close the finished task's tabs.
pub(crate) fn tick(app: &AppHandle, account: &str, active: bool) {
    let due = {
        let Ok(mut idle) = IDLE.lock() else { return };
        let idle = idle.get_or_insert_with(HashMap::new);
        if active {
            idle.remove(account);
            return;
        }
        idle.entry(account.to_string()).or_insert_with(Instant::now).elapsed() >= GRACE
    };
    if !due {
        return;
    }
    let existing: Vec<String> = crate::pages::all(app).into_iter().map(|p| p.id).collect();
    let mine: Vec<String> = {
        let Ok(mut map) = OPENED.lock() else { return };
        let map = map.get_or_insert_with(HashMap::new);
        // Tabs closed some other way are forgotten.
        map.retain(|tab, _| existing.contains(tab));
        map.iter().filter(|(_, a)| a.as_str() == account).map(|(t, _)| t.clone()).collect()
    };
    for tab in mine {
        if crate::pages::is_on_screen(app, &tab) {
            continue;
        }
        let kept = crate::tabs::in_takeover(app, &tab) || crate::tabs::wants_attention(app, &tab);
        if let Ok(mut map) = OPENED.lock() {
            map.get_or_insert_with(HashMap::new).remove(&tab);
        }
        if kept {
            continue;
        }
        match crate::pages::close(app, &tab) {
            Ok(()) => crate::debug::action(&format!("closed Muse's finished task tab {tab}")),
            Err(e) => crate::debug::error(&format!("closing Muse's tab {tab}: {e}")),
        }
    }
}
