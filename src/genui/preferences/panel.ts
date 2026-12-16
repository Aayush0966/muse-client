// The "Display" menu in the chat: reply styles, for this chat only.
// Changing one redraws what is already there; it never asks Muse to write
// anything again. Minimal turns everything off, Balanced leaves the feature
// switches as they are, and Interactive turns everything on.
import { MODES, onPrefs, prefsFor, setPref, type Prefs } from "./prefs";

type Where = { account: string; session: () => string | null };

/** The only modes the menu offers. */
const PANEL_MODES = MODES.filter((m) => m.id === "auto" || m.id === "minimal" || m.id === "balanced" || m.id === "interactive");

/** The feature switches Minimal turns off and Interactive turns on. */
const FLAGS: ("autoCharts" | "learning" | "live" | "persist" | "html")[] = ["autoCharts", "learning", "live", "persist", "html"];

function node<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text?: string): HTMLElementTagNameMap[K] {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

export function mountPrefsPanel(menu: HTMLElement, where: Where): () => void {
  const draw = () => {
    const scope = { account: where.account, session: where.session() };
    const now: Prefs = prefsFor(where.account, where.session());
    const set = <K extends keyof Prefs>(k: K, v: Prefs[K]) => setPref(k, v, scope);
    const parts: HTMLElement[] = [];

    for (const m of PANEL_MODES) {
      const b = node("button");
      b.type = "button";
      b.setAttribute("role", "menuitemradio");
      b.setAttribute("aria-checked", String(now.mode === m.id));
      b.append(node("b", "", m.label), node("small", "", m.about));
      b.addEventListener("click", (e) => {
        if (!e.isTrusted) return;
        set("mode", m.id);
        if (m.id === "interactive") for (const f of FLAGS) set(f, true);
        if (m.id === "minimal") for (const f of FLAGS) set(f, false);
      });
      parts.push(b);
    }
    menu.replaceChildren(...parts);
  };
  draw();
  return onPrefs(draw);
}
