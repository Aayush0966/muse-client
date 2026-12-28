// Themes. The choice lives in Rust settings (so the app window and every chat
// webview agree), is mirrored to localStorage for an instant paint before
// settings load, and applies as data-theme on <html>; the colours, artwork and
// fonts themselves live in tokens.css.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { extractPaletteFromImageFile, wallpaperCssRules, type WallpaperTheme } from "./themeArt";

export type { WallpaperTheme };

export const SCENES = ["Riviera", "Kyoto", "Lofoten", "Dolomites", "Namib", "Phewa", "Linen", "Slate"];
export const sceneOf = (theme: string) => SCENES.find(s => s.toLowerCase() === theme.replace(/-dark$/, ""));
export const THEMES = [
  { id: "tourmaline", label: "Tourmaline", about: "Rose, pearl and fresh green" },
  { id: "ruby", label: "Ruby", about: "Deep ruby, blush and pearl" },
  { id: "jade", label: "Jade", about: "Emerald, mint and a touch of pink" },
  { id: "monochrome", label: "Monochrome", about: "Obsidian, graphite and silver" },
  { id: "gruvbox", label: "Gruvbox", about: "Warm amber, moss and cream" },
  { id: "rosepine", label: "Rosé Pine", about: "Muted rose, iris and moonlit foam" },
  { id: "catppuccin", label: "Catppuccin", about: "Mauve, sky and soft pastel" },
  { id: "nord", label: "Nord", about: "Polar slate, frost blue and aurora" },
  { id: "wallpaper", label: "Wallpaper", about: "Adapts to your wallpaper via matugen" },
];

const KEY = "muse-client.theme";
const DENSITY = "muse-client.compact";
export const KEY_WALLPAPER = "muse-client.wallpaper";
const WALLPAPER_STYLE_ID = "muse-wallpaper-theme";

/** The theme to paint for a saved choice. One from an older version, which no
    longer exists, becomes the default (default_theme in agents.rs). */
export const themeOf = (saved: string | null | undefined) =>
  saved && (sceneOf(saved) || THEMES.some(t => t.id === saved)) ? saved : "riviera";

export function loadWallpaperTheme(): WallpaperTheme | null {
  try {
    const raw = localStorage.getItem(KEY_WALLPAPER);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as WallpaperTheme;
    return parsed && typeof parsed.canvas === "string" && typeof parsed.primary === "string" ? parsed : null;
  } catch {
    return null;
  }
}

export function applyWallpaperTheme(palette: WallpaperTheme | null) {
  let style = document.getElementById(WALLPAPER_STYLE_ID) as HTMLStyleElement | null;
  if (!palette) {
    style?.remove();
    return;
  }
  if (!style) {
    style = document.createElement("style");
    style.id = WALLPAPER_STYLE_ID;
    document.head.appendChild(style);
  }
  style.textContent = wallpaperCssRules(palette);
}

export function saveWallpaperTheme(palette: WallpaperTheme) {
  try {
    localStorage.setItem(KEY_WALLPAPER, JSON.stringify(palette));
  } catch {
    // ignore storage quota / restricted context
  }
  applyWallpaperTheme(palette);
}

/** Re-read the desktop wallpaper via Rust (`matugen` / ImageMagick / pywal). */
export async function syncWallpaperTheme(): Promise<WallpaperTheme | null> {
  try {
    const palette = await invoke<WallpaperTheme>("refresh_wallpaper_theme", { path: null });
    saveWallpaperTheme(palette);
    return palette;
  } catch {
    return null;
  }
}

/** Extract a dark palette directly in the browser from a chosen image file. */
export async function applyCustomWallpaperFile(file: File): Promise<WallpaperTheme> {
  const palette = await extractPaletteFromImageFile(file);
  saveWallpaperTheme(palette);
  return palette;
}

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
  document.documentElement.toggleAttribute("data-scene", !!sceneOf(themeOf(theme)));
  document.documentElement.dataset.density = compact ? "compact" : "comfortable";
  applyWallpaperTheme(loadWallpaperTheme());
}

/** Paint the cached look at once, then follow the saved settings. */
export function initTheme() {
  paint();
  // A chat may not read the settings (its commands are limited), so it
  // follows what the interface remembers here.
  window.addEventListener("storage", (e) => {
    if (e.key === KEY || e.key === DENSITY || e.key === KEY_WALLPAPER) paint();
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
  void invoke<WallpaperTheme>("get_wallpaper_theme")
    .then((palette) => {
      if (loadWallpaperTheme()?.source !== "custom") saveWallpaperTheme(palette);
    })
    .catch(() => {});
  void listen<WallpaperTheme>("theme://wallpaper", (e) => {
    saveWallpaperTheme(e.payload);
  }).catch(() => {});
}
