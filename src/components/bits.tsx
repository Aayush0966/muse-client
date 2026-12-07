import { useState, type CSSProperties, type ReactNode } from "react";
import { faviconFor } from "../storage";

/** A Muse's mark: its colour and initial. It breathes while working. */
export function Orb({ name, hue, working, size = 28 }: { name: string; hue: string; working?: boolean; size?: number }) {
  return (
    <span
      className={`orb${working ? " working" : ""}`}
      style={{ "--hue": hue, width: size, height: size, fontSize: size * 0.46 } as CSSProperties}
      aria-hidden="true"
    >
      {name.charAt(0).toUpperCase()}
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
