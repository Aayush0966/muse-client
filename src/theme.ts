// Themes. The choice lives in Rust settings (so the app window and every chat
// webview agree), is mirrored to localStorage for an instant paint before
// settings load, and applies as data-theme on <html>; the colours, artwork and
// fonts themselves live in tokens.css.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const THEMES = [
  { id: "tourmaline", label: "Tourmaline", about: "Rose, pearl and fresh green" },
  { id: "ruby", label: "Ruby", about: "Deep ruby, blush and pearl" },
  { id: "jade", label: "Jade", about: "Emerald, mint and a touch of pink" },
];

const KEY = "muse-client.theme";
const DENSITY = "muse-client.compact";

/** The theme to paint for a saved choice. One from an older version, which no
    longer exists, becomes the default (default_theme in agents.rs). */
export const themeOf = (saved: string | null | undefined) => (THEMES.find((t) => t.id === saved) ?? THEMES[0]).id;

/** Paint what is remembered on this computer. */
function paint() {
  let theme: string | null = null;
  let compact = false;
  try {
    theme = localStorage.getItem(KEY);
    compact = localStorage.getItem(DENSITY) === "true";
  } catch {
    // The defaults will do until the settings load.
  }
  document.documentElement.dataset.theme = themeOf(theme);
  document.documentElement.dataset.density = compact ? "compact" : "comfortable";
}

/** Paint the cached look at once, then follow the saved settings. */
export function initTheme() {
  paint();
  // A chat may not read the settings (its commands are limited), so it
  // follows what the interface remembers here.
  window.addEventListener("storage", (e) => {
    if (e.key === KEY || e.key === DENSITY) paint();
  });
  const sync = () =>
    void invoke<{ theme?: string; compact?: boolean }>("get_settings")
      .then((s) => {
        localStorage.setItem(KEY, themeOf(s.theme));
        localStorage.setItem(DENSITY, String(!!s.compact));
        paint();
      })
      .catch(() => {});
  sync();
  void listen("settings://changed", sync).catch(() => {});
}
