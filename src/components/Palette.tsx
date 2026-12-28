import { useEffect, useRef, useState, type ReactNode } from "react";
import { useCommand } from "../hooks";
import { openChat, type Chats, type Destinations } from "../views/Board";
import { Icon } from "./icons";

export type Command = { key: string; label: string; hint: string; icon: ReactNode; run: () => void };

/** Ctrl+K: one list for every tab, screen and action. */
export function Palette({
  commands, accounts, show, openFlow,
  openUrl,
  onClose,
}: {
  commands: Command[];
  openFlow: (id: string) => void;
  openUrl: (url: string) => void;
  onClose: () => void;
} & Destinations) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const [chats] = useCommand<Chats>("desk_chats", { previews: false });
  const [flows] = useCommand<[string, string][]>("workflow_titles", {}, "workflow://changed");
  const q = query.trim().toLowerCase();
  const words = q.split(/\s+/);
  const hits = (label: string, hint: string) => {
    const text = (label + " " + hint).toLowerCase();
    return words.every(word => text.includes(word));
  };
  const matches = commands.filter(c => hits(c.label, c.hint));
  // Bound the number of DOM nodes even for thousands of cached titles.
  for (const { id, label } of accounts) {
    const hint = "Chat · " + label;
    for (const chat of chats?.[id] ?? []) {
      if (matches.length >= 60) break;
      if (hits(chat.title, hint)) matches.push({
        key: JSON.stringify([id, chat.session]), label: chat.title, hint, icon: <Icon name="chat" />,
        run: () => void openChat(id, chat.session, show).catch(console.error),
      });
    }
  }
  for (const [id, label] of flows ?? []) {
    if (matches.length >= 80) break;
    if (hits(label, "Workflow")) matches.push({
      key: "flow:" + id, label, hint: "Workflow", icon: <Icon name="workflows" />, run: () => openFlow(id),
    });
  }
  if (!matches.length && /^\S+\.\S+$/.test(q)) {
    matches.unshift({ key: "url", label: `Open ${query.trim()}`, hint: "New tab", icon: <Icon name="plus" />, run: () => openUrl(query.trim()) });
  }
  const at = Math.min(index, matches.length - 1);
  useEffect(() => {
    list.current?.children[at]?.scrollIntoView({ block: "nearest" });
  }, [at]);
  const pick = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };
  return (
    <div className="overlay" onClick={onClose}>
      <div className="dialog palette" role="dialog" aria-label="Go to anything" onClick={(e) => e.stopPropagation()}>
        <input
          className="field"
          autoFocus
          value={query}
          placeholder="Search accounts, chats, workflows and tabs"
          onChange={(e) => {
            setQuery(e.target.value);
            setIndex(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            else if (e.key === "Enter") pick(matches[at]);
            else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              const step = e.key === "ArrowDown" ? 1 : -1;
              setIndex((at + step + matches.length) % Math.max(matches.length, 1));
            }
          }}
        />
        <div className="palette-list" role="listbox" ref={list}>
          {matches.map((c, i) => (
            <button key={c.key} role="option" aria-selected={i === at} className={i === at ? "on" : ""} onMouseMove={() => setIndex(i)} onClick={() => pick(c)}>
              <span className="palette-icon">{c.icon}</span>
              <span className="palette-label">{c.label}</span>
              <small>{c.hint}</small>
            </button>
          ))}
          {matches.length === 0 && <p className="empty">Nothing matches “{query}”.</p>}
        </div>
      </div>
    </div>
  );
}
