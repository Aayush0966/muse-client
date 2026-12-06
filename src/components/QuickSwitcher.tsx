import { useEffect, useRef, useState } from "react";
import type { QuickItem } from "../types";

/** Ctrl+K: jump to any account's chat or page tab. Enter picks the first match. */
export function QuickSwitcher({ items, onClose }: { items: QuickItem[]; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const input = useRef<HTMLInputElement | null>(null);
  useEffect(() => input.current?.focus(), []);
  const q = query.trim().toLowerCase();
  const matches = q ? items.filter((i) => `${i.label} ${i.sub}`.toLowerCase().includes(q)) : items;
  const pick = (item: QuickItem | undefined) => {
    if (!item) return;
    item.pick();
    onClose();
  };
  return (
    <div className="quick-overlay" onClick={onClose}>
      <div className="quick-box" onClick={(e) => e.stopPropagation()}>
        <input
          ref={input}
          className="text-input quick-input"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            else if (e.key === "Enter") pick(matches[0]);
          }}
          placeholder="Jump to an account or tab…"
        />
        <div className="quick-list">
          {matches.map((item) => (
            <div key={item.key} className="quick-item" onClick={() => pick(item)}>
              <span className="quick-label">{item.label}</span>
              <span className="quick-sub">{item.sub}</span>
            </div>
          ))}
          {matches.length === 0 && <div className="quick-empty">No matching tab.</div>}
        </div>
      </div>
    </div>
  );
}
