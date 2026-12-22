import { useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";

export type Command = { key: string; label: string; hint: string; icon: ReactNode; run: () => void };

/** Ctrl+K: one list for every tab, screen and action. */
export function Palette({
  commands,
  openUrl,
  onClose,
}: {
  commands: Command[];
  openUrl: (url: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const q = query.trim().toLowerCase();
  const matches = commands.filter((c) => q.split(/\s+/).every((word) => `${c.label} ${c.hint}`.toLowerCase().includes(word)));
  if (/^\S+\.\S+$/.test(q)) {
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
          placeholder="Search tabs, tools and actions"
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
