// The page a new tab opens on. It has its own profile and no access to the
// app, so it is told the theme in its address (pages.rs).
import "../fonts";
import { applyWallpaperTheme, themeOf } from "../theme";
import { parseCompactWallpaper } from "../themeArt";
import "./newtab.css";

const params = new URLSearchParams(location.search);
const theme = themeOf(params.get("theme"));
if (theme === "wallpaper") {
  const palette = parseCompactWallpaper(params.get("c"));
  if (palette) applyWallpaperTheme(palette);
}
document.documentElement.dataset.theme = theme;

const input = document.getElementById("addr") as HTMLInputElement;
input.focus();
document.getElementById("go-form")!.addEventListener("submit", (e) => {
  e.preventDefault();
  const raw = input.value.trim();
  if (!raw) return;
  const plain = !/\s/.test(raw);
  if (/^https?:\/\//i.test(raw)) location.href = raw;
  else if (plain && /^localhost(?::\d+)?(?:\/|$)/i.test(raw)) location.href = `http://${raw}`;
  else if (plain && raw.includes(".")) location.href = `https://${raw}`;
  else location.href = `https://www.google.com/search?q=${encodeURIComponent(raw)}`;
});
