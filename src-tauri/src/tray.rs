// System tray: Show / Hide / Quit, and a dot on the icon while something
// waits for the user (a chat changed out of sight, a tab Muse opened that
// nobody has looked at, or "Muse needs you"). The dotted icon is drawn once
// from the app icon and swapped in only when the state flips.
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use tauri::image::Image;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const TRAY_ID: &str = "muse";
/// 0 = unknown, 1 = plain, 2 = dotted.
static SHOWN: AtomicU8 = AtomicU8::new(0);
static DOTTED: OnceLock<Option<(Vec<u8>, u32, u32)>> = OnceLock::new();

/// Bring the window forward if hidden, minimized, or in the background.
/// Does nothing if already visible and focused.
fn show_window(app: &AppHandle) {
    let Some(window) = app.get_window("main") else { return };
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);
    if visible && !minimized && focused {
        return;
    }
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Bring the window forward, or hide it if it's already in front.
pub(crate) fn toggle_window(app: &AppHandle) {
    let Some(window) = app.get_window("main") else { return };
    let visible = window.is_visible().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);
    if visible && focused {
        let _ = window.hide();
    } else {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The app icon with a red dot in its lower right corner.
fn dotted_icon(app: &AppHandle) -> Option<(Vec<u8>, u32, u32)> {
    let icon = app.default_window_icon()?;
    let (w, h) = (icon.width(), icon.height());
    let mut rgba = icon.rgba().to_vec();
    let size = w.min(h) as f32;
    let r = size * 0.21;
    let ring = (size * 0.05).max(1.0);
    let (cx, cy) = (w as f32 - r - ring, h as f32 - r - ring);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let px = ((y * w + x) * 4) as usize;
            if d <= r {
                rgba[px..px + 4].copy_from_slice(&[229, 72, 77, 255]);
            } else if d <= r + ring {
                rgba[px..px + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    Some((rgba, w, h))
}

/// Show or clear the dot. Cheap to call on every tab change.
pub(crate) fn refresh(app: &AppHandle, dot: bool) {
    let want = if dot { 2 } else { 1 };
    if SHOWN.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let icon = if dot {
        DOTTED
            .get_or_init(|| dotted_icon(app))
            .as_ref()
            .map(|(rgba, w, h)| Image::new_owned(rgba.clone(), *w, *h))
    } else {
        app.default_window_icon().cloned()
    };
    if let Some(icon) = icon {
        let _ = tray.set_icon(Some(icon));
    }
    let _ = tray.set_tooltip(Some(if dot { "Muse: something new" } else { "Muse" }));
    if let Some(window) = app.get_window("main") {
        let _ = window.set_title(if dot { "• Muse" } else { "Muse" });
    }
}

/// Best effort: with no system tray running, the app still works.
pub(crate) fn build(app: &tauri::App) -> Result<(), String> {
    let mut menu_builder = MenuBuilder::new(app)
        .text("show", "Show Muse")
        .text("hide", "Hide");
    #[cfg(target_os = "linux")]
    {
        menu_builder = menu_builder
            .text("pill", "Toggle Top Pill")
            .text("pill_mute", "Mute / Unmute Pill Mic");
    }
    let menu = menu_builder
        .separator()
        .text("quit", "Quit")
        .build()
        .map_err(|e| e.to_string())?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Muse")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(window) = app.get_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "hide" => {
                if let Some(window) = app.get_window("main") {
                    let _ = window.hide();
                }
            }
            "pill" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::pill::toggle(&handle) {
                        crate::debug::error(&format!("Muse pill toggle: {e}"));
                    }
                });
            }
            "pill_mute" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::pill::toggle_mute(&handle) {
                        crate::debug::error(&format!("Muse pill mute toggle: {e}"));
                    }
                });
            }
            // Goes through lib.rs's ExitRequested handler, which saves
            // the tabs and closes webviews gracefully before exiting
            // (a bare exit lost localStorage logins like Discord's).
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app).map_err(|e| e.to_string())?;
    Ok(())
}
