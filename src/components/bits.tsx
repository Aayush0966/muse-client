import { createContext, useContext, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { faviconFor, hueFor, shortUrl } from "../storage";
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
    <span className="favicon blank" aria-hidden="true">{shortUrl(url).charAt(0)}</span>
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

function Sections({ sections }: { sections: { id: string; name: string }[] }) {
  const nav = useRef<HTMLElement>(null);
  const [at, setAt] = useState(sections[0].id);
  useEffect(() => {
    const page = nav.current?.closest(".page");
    if (!page) return;
    // The last section whose top has passed the upper third; at the very
    // bottom, the last one, which may be too short to get there.
    const follow = () => {
      const { top, height } = page.getBoundingClientRect();
      const end = page.scrollTop > 0 && page.scrollTop + page.clientHeight >= page.scrollHeight - 2;
      const passed = sections.filter((s) => (document.getElementById(s.id)?.getBoundingClientRect().top ?? Infinity) <= top + height / 3);
      setAt((end ? sections[sections.length - 1] : (passed[passed.length - 1] ?? sections[0])).id);
    };
    page.addEventListener("scroll", follow, { passive: true });
    return () => page.removeEventListener("scroll", follow);
  }, [sections]);
  // Across the top, the strip scrolls too: keep the current name in sight.
  useEffect(() => {
    const here = nav.current?.querySelector<HTMLElement>("[aria-current=true]");
    if (here) nav.current!.scrollLeft = here.offsetLeft - (nav.current!.clientWidth - here.offsetWidth) / 2;
  }, [at]);
  return (
    <nav ref={nav} className="sections" aria-label="Sections">
      {sections.map((s) => (
        <button key={s.id} type="button" aria-current={s.id === at} onClick={() => document.getElementById(s.id)?.scrollIntoView({ behavior: "smooth" })}>
          {s.name}
        </button>
      ))}
    </nav>
  );
}

/** `sections` (element id and name) adds a list that jumps between them. */
export function Page({ title, intro, actions, sections, children }: {
  title: string;
  intro: string;
  actions?: ReactNode;
  sections?: { id: string; name: string }[];
  children: ReactNode;
}) {
  return (
    <div className="page">
      <div className={`page-column${sections ? " with-sections" : ""}`}>
        <header className="page-head">
          <div>
            <h1>{title}</h1>
            <p>{intro}</p>
          </div>
          {actions && <div className="page-actions">{actions}</div>}
        </header>
        {sections ? (
          <>
            <Sections sections={sections} />
            <div className="page-sections">{children}</div>
          </>
        ) : (
          children
        )}
      </div>
    </div>
  );
}
