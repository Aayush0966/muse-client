// What every permission card has in common, so a request reads and answers the
// same in the chat (chat/main.ts) and in the sidebar (Sidebar.tsx). A request
// shows in one of them only: in its chat when that is on screen, else in the
// sidebar.

export const ALLOW = "Allow once";
export const DENY = "Don't allow";
export const ALWAYS = "Always allow this tool";
export const SESSION = "Allow this exact command for this session";

/** Alt+A and Alt+D answer the first card. Only the one-time yes has a key:
    anything wider stays a deliberate click. */
export const KEYS = { allow: "Alt A", deny: "Alt D" };

/** A card must have been on screen this long before a key answers it, so a
    keystroke never lands on a question that has only just appeared. */
export const READ_MS = 700;

export function answerKey(e: KeyboardEvent): "allow" | "deny" | null {
  // Only a real key: a script driving the page cannot approve.
  if (!e.isTrusted || e.repeat || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.getModifierState("AltGraph")) return null;
  // By position, as Option+A types a letter of its own on a Mac.
  return e.code === "KeyA" ? "allow" : e.code === "KeyD" ? "deny" : null;
}

/** Whether the card's yes button is really in view: not scrolled away and not
    under a dialog. A key never answers a card you cannot see. */
export function inView(card: Element | null | undefined): boolean {
  const button = card?.querySelector("button");
  if (!button) return false;
  const at = button.getBoundingClientRect();
  return button.contains(document.elementFromPoint(at.left + at.width / 2, at.top + at.height / 2));
}

/** "Expires in 1:32", once it is close enough to matter. */
export function expiry(at: number | null | undefined, now = Date.now()): string {
  if (!at) return "";
  const left = Math.max(0, Math.round(at - now / 1000));
  if (left > 600) return "";
  return `Expires in ${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`;
}
