// Interactive replies: HTML widgets in the chat. The chat page draws them in a
// sandbox; this module serves their documents (widget_serve.rs) and keeps what
// they save with window.hatchWidget.setState (store.rs), per account and chat.
// An account is never taken from the caller: a chat page is only ever its own
// account, read from the page's own webview label (service::own).
use serde_json::Value;

mod store;
pub(crate) mod widget_serve;

#[tauri::command]
pub(crate) async fn widget_state_load(webview: tauri::Webview, scope: String) -> Result<Value, String> {
    let id = crate::gateway::service::own(&webview)?;
    tauri::async_runtime::spawn_blocking(move || store::load(&id, &scope)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn widget_state_save(webview: tauri::Webview, scope: String, widget: String, data: String) -> Result<(), String> {
    let id = crate::gateway::service::own(&webview)?;
    tauri::async_runtime::spawn_blocking(move || store::save(&id, &scope, &widget, 1, &data)).await.map_err(|e| e.to_string())?
}

/// A chat was deleted (or was temporary and is gone): nothing of it stays here.
pub(crate) fn forget_chat(account: &str, session: &str) {
    store::forget_scope(account, session);
}
