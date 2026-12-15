// The gallery and playground: every component with its example, editable live,
// in light and dark, at narrow and wide widths, with validation messages and
// diagnostics. It is internal and loaded only when opened. Nothing here is
// real data: system readings are made up and labelled "simulated", and
// privileged actions are off.
import { useEffect, useMemo, useRef, useState } from "react";
import { Page } from "../../components/bits";
import { CATALOG } from "../core/catalog";
import { parseBlock } from "../core/protocol";
import { all, loaded } from "../core/registry";
import type { ComponentDef, Host, PropSpec } from "../core/types";
import { SCENARIOS } from "../examples/scenarios";
import { mountBlock, release, widgetFor } from "../index";
import "../styles/workspace.css";

const PLAY = { account: "playground", message: "play" };

type Item = { id: string; title: string; family: string; about: string; source: string; def?: ComponentDef };

const pretty = (v: unknown) => JSON.stringify(v, null, 1);

/** Prop controls, from the component's own declared props. */
function PropEditor({ def, spec, onChange }: { def: ComponentDef; spec: Record<string, unknown>; onChange: (next: Record<string, unknown>) => void }) {
  const entries = Object.entries(def.props).filter(([, p]) => p.t !== "node" && p.t !== "nodes").slice(0, 24);
  const set = (key: string, value: unknown) => {
    const next = { ...spec };
    if (value === undefined || value === "") delete next[key];
    else next[key] = value;
    onChange(next);
  };
  const field = (key: string, p: PropSpec) => {
    const cur = spec[key];
    if (p.t === "bool") return <input type="checkbox" checked={cur === undefined ? p.d === true : cur === true} onChange={(e) => set(key, e.target.checked)} aria-label={key} />;
    if (p.t === "enum") {
      return (
        <select className="field" value={String(cur ?? p.d ?? "")} onChange={(e) => set(key, e.target.value)} aria-label={key}>
          {p.of?.map((o) => (
            <option key={o}>{o}</option>
          ))}
        </select>
      );
    }
    if (p.t === "num") return <input className="field" type="number" value={cur === undefined ? "" : String(cur)} placeholder={String(p.d ?? "")} min={p.min} max={p.max} onChange={(e) => set(key, e.target.value === "" ? undefined : Number(e.target.value))} aria-label={key} />;
    if (p.t === "str") return <input className="field" value={cur === undefined ? "" : String(cur)} placeholder={String(p.d ?? "")} onChange={(e) => set(key, e.target.value)} aria-label={key} />;
    return (
      <input
        className="field mono"
        defaultValue={cur === undefined ? "" : JSON.stringify(cur)}
        placeholder={p.t === "arr" ? "[ ]" : "JSON"}
        onBlur={(e) => {
          if (!e.target.value.trim()) return set(key, undefined);
          try {
            set(key, JSON.parse(e.target.value));
          } catch {
            e.target.setAttribute("aria-invalid", "true");
          }
        }}
        aria-label={key}
      />
    );
  };
  return (
    <div className="props">
      {entries.map(([key, p]) => (
        <label key={key} className="prop">
          <span>{key}</span>
          {field(key, p)}
        </label>
      ))}
    </div>
  );
}

