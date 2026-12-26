import { createContext, useContext, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { faviconFor, gemFor, hueFor, shortUrl } from "../storage";
import type { Account, MuseActivity } from "../types";

/** Account id -> its Muse's picture. */
export const Avatars = createContext<Record<string, string>>({});

/** A Muse's mark: its picture, or its gem. */
export function Mark({ name, hue, size, account }: { name: string; hue: string; size?: number; account?: string }) {
  const picture = useContext(Avatars)[account ?? ""];
  return (
    <span className="mark" title={name} style={{ "--hue": hue, "--gem": gemFor(hue), ...(size ? { "--size": `${size}px` } : {}) } as CSSProperties} aria-hidden="true">
      {picture && <img src={picture} alt="" />}
    </span>
  );
}

export function Favicon({ url }: { url: string }) {
  const [broken, setBroken] = useState("");
  const icon = faviconFor(url);
  return icon && broken !== icon ? (
    <img className="favicon" src={icon} alt="" onError={() => setBroken(icon)} />
  ) : (
    <span className="favicon blank" aria-hidden="true">{shortUrl(url).charAt(0) || "+"}</span>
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

/** The names of a page's sections; the picked one is on screen. */
function Sections({ sections, at, onPick }: { sections: { id: string; name: string }[]; at: string; onPick: (id: string) => void }) {
  const nav = useRef<HTMLElement>(null);
  // Across the top, the strip scrolls: keep the current name in sight.
  useEffect(() => {
    const here = nav.current?.querySelector<HTMLElement>("[aria-current=true]");
    if (here) nav.current!.scrollLeft = here.offsetLeft - (nav.current!.clientWidth - here.offsetWidth) / 2;
  }, [at]);
  return (
    <nav ref={nav} className="sections" aria-label="Sections">
      {sections.map((s) => (
        <button key={s.id} type="button" aria-current={s.id === at} onClick={() => onPick(s.id)}>
          {s.name}
        </button>
      ))}
    </nav>
  );
}

/** `sections` shows one part of the page at a time, picked from a list. */
export function Page({ title, intro, actions, sections, section, onSection, children }: {
  title: string;
  intro?: string;
  actions?: ReactNode;
  /** `later`: made when first opened, because it asks a Muse's computer. */
  sections?: { id: string; name: string; content: ReactNode; later?: boolean }[];
  /** The section on screen, when whoever uses the page keeps track of it. */
  section?: string;
  onSection?: (id: string) => void;
  children?: ReactNode;
}) {
  const [own, setOwn] = useState(sections?.[0].id ?? "");
  const at = section && sections?.some((s) => s.id === section) ? section : own;
  const seen = useRef(new Set<string>());
  seen.current.add(at);
  return (
    <div className="page">
      <div className={`page-column${sections ? " with-sections" : ""}`}>
        <header className="page-head">
          <div>
            <h1>{title}</h1>
            {intro && <p>{intro}</p>}
          </div>
          {actions && <div className="page-actions">{actions}</div>}
        </header>
        {sections ? (
          <>
            <Sections sections={sections} at={at} onPick={onSection ?? setOwn} />
            {/* All stay mounted: a pairing or an update goes on out of sight. */}
            {sections.map((s) => (
              <div key={s.id} className="page-sections" hidden={s.id !== at}>
                {(!s.later || seen.current.has(s.id)) && s.content}
              </div>
            ))}
          </>
        ) : (
          children
        )}
      </div>
    </div>
  );
}
