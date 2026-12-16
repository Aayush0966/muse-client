// Appearance themes. The choice lives in Rust settings (so the app window
// and every chat webview agree), is mirrored to localStorage for an instant
// paint before settings load, and applies as data-theme on <html>; the
// colours themselves live in tokens.css.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Theme = { id: string; label: string; about: string; swatch: [string, string, string] };

export const THEMES: Theme[] = [
  { id: "studio", label: "Studio", about: "The original dark studio.", swatch: ["#0e0f14", "#1c1e27", "#eeedf3"] },
  { id: "oled", label: "OLED black", about: "Pure black for OLED screens.", swatch: ["#000000", "#121215", "#f4f4f5"] },
  { id: "forest", label: "Deep green", about: "Dark green, easy at night.", swatch: ["#0b120e", "#17241b", "#a8e0b8"] },
  { id: "slate", label: "Blue grey", about: "Cool slate dark.", swatch: ["#0d1117", "#1a2230", "#a9cdf5"] },
  { id: "ember", label: "Warm ember", about: "Warm brown-black, lamplight.", swatch: ["#14100c", "#261e16", "#f0cf9a"] },
  { id: "ivory", label: "Warm ivory", about: "Warm paper light.", swatch: ["#f4efe4", "#efe7d6", "#8a5a14"] },
  { id: "paper", label: "Paper", about: "Clean neutral light.", swatch: ["#f6f6f4", "#efefec", "#14532d"] },
];

const KEY = "muse-client.theme";
export const isTheme = (id: unknown): id is string => THEMES.some((t) => t.id === id);

export function applyTheme(id: string) {
  const theme = isTheme(id) ? id : "studio";
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // The Rust setting still carries it.
  }
}

/** Paint the cached theme at once, then follow the saved setting. */
export function initTheme() {
  try {
    applyTheme(localStorage.getItem(KEY) ?? "studio");
  } catch {
    applyTheme("studio");
  }
  const sync = () =>
    void invoke<{ theme?: string }>("get_settings")
      .then((s) => applyTheme(s.theme ?? "studio"))
      .catch(() => {});
  sync();
  void listen("settings://changed", sync).catch(() => {});
}
