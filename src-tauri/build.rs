// Every command is declared here so the capability files decide which webview
// may call which: the interface gets its own, the chat page (which shows what
// Muse writes) only the chat ones, and web pages none.
const COMMANDS: &[&str] = &[
    "gadget_session",
    "bridge_status",
    "debug_report",
    "call_muse_to_tab",
    "get_tabs_status",
    "take_over_tab",
    "release_tab",
    "veil_tab",
    "muse_activity",
    "set_all_takeover",
    "open_tab",
    "open_new_tab",
    "close_tab",
    "show_tab",
    "sync_accounts",
    "set_active_account",
    "set_visible_accounts",
    "relay_status",
    "relay_pair",
    "relay_enable",
    "relay_rotate",
    "relay_revoke",
    "relay_unpair",
    "shell_stop_all",
    "set_account_skills",
    "browser_navigate",
    "browser_reload",
    "browser_back",
    "browser_forward",
    "run_command",
    "read_file",
    "write_file",
    "notify",
    "set_covered",
    "send_to_chat",
    "get_approvals",
    "answer_approval",
    "test_notification",
    "get_agent_config",
    "get_skills",
    "set_skill_enabled",
    "get_settings",
    "set_settings",
    "open_agent_folder",
    "get_notes",
    "get_inbox",
    "clear_inbox",
    "subscribe",
    "send_message",
    "get_history",
    "chat_sessions",
    "chat_switch",
    "chat_close",
    "chat_decide",
    "chat_approval_mode",
    "chat_work_mode",
    "chat_usage_reset",
    "chat_ssh",
    "genui_metrics",
    "genui_state_load",
    "genui_state_save",
    "genui_state_delete",
    "genui_pin",
    "genui_pins",
    "genui_pin_edit",
    "genui_pin_remove",
    "genui_pin_order",
    "genui_open_chat",
    "genui_ref",
    "genui_action",
    "widget_put",
    "chat_file",
    "chat_save",
    "chat_open",
    "light_status",
    "light_sign_in",
    "light_sign_out",
    "sign_in_web",
    "chat_sign_in",
    "chat_sign_in_web",
    "chat_open_file",
    "muse_avatar",
    "muse_usage",
    "dictate_start",
    "dictate_stop",
    "gateway_raw",
    "muse_skills",
    "muse_skill_add",
    "muse_skill_remove",
    "chat_stop",
    "chat_new",
    "chat_new_temporary",
    "chat_rename",
    "chat_delete",
    "chat_search",
    "chat_library",
    "chat_forward",
    "chat_local_decide",
    "chat_clipboard_image",
    "reset_permissions",
    "update_state",
    "update_run",
    "update_restart",
];

fn git(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Record what this build is made from, for updating (src/update.rs).
fn stamp() {
    let sources = ["src", "library", "capabilities", "Cargo.toml", "tauri.conf.json", "build.rs", "../src", "../chat.html", "../index.html", "../package.json"];
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(sources);
    let commit = git(&["rev-parse", "HEAD"]).unwrap_or_default();
    let dirty = git(&status).is_some_and(|changes| !changes.is_empty());
    println!("cargo:rustc-env=MUSE_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=MUSE_BUILD_DIRTY={}", if dirty { "1" } else { "" });
    for path in sources.iter().chain(&["../.git/HEAD", "../.git/index"]) {
        println!("cargo:rerun-if-changed={path}");
    }
}

fn main() {
    stamp();
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
