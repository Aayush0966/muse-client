const asked = new URLSearchParams(location.search).get("theme");
const light = matchMedia("(prefers-color-scheme: light)").matches;
document.documentElement.dataset.theme = asked === "system" ? (light ? "paper" : "studio") : (asked ?? "studio");

const form = document.getElementById("go-form");
const input = document.getElementById("addr");
if (input) input.focus();
if (form && input) {
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const raw = input.value.trim();
    if (!raw) return;
    let dest;
    if (/^https?:\/\//i.test(raw)) {
      dest = raw;
    } else if (!/\s/.test(raw) && /^localhost(?::\d+)?(?:\/|$)/i.test(raw)) {
      dest = "http://" + raw;
    } else if (!/\s/.test(raw) && raw.includes(".")) {
      dest = "https://" + raw;
    } else {
      dest = "https://www.google.com/search?q=" + encodeURIComponent(raw);
    }
    window.location.href = dest;
  });
}
