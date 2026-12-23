// The page a new tab opens on. It has its own profile and no access to the
// app, so it is told the theme in its address (pages.rs).
import "../fonts";
import { themeOf } from "../theme";
import "./newtab.css";

document.documentElement.dataset.theme = themeOf(new URLSearchParams(location.search).get("theme"));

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