export function PlaygroundView() {
  const [defs, setDefs] = useState<ComponentDef[] | null>(null);
  const [query, setQuery] = useState("");
  const [family, setFamily] = useState("all");
  const [pick, setPick] = useState("scenario:budget");
  const [text, setText] = useState(SCENARIOS[0].source);
  const [light, setLight] = useState(false);
  const [width, setWidth] = useState<"narrow" | "medium" | "wide">("medium");
  const [sim, setSim] = useState(true);
  const [tick, setTick] = useState(0);
  const stage = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void all().then(setDefs);
    return () => release(PLAY.account);
  }, []);

  const items = useMemo<Item[]>(() => {
    const list: Item[] = SCENARIOS.map((s) => ({ id: `scenario:${s.id}`, title: s.title, family: "scenario", about: s.about, source: s.source }));
    for (const d of defs ?? []) list.push({ id: d.type, title: d.title, family: d.family, about: d.summary, source: pretty({ type: d.type, ...d.example }), def: d });
    return list;
  }, [defs]);
  const families = useMemo(() => ["all", "scenario", ...new Set(Object.values(CATALOG).map((c) => c.family))], []);
  const shown = items.filter((i) => (family === "all" || i.family === family) && `${i.title} ${i.id} ${i.about}`.toLowerCase().includes(query.trim().toLowerCase()));
  const current = items.find((i) => i.id === pick);

  const parsed = useMemo(() => parseBlock(text), [text]);
  const spec = useMemo(() => {
    try {
      const v = JSON.parse(text) as unknown;
      return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
    } catch {
      return null;
    }
  }, [text]);

  // Draw the block; a new spec, theme or data mode replaces the old widget.
  useEffect(() => {
    const where = stage.current;
    if (!where || !parsed.ok) return;
    const host: Host = { account: PLAY.account, session: null, message: PLAY.message, mode: "playground", open: () => {}, canAct: false, simulate: sim };
    const el = mountBlock(host, tick, text, true, true);
    where.replaceChildren(el);
    return () => where.replaceChildren();
  }, [parsed.ok, text, sim, tick]);
  useEffect(() => () => release(PLAY.account), [light, width]);

  const widget = widgetFor({ account: PLAY.account, session: null, message: PLAY.message, mode: "playground", open: () => {}, canAct: false }, tick);
  const issues = parsed.ok ? parsed.doc.issues : [];
  const nodes = parsed.ok ? parsed.doc.nodes : 0;

  return (
    <Page
      title="Playground"
      intro="Every generated-interface component with its example. Edit the JSON or the props and the preview follows. System readings here are made up and labelled so; nothing here can run a command."
    >
      <div className="play">
        <aside className="play-list">
          <input className="field" placeholder="Search components" value={query} onChange={(e) => setQuery(e.target.value)} aria-label="Search components" />
          <select className="field" value={family} onChange={(e) => setFamily(e.target.value)} aria-label="Family">
            {families.map((f) => (
              <option key={f}>{f}</option>
            ))}
          </select>
          <ul>
            {shown.map((i) => (
              <li key={i.id}>
                <button
                  className={i.id === pick ? "on" : ""}
                  onClick={() => {
                    setPick(i.id);
                    setText(i.source);
                  }}
                >
                  <b>{i.title}</b>
                  <small>{i.family}</small>
                </button>
              </li>
            ))}
            {!shown.length && <li className="pin-note">{defs ? "Nothing matches." : "Loading components…"}</li>}
          </ul>
        </aside>
        <section className="play-main">
          <div className="play-bar">
            <div className="seg" role="group" aria-label="Theme">
              <button className={!light ? "on" : ""} onClick={() => setLight(false)}>Dark</button>
              <button className={light ? "on" : ""} onClick={() => setLight(true)}>Light</button>
            </div>
            <div className="seg" role="group" aria-label="Width">
              {(["narrow", "medium", "wide"] as const).map((w) => (
                <button key={w} className={width === w ? "on" : ""} onClick={() => setWidth(w)}>
                  {w}
                </button>
              ))}
            </div>
            <label className="check">
              <input type="checkbox" checked={sim} onChange={(e) => setSim(e.target.checked)} /> Simulated data
            </label>
            <button className="button small" onClick={() => setTick((n) => n + 1)}>Restart</button>
            <button className="button small" onClick={() => widget?.refresh()}>Refresh data</button>
          </div>
          <div className={`play-stage ${width}${light ? " gu-light" : ""}`}>
            <div className="play-tag">{sim ? "Made-up data, shown as such" : "Real data where a widget reads any"}</div>
            {parsed.ok ? <div ref={stage} className="gu-host" /> : <p className="pin-note bad">{parsed.error}</p>}
          </div>
          {current?.def && spec && <PropEditor def={current.def} spec={spec} onChange={(next) => setText(pretty(next))} />}
          <label className="prop block">
            <span>Block ({text.length} characters)</span>
            <textarea className="field mono" spellCheck={false} rows={12} value={text} onChange={(e) => setText(e.target.value)} />
          </label>
          <div className="play-diag" aria-live="polite">
            <h4>Diagnostics</h4>
            <p className={parsed.ok ? "ok" : "bad"}>{parsed.ok ? "The block is valid." : `Not valid: ${parsed.error}`}</p>
            {issues.map((m, i) => (
              <p key={i} className="bad">{m}</p>
            ))}
            <p>
              {nodes} component{nodes === 1 ? "" : "s"} · families loaded: {loaded().join(", ") || "none"} · {(defs ?? []).length} registered ({Object.keys(CATALOG).length} in catalog)
            </p>
            {widget && <details><summary>State</summary><pre>{pretty(widget.store.snapshot())}</pre></details>}
          </div>
        </section>
      </div>
    </Page>
  );
}

