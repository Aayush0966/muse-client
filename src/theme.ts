// Appearance themes. The choice lives in Rust settings (so the app window
// and every chat webview agree), is mirrored to localStorage for an instant
// paint before settings load, and applies as data-theme on <html>; the
// colours themselves live in tokens.css.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Theme = { id: string; label: string; about: string; swatch: [string, string, string] };

export const THEMES: Theme[] = [
  { id: "system", label: "Match system", about: "Studio when it is dark, Paper when it is light.", swatch: ["#0e0f14", "#8f90a3", "#f6f6f4"] },
  { id: "studio", label: "Studio", about: "The original dark studio.", swatch: ["#0e0f14", "#1c1e27", "#eeedf3"] },
  { id: "oled", label: "OLED black", about: "Pure black for OLED screens.", swatch: ["#000000", "#121215", "#f4f4f5"] },
  { id: "forest", label: "Deep green", about: "Dark green, easy at night.", swatch: ["#0b120e", "#17241b", "#a8e0b8"] },
  { id: "slate", label: "Blue grey", about: "Cool slate dark.", swatch: ["#0d1117", "#1a2230", "#a9cdf5"] },
  { id: "ember", label: "Warm ember", about: "Warm brown-black, lamplight.", swatch: ["#14100c", "#261e16", "#f0cf9a"] },
  { id: "ivory", label: "Warm ivory", about: "Warm paper light.", swatch: ["#f4efe4", "#efe7d6", "#8a5a14"] },
  { id: "paper", label: "Paper", about: "Clean neutral light.", swatch: ["#f6f6f4", "#efefec", "#14532d"] },
];

const KEY = "muse-client.theme";
const DENSITY = "muse-client.compact";
export const isTheme = (id: unknown): id is string => THEMES.some((t) => t.id === id);

const daylight = window.matchMedia("(prefers-color-scheme: light)");

/** Paint what is remembered on this computer. */
function paint() {
  let theme = "studio";
  let compact = false;
  try {
    theme = localStorage.getItem(KEY) ?? theme;
    compact = localStorage.getItem(DENSITY) === "true";
  } catch {
    // The defaults will do until the settings load.
  }
  if (!isTheme(theme)) theme = "studio";
  document.documentElement.dataset.theme = theme === "system" ? (daylight.matches ? "paper" : "studio") : theme;
  document.documentElement.dataset.density = compact ? "compact" : "comfortable";
}

/** Paint the cached look at once, then follow the saved settings. */
export function initTheme() {
  paint();
  daylight.addEventListener("change", paint);
  // A chat may not read the settings (its commands are limited), so it
  // follows what the interface remembers here.
  window.addEventListener("storage", (e) => {
    if (e.key === KEY || e.key === DENSITY) paint();
  });
  const sync = () =>
    void invoke<{ theme?: string; compact?: boolean }>("get_settings")
      .then((s) => {
        localStorage.setItem(KEY, s.theme ?? "studio");
        localStorage.setItem(DENSITY, String(!!s.compact));
        paint();
      })
      .catch(() => {});
  sync();
  void listen("settings://changed", sync).catch(() => {});
}
