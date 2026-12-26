// Every command is declared here so the capability files decide which webview
// may call which: the interface gets its own, the chat page (which shows what
// Muse writes) only the chat ones, and web pages none.
const COMMANDS: &[&str] = &[
    "debug_report",
    "get_tabs_status",
    "take_over_tab",
    "release_tab",
    "veil_tab",
    "set_all_takeover",
    "open_tab",
    "open_new_tab",
    "close_tab",
    "show_tab",
    "sync_accounts",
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
    "set_covered",
    "set_split",
    "toggle_chat_mic",
    "copy_text",
    "chat_pages",
    "chat_page_show",
    "chat_page_close",
    "chat_page_look",
    "get_approvals",
    "answer_approval",
    "test_notification",
    "get_skills",
    "set_skill_enabled",
    "get_settings",
    "set_settings",
    "get_wallpaper_theme",
    "refresh_wallpaper_theme",
    "open_agent_folder",
    "subscribe",
    "send_message",
    "get_history",
    "chat_sessions",
    "chat_switch",
    "chat_close",
    "chat_decide",
    "chat_always_allow",
    "chat_save_page",
    "approval_rules",
    "approval_rule_remove",
    "start_task",
    "meet_state",
    "meet_join",
    "meet_set",
    "meet_say",
    "meet_leave",
    "meet_clear",
    "quick_accounts",
    "quick_ask",
    "quick_status",
    "quick_open",
    "quick_hide",
    "chat_approval_mode",
    "chat_work_mode",
    "widget_state_load",
    "widget_state_save",
    "widget_state_backend",
    "debug_export_logs",
    "code_run",
    "chat_file",
    "chat_file_stream",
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
    "dictate_warm",
    "dictate_start",
    "dictate_stop",
    "call_state",
    "call_start",
    "call_stop",
    "call_mute",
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
    "chat_local_decide",
    "chat_clipboard_image",
    "reset_permissions",
    "update_state",
    "update_run",
    "update_restart",
    "pill_status",
    "pill_config_get",
    "pill_config_set",
    "pill_toggle",
    "pill_restart",
    "voice_fix_status",
    "voice_fix_config_set",
    "voice_fix_pull",
    "voice_fix_pull_cancel",
    "fix_dictation",
];

fn git(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Record what this build is made from, for updating (src/update.rs).
fn stamp() {
    let sources = ["src", "library", "pill", "capabilities", "Cargo.toml", "tauri.conf.json", "build.rs", "../src", "../chat.html", "../index.html", "../newtab.html", "../quick.html", "../package.json"];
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
