// How the user wants replies to look. Stored on this computer: one global set,
// and a partial override per conversation. Changing one redraws what is
// already there; it never asks Muse to write anything again.

export type Mode = "auto" | "minimal" | "balanced" | "visual" | "interactive" | "detailed" | "plain";
export type Prefs = {
  mode: Mode;
  /** CSS transitions: none, short, or the full set. */
  animation: "off" | "subtle" | "full";
  /** Muse may chart numbers without being asked. */
  autoCharts: boolean;
  /** Quizzes and flashcards for learning questions. */
  learning: boolean;
  /** Live system widgets refresh on their own. */
  live: boolean;
  /** Widgets keep their values between visits. */
  persist: boolean;
  /** Sandboxed custom HTML visualisations. */
  html: boolean;
  density: "compact" | "spacious";
};

export const DEFAULTS: Prefs = {
  mode: "balanced",
  animation: "subtle",
  autoCharts: true,
  learning: true,
  live: true,
  persist: true,
  html: true,
  density: "compact",
};

export const MODES: { id: Mode; label: string; about: string }[] = [
  { id: "auto", label: "Auto", about: "Muse picks the style that fits each reply." },
  { id: "minimal", label: "Minimal", about: "The shortest useful answer. Everything is turned off." },
  { id: "balanced", label: "Balanced", about: "Concise text, with visuals where they help." },
  { id: "visual", label: "Visual", about: "Diagrams and charts first." },
  { id: "interactive", label: "Interactive", about: "Controls and mini apps first. Everything is turned on." },
  { id: "detailed", label: "Detailed", about: "Full explanations with visuals." },
  { id: "plain", label: "Plain text", about: "No generated interfaces." },
];

const GLOBAL = "muse-client.genui.prefs";
const mine = (account: string, session: string | null) => `${GLOBAL}.${account}.${session ?? "main"}`;
const listeners = new Set<() => void>();
let revision = 0;

function read(key: string): Partial<Prefs> {
  try {
    const raw = JSON.parse(localStorage.getItem(key) ?? "{}") as Record<string, unknown>;
    const out: Partial<Prefs> = {};
    if (MODES.some((m) => m.id === raw.mode)) out.mode = raw.mode as Mode;
    if (raw.animation === "off" || raw.animation === "subtle" || raw.animation === "full") out.animation = raw.animation;
    if (raw.density === "compact" || raw.density === "spacious") out.density = raw.density;
    for (const flag of ["autoCharts", "learning", "live", "persist", "html"] as const) if (typeof raw[flag] === "boolean") out[flag] = raw[flag] as boolean;
    return out;
  } catch {
    return {};
  }
}

/** What applies in this conversation. */
export function prefsFor(account: string, session: string | null): Prefs {
  return { ...DEFAULTS, ...read(GLOBAL), ...read(mine(account, session)) };
}

export const overrides = (account: string, session: string | null): Partial<Prefs> => read(mine(account, session));
export const globals = (): Prefs => ({ ...DEFAULTS, ...read(GLOBAL) });

/** Change one setting globally, or only for one conversation. `null` clears an override. */
export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K] | null, scope?: { account: string; session: string | null }) {
  const where = scope ? mine(scope.account, scope.session) : GLOBAL;
  const now = read(where) as Record<string, unknown>;
  if (value === null) delete now[key];
  else now[key] = value;
  try {
    localStorage.setItem(where, JSON.stringify(now));
  } catch {
    // Storage full: the change lasts until the page closes.
  }
  revision++;
  for (const fn of listeners) fn();
}

export function onPrefs(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Another window changed them. */
if (typeof window !== "undefined") {
  window.addEventListener("storage", (event) => {
    if (event.key?.startsWith(GLOBAL)) {
      revision++;
      for (const fn of listeners) fn();
    }
  });
}

/** Changes whenever any preference does, so a drawn message knows to redraw. */
export const prefsRevision = () => revision;

const STYLE: Record<Mode, string> = {
  auto: "Reply style: auto. Choose the style that fits this reply: an interactive calculator, controls or mini app when the user would change values or explore; a detailed explanation with a visual when teaching something complex; a chart or diagram when numbers or structure carry the point; otherwise concise plain text. Do not force a widget onto a simple answer.",
  minimal: "Reply style: minimal. The shortest useful answer. Use a muse-ui block only when it replaces words.",
  balanced: "Reply style: balanced. Concise text; add a muse-ui block where it clearly helps.",
  visual: "Reply style: visual. Prefer diagrams, charts and timelines over paragraphs.",
  interactive: "Reply style: interactive. Prefer calculators, controls and mini apps the user can change without asking again.",
  detailed: "Reply style: detailed. Full explanations, each with the visual that suits it.",
  plain: "Reply style: plain text only. Do not write muse-ui blocks or HTML widgets.",
};

/** The instruction that goes with a message. It rides on every message, so
    the agent always knows the current style even after compaction, a new
    session, or a switch made mid-chat; the first message after a change
    says so explicitly. It travels in a block the app hides from the chat. */
export function styleNote(account: string, session: string | null): string | null {
  const p = prefsFor(account, session);
  const extra = [
    !p.autoCharts && p.mode !== "plain" ? "Do not add charts unless asked." : "",
    !p.learning && p.mode !== "plain" ? "Do not add quizzes unless asked." : "",
    !p.html && p.mode !== "plain" ? "Custom HTML widgets are off; use muse-ui only." : "",
  ].filter(Boolean);
  const text = [STYLE[p.mode], ...extra].join(" ");
  const key = `muse-client.genui.told.${account}.${session ?? "main"}`;
  let told: string | null = null;
  try {
    told = localStorage.getItem(key);
  } catch {
    // Treat as never told.
  }
  const changed = told !== null && told !== text;
  const lead = changed ? `Reply style changed. The user just switched display style; use this from now on. ` : "";
  return `<muse-app-mode>\n${lead}${text}\n</muse-app-mode>`;
}

/** The note went with a message that was sent. */
export function noteSent(account: string, session: string | null) {
  const p = prefsFor(account, session);
  const extra = [
    !p.autoCharts && p.mode !== "plain" ? "Do not add charts unless asked." : "",
    !p.learning && p.mode !== "plain" ? "Do not add quizzes unless asked." : "",
    !p.html && p.mode !== "plain" ? "Custom HTML widgets are off; use muse-ui only." : "",
  ].filter(Boolean);
  try {
    localStorage.setItem(`muse-client.genui.told.${account}.${session ?? "main"}`, [STYLE[p.mode], ...extra].join(" "));
  } catch {
    // Not remembered: the note goes again next time.
  }
}
