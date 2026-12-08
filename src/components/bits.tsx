import { createContext, useContext, useState, type CSSProperties, type ReactNode } from "react";
import { faviconFor, hueFor } from "../storage";
import type { Account, MuseActivity } from "../types";

/** Account id -> its Muse's picture. */
export const Avatars = createContext<Record<string, string>>({});

/** A Muse's mark: its picture, or its colour and initial. */
export function Mark({ name, hue, size, account }: { name: string; hue: string; size?: number; account?: string }) {
  const picture = useContext(Avatars)[account ?? ""];
  return (
    <span className="mark" style={{ "--hue": hue, ...(size ? { "--size": `${size}px` } : {}) } as CSSProperties} aria-hidden="true">
      {picture ? <img src={picture} alt="" /> : name.charAt(0).toUpperCase()}
    </span>
  );
}

export function Favicon({ url }: { url: string }) {
  const [broken, setBroken] = useState("");
  const icon = faviconFor(url);
  return icon && broken !== icon ? (
    <img className="favicon" src={icon} alt="" onError={() => setBroken(icon)} />
  ) : (
    <span className="favicon blank" />
  );
}

export function TabActivity({ muses, accounts, compact = false }: {
  muses: MuseActivity[];
  accounts: Account[];
  compact?: boolean;
}) {
  const labels = muses.map((muse) => ({
    ...muse,
    label: `${muse.name || accounts.find((a) => a.id === muse.account_id)?.label || "Muse"} · ${muse.action || "Last here"}`,
  }));
  if (labels.length === 0) return null;
  return (
    <span className="tab-activity" title={labels.map((muse) => muse.label).join("\n")}>
      {(compact ? labels.slice(0, 1) : labels).map((muse) => (
        <span
          key={muse.account_id}
          className={`tab-actor${muse.action ? " working" : ""}`}
          style={{ "--actor-hue": hueFor(accounts, muse.account_id) } as CSSProperties}
        >
          {muse.label}{compact && labels.length > 1 ? ` +${labels.length - 1}` : ""}
        </span>
      ))}
    </span>
  );
}

export function Switch({ on, onChange, label }: { on: boolean; onChange: (on: boolean) => void; label: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      className={`switch${on ? " on" : ""}`}
      onClick={() => onChange(!on)}
    />
  );
}

/** Pick exactly one of a few options. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (value: T) => void;
  label: string;
}) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          className={value === o.value ? "on" : ""}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Page({ title, intro, actions, children }: { title: string; intro: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="page">
      <div className="page-column">
        <header className="page-head">
          <div>
            <h1>{title}</h1>
            <p>{intro}</p>
          </div>
          {actions && <div className="page-actions">{actions}</div>}
        </header>
        {children}
      </div>
    </div>
  );
}
