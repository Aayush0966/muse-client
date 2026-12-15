// Mounting blocks into messages. A block is identified by account,
// conversation, message and position, so redrawing the message (which the
// chat does on every change while Muse types) hands back the same live widget
// instead of building a new one. Widgets whose message left the screen are
// ended; a bounded number are kept so switching chats back and forth is cheap.
import { button, h } from "./dom";
import { parseBlock } from "../core/protocol";
import { ensure } from "../core/registry";
import type { Host, Node } from "../core/types";
import { prefsFor } from "../preferences/prefs";
import { Widget } from "./widget";

type Entry = { hash: string; el: HTMLElement; widget?: Widget; host: Host };
const MOST = 60;
const live = new Map<string, Entry>();

const keyOf = (host: Host, index: number) => `${host.account}|${host.session ?? "main"}|${host.message}|${index}`;

function fnv(text: string): string {
  let a = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    a ^= text.charCodeAt(i);
    a = Math.imul(a, 0x01000193);
  }
  return (a >>> 0).toString(36) + text.length.toString(36);
}

function types(node: Node, into: Set<string>) {
  into.add(node.type);
  for (const child of node.children) types(child, into);
  for (const value of Object.values(node.props)) {
    if (!Array.isArray(value)) continue;
    for (const pane of value) {
      const kids = pane && typeof pane === "object" ? (pane as { children?: unknown }).children : undefined;
      if (Array.isArray(kids)) for (const kid of kids) if (kid && typeof kid === "object" && "type" in kid && "props" in kid) types(kid as Node, into);
    }
  }
}

/** What stands in for a block that cannot be drawn: the text, untouched. */
function fallback(source: string, reason: string): HTMLElement {
  const box = h("details", "gu-fallback");
  const head = h("summary", "", `Interactive block not shown: ${reason}`);
  const pre = h("pre", "", source.slice(0, 6000));
  box.append(head, pre);
  return box;
}

function pending(): HTMLElement {
  const box = h("div", "gu-pending", undefined, { "aria-busy": "true", role: "status" });
  box.append(h("span", "gu-shimmer"), h("span", "", "Preparing an interactive widget…"));
  return box;
}

function plainNote(retry: () => void): HTMLElement {
  const box = h("div", "gu-hidden");
  box.append(h("span", "", "An interactive widget is hidden (Plain text mode)."), button("Show it", "gu-link", (event) => {
    if (event.isTrusted) retry();
  }));
  return box;
}

function make(host: Host, index: number, source: string): Entry {
  const parsed = parseBlock(source);
  const hash = fnv(source);
  if (!parsed.ok) return { hash, el: fallback(source, parsed.error), host };
  const widget = new Widget(parsed.doc, host, { source, index, key: `${host.message}#${index}` });
  const needed = new Set<string>();
  types(parsed.doc.root, needed);
  void ensure(needed)
    .then(() => widget.start())
    .catch((e: unknown) => {
      widget.body.replaceChildren(h("div", "gu-error", `Could not load the components: ${String(e)}`));
    });
  return { hash, el: widget.root, widget, host };
}

function drop(key: string) {
  const entry = live.get(key);
  if (!entry) return;
  live.delete(key);
  entry.widget?.dispose();
  if (!entry.widget) entry.el.remove();
}

/** The element for one `muse-ui` block of a message. Call it each time the
    message is drawn: the same block gives back the same element. */
export function mountBlock(host: Host, index: number, source: string, complete: boolean, force = false): HTMLElement {
  if (!complete) return pending();
  if (!force && prefsFor(host.account, host.session).mode === "plain") {
    const note = plainNote(() => note.replaceWith(mountBlock(host, index, source, true, true)));
    return note;
  }
  const key = keyOf(host, index);
  const hash = fnv(source);
  const have = live.get(key);
  if (have && have.hash === hash) {
    // Most recent last, so the oldest is what goes when there are too many.
    live.delete(key);
    live.set(key, have);
    have.widget?.applyPrefs();
    return have.el;
  }
  drop(key);
  const entry = make(host, index, source);
  live.set(key, entry);
  while (live.size > MOST) drop(live.keys().next().value as string);
  return entry.el;
}

/** The live widget behind a block, to refresh or reset it from outside. */
export function widgetFor(host: Host, index: number): Widget | undefined {
  return live.get(keyOf(host, index))?.widget;
}

/** Keep only the widgets of messages still shown in this conversation. */
export function sweep(account: string, session: string | null, shown: Set<string>) {
  const prefix = `${account}|${session ?? "main"}|`;
  for (const key of [...live.keys()]) {
    if (!key.startsWith(prefix)) continue;
    const message = key.slice(prefix.length, key.lastIndexOf("|"));
    if (!shown.has(message)) drop(key);
  }
}

/** End every widget of one conversation, or of one account, or all. */
export function release(account?: string, session?: string | null) {
  for (const [key, entry] of [...live]) {
    if (account !== undefined && entry.host.account !== account) continue;
    if (session !== undefined && (entry.host.session ?? "main") !== (session ?? "main")) continue;
    drop(key);
  }
}

/** Widgets of the page, for diagnostics. */
export const liveCount = () => live.size;
