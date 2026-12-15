// The "Display" menu in the chat: how replies look, for every chat or only
// for this one. Changing it redraws what is there; it never asks Muse again.
import { DEFAULTS, globals, MODES, onPrefs, overrides, prefsFor, setPref, type Prefs } from "./prefs";

type Where = { account: string; session: () => string | null };

const FLAGS: { key: "autoCharts" | "learning" | "live" | "persist" | "html"; label: string; about: string }[] = [
  { key: "autoCharts", label: "Charts without asking", about: "Muse may chart numbers on its own." },
  { key: "learning", label: "Interactive learning", about: "Quizzes and flashcards for learning questions." },
  { key: "live", label: "Live refresh", about: "System widgets update while on screen." },
  { key: "persist", label: "Remember widget state", about: "Sliders, tasks and notes survive a restart." },
  { key: "html", label: "Custom HTML widgets", about: "Sandboxed pages Muse can write. Off shows a note." },
];

function node<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text?: string): HTMLElementTagNameMap[K] {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

export function mountPrefsPanel(menu: HTMLElement, where: Where): () => void {
  let thisChat = false;
  const draw = () => {
    const scope = thisChat ? { account: where.account, session: where.session() } : undefined;
    const now: Prefs = thisChat ? prefsFor(where.account, where.session()) : globals();
    const own = thisChat ? overrides(where.account, where.session()) : {};
    const set = <K extends keyof Prefs>(k: K, v: Prefs[K]) => setPref(k, v, scope);
    const parts: HTMLElement[] = [];

    const seg = node("div", "gu-pref-seg");
    for (const [label, on] of [["All chats", false], ["This chat", true]] as const) {
      const b = node("button", "", label);
      b.type = "button";
      b.setAttribute("role", "menuitemradio");
      b.setAttribute("aria-checked", String(thisChat === on));
      b.addEventListener("click", (e) => {
        if (!e.isTrusted) return;
        thisChat = on;
        draw();
      });
      seg.append(b);
    }
    parts.push(seg);

    for (const m of MODES) {
      const b = node("button");
      b.type = "button";
      b.setAttribute("role", "menuitemradio");
      b.setAttribute("aria-checked", String(now.mode === m.id));
      b.append(node("b", "", m.label), node("small", "", m.about));
      b.addEventListener("click", (e) => e.isTrusted && set("mode", m.id));
      parts.push(b);
    }
    parts.push(node("hr"));
    for (const f of FLAGS) {
      const b = node("button");
      b.type = "button";
      b.setAttribute("role", "menuitemcheckbox");
      b.setAttribute("aria-checked", String(now[f.key]));
      b.append(node("b", "", `${f.label}${thisChat && f.key in own ? " ·" : ""}`), node("small", "", f.about));
      b.addEventListener("click", (e) => e.isTrusted && set(f.key, !now[f.key]));
      parts.push(b);
    }
    parts.push(node("hr"));
    const cycle = <K extends "animation" | "density">(key: K, label: string, values: Prefs[K][]) => {
      const b = node("button");
      b.type = "button";
      b.append(node("b", "", `${label}: ${now[key]}`), node("small", "", "Click to change."));
      b.addEventListener("click", (e) => e.isTrusted && set(key, values[(values.indexOf(now[key]) + 1) % values.length]));
      parts.push(b);
    };
    cycle("animation", "Animation", ["off", "subtle", "full"]);
    cycle("density", "Spacing", ["compact", "spacious"]);
    if (thisChat) {
      const reset = node("button");
      reset.type = "button";
      reset.append(node("b", "", "Use the defaults for this chat"));
      reset.addEventListener("click", (e) => {
        if (!e.isTrusted) return;
        for (const k of Object.keys(DEFAULTS) as (keyof Prefs)[]) setPref(k, null, { account: where.account, session: where.session() });
      });
      parts.push(reset);
    }
    menu.replaceChildren(...parts);
  };
  draw();
  return onPrefs(draw);
}
