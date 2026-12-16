// Generated interfaces ("muse-ui" blocks): the Rust side. The chat page draws
// them; this module is what they may ask of the app, and nothing else:
//  - metrics: real readings of this computer (metrics.rs);
//  - state and pins: what a widget keeps, per account (store.rs);
//  - refs: results of tools the app ran for a chat, by opaque id (refs.rs);
//  - actions: the few things a widget may ask the app to do (actions.rs),
//    each through the usual approval prompt.
// An account is never taken from the caller when the caller is a chat page:
// it is read from the page's own webview label (service::own).
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;

mod actions;
mod metrics;
pub(crate) mod refs;
mod store;
pub(crate) mod widget_serve;

/// The account a call is for. A chat page is only ever its own account; the
/// interface (main webview) names one, which must have a login here.
fn who(webview: &tauri::Webview, account: Option<String>) -> Result<String, String> {
    if let Ok(id) = crate::gateway::service::own(webview) {
        return Ok(id);
    }
    if webview.label() == "main" {
        let id = crate::sanitize_id(&account.ok_or("name an account")?);
        if crate::gateway::service::signed_in(&id) {
            return Ok(id);
        }
    }
    Err("this page may not use generated interfaces".into())
}

/// Readings of this computer. Needs no account: it is the machine's own state,
/// shown only in a widget the user is looking at.
#[tauri::command]
pub(crate) async fn genui_metrics(kinds: Vec<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || metrics::read(&kinds)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn genui_state_load(webview: tauri::Webview, account: Option<String>, scope: String) -> Result<Value, String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::load(&id, &scope)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn genui_state_save(
    webview: tauri::Webview,
    account: Option<String>,
    scope: String,
    widget: String,
    schema: i64,
    data: String,
) -> Result<(), String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::save(&id, &scope, &widget, schema, &data)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn genui_state_delete(webview: tauri::Webview, account: Option<String>, scope: String, widget: String) -> Result<(), String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::delete(&id, &scope, &widget)).await.map_err(|e| e.to_string())?
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(crate) struct Pin {
    pub id: String,
    pub title: String,
    pub source: String,
    pub state: Value,
    pub session: Option<String>,
    pub message: String,
    pub index: i64,
    pub at: i64,
}

/// Save a widget from the chat to the workspace. A copy: its source and the
/// state it has now. The workspace never gets more reach than the chat gave it.
#[tauri::command]
pub(crate) async fn genui_pin(
    webview: tauri::Webview,
    session: Option<String>,
    message: String,
    index: i64,
    title: String,
    source: String,
    state: Value,
) -> Result<bool, String> {
    let id = crate::gateway::service::own(&webview)?;
    tauri::async_runtime::spawn_blocking(move || store::pin(&id, session, &message, index, &title, &source, &state))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn genui_pins(webview: tauri::Webview, account: Option<String>) -> Result<Vec<Pin>, String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::pins(&id)).await.map_err(|e| e.to_string())?
}

/// Rename a pin, or replace the state it keeps (after the user changed it there).
#[tauri::command]
pub(crate) async fn genui_pin_edit(
    webview: tauri::Webview,
    account: Option<String>,
    pin: String,
    title: Option<String>,
    state: Option<Value>,
) -> Result<(), String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::edit(&id, &pin, title, state)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn genui_pin_remove(webview: tauri::Webview, account: Option<String>, pin: String) -> Result<(), String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::remove(&id, &pin)).await.map_err(|e| e.to_string())?
}

/// The new order of an account's pins: every id, first to last.
#[tauri::command]
pub(crate) async fn genui_pin_order(webview: tauri::Webview, account: Option<String>, order: Vec<String>) -> Result<(), String> {
    let id = who(&webview, account)?;
    tauri::async_runtime::spawn_blocking(move || store::order(&id, &order)).await.map_err(|e| e.to_string())?
}

/// Show the chat a pinned widget came from.
#[tauri::command]
pub(crate) async fn genui_open_chat(app: AppHandle, webview: tauri::Webview, account: Option<String>, session: Option<String>) -> Result<(), String> {
    let id = who(&webview, account)?;
    crate::gateway::service::open_chat(&app, &id, session).await
}

/// A tool result this chat's widget may show, by the id the app gave Muse.
#[tauri::command]
pub(crate) fn genui_ref(webview: tauri::Webview, account: Option<String>, session: Option<String>, id: String) -> Result<Value, String> {
    let who = who(&webview, account)?;
    refs::get(&who, session.as_deref(), &id)
}

/// A tool or app action a widget asked for. The page shows the user a preview
/// and requires a real click first; this adds the app's own approval prompt.
#[tauri::command]
pub(crate) async fn genui_action(app: AppHandle, webview: tauri::Webview, session: Option<String>, action: Value) -> Result<Value, String> {
    let id = crate::gateway::service::own(&webview)?;
    actions::run(app, id, session, action).await
}

/// A chat was deleted (or was temporary and is gone): nothing of it stays here.
pub(crate) fn forget_chat(account: &str, session: &str) {
    store::forget_scope(account, session);
    refs::forget(account, Some(session));
}
