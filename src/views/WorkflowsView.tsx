import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Mark, Segmented } from "../components/bits";
import { FlowLine, FlowMap } from "../components/FlowMap";
import { Icon } from "../components/icons";
import { RunAsk, useRun } from "../components/RunBits";
import { useCommand, useLook, useTauriEvent } from "../hooks";
import { hueFor } from "../storage";
import type { Account, TabStatus } from "../types";
import { isOver, RUN_WORDS, took, when, type Listed, type Problem, type Run, type RunLine, type Taping, type Visit, type Workflow } from "../workflow";
import { changeNote, EditPanel, emptyWorkflow } from "./WorkflowEditor";

/** What is open: nothing (the library), a workflow, one of its runs, or a
    draft that is not saved yet. */
export type Desk = { flow?: string; run?: string; draft?: Workflow; inputs?: Record<string, string>; why?: string; edit?: boolean };

type Shared = {
  accounts: Account[];
  tabs: TabStatus[];
  activeId: string;
  onDesk: (desk: Desk) => void;
  onShow: (tabId: string, accountId: string) => void;
  onUrl: (url: string) => void;
  /** Go to the page a run works in. */
  onHelp: (run: Run) => void;
};

const signedIn = (tabs: TabStatus[], id: string) => tabs.some((t) => t.kind === "chat" && t.account_id === id && t.signed_in);
const nameIn = (accounts: Account[], tabs: TabStatus[], id: string) =>
  tabs.find((t) => t.kind === "chat" && t.account_id === id)?.muse_name || accounts.find((a) => a.id === id)?.label || "Muse";

export function WorkflowsView({ desk, ...shared }: Shared & { desk: Desk }) {
  const [flows, reread] = useCommand<Listed[]>("workflow_list", {}, "workflow://changed");
  const again = useRef(0);
  // A run that ended is in the list from then on.
  useTauriEvent<Run>("workflow://run", (r) => {
    if (!isOver(r.status)) return;
    window.clearTimeout(again.current);
    again.current = window.setTimeout(() => void reread(), 200);
  });
  if (!flows) return null;
  const flow = flows.find((f) => f.id === desk.flow);
  if (desk.draft || flow) return <DeskView key={desk.draft ? `draft-${desk.draft.id}` : desk.flow} {...shared} desk={desk} flow={flow} />;
  return <Library {...shared} flows={flows} />;
}

// ---------------------------------------------------------- the library ----

function Library({ flows: saved, ...shared }: Shared & { flows: Listed[] }) {
  const { onDesk } = shared;
  const [making, setMaking] = useState(false);
  const [showPersonal, setShowPersonal] = useState(false);
  const flows = saved.filter(f => (f.made_by !== "muse") === showPersonal);
  const [history] = useCommand<RunLine[]>("workflow_runs", { workflow: null }, "workflow://changed");
  const runs = history?.filter(run => flows.some(f => f.id === run.workflow));
  return (
    <div className="page">
      <div className="page-column flows">
        <header className="page-head">
          <div>
            <h1>Workflows</h1>
            <p>Show Muse something once, then run it whenever you like. You can read and change every step.</p>
          </div>
          {!making && <button className="button primary large" onClick={() => setMaking(true)}>New workflow</button>}
        </header>
        {saved.some(f => f.made_by !== "muse") && (
          <div className="segmented">
            <button className={showPersonal ? "" : "on"} aria-pressed={!showPersonal} onClick={() => setShowPersonal(false)}>Made by Muse</button>
            <button className={showPersonal ? "on" : ""} aria-pressed={showPersonal} onClick={() => setShowPersonal(true)}>My workflows</button>
          </div>
        )}
        {making && <Make {...shared} onClose={() => setMaking(false)} />}
        <div className="list">
          {flows.map((f) => {
            const last = f.last_run;
            return (
              <article key={f.id} className="flow-row">
                <button className="flow-open" onClick={() => onDesk({ flow: f.id })}>
                  <span className="flow-words">
                    <strong>{f.name}</strong>
                    <span>{f.about}</span>
                    <small>
                      {last ? <><i className={`run-dot ${last.status}`} />{`${RUN_WORDS[last.status]}, ${when(last.ended || last.started)}`}</> : "Not run yet"}
                    </small>
                  </span>
                  <FlowLine flow={f} />
                </button>
              </article>
            );
          })}
          {flows.length === 0 && <p className="flow-none">Ask Muse to create a workflow with New workflow.</p>}
        </div>
        {runs && runs.length > 0 && (
          <section className="group">
            <h2>Recent runs</h2>
            <div className="list">{runs.slice(0, 12).map((r) => <RunRow key={r.id} run={r} named onOpen={() => onDesk({ flow: r.workflow, run: r.id })} />)}</div>
          </section>
        )}
      </div>
    </div>
  );
}

function RunRow({ run, named, on, onOpen }: { run: RunLine; named?: boolean; on?: boolean; onOpen: () => void }) {
  const given = Object.values(run.inputs).filter(Boolean).join(", ");
  return (
    <button className={`run-row${on ? " on" : ""}`} aria-current={on} onClick={onOpen}>
      <i className={`run-dot ${run.status}`} />
      <span>
        <strong>{named ? run.name : RUN_WORDS[run.status]}{named && given && <em>{given}</em>}</strong>
        <small>{run.message.split("\n")[0] || (named ? RUN_WORDS[run.status] : given)}</small>
      </span>
      <time>{when(run.started)}{run.ended > 0 && <small>{took(run.started, run.ended)}</small>}</time>
    </button>
  );
}

/** Three ways to a new workflow: show it, say it, or build it. */
function Make({ accounts, tabs, activeId, onDesk, onShow, onClose }: Shared & { onClose: () => void }) {
  const [url, setUrl] = useState("");
  const [wish, setWish] = useState("");
  const [busy, setBusy] = useState<"" | "show" | "say">("");
  const [problem, setProblem] = useState("");
  const muse = nameIn(accounts, tabs, activeId);
  const can = signedIn(tabs, activeId);
  async function show() {
    if (!url.trim() || busy) return;
    setBusy("show");
    setProblem("");
    try {
      const address = /^[a-z]+:\/\//i.test(url.trim()) ? url.trim() : `https://${url.trim()}`;
      const taping = await invoke<Taping>("workflow_record_start", { account: activeId, url: address });
      onShow(taping.tab, activeId);
    } catch (e) {
      setProblem(`The recording did not start: ${e}`);
      setBusy("");
    }
  }
  async function say() {
    if (!wish.trim() || busy) return;
    setBusy("say");
    setProblem("");
    try {
      const made = await invoke<Workflow>("workflow_change", { workflow: emptyWorkflow(), wish: `Make this new workflow, and give it a name: ${wish}`, account: activeId });
      onDesk({ draft: { ...made, id: "", version: 0, made_by: "muse" }, edit: true });
    } catch (e) {
      setProblem(`${muse} did not make it: ${e}`);
      setBusy("");
    }
  }
  return (
    <section className="make">
      <button className="icon-button make-close" onClick={onClose} aria-label="Close" title="Close"><Icon name="close" size={14} /></button>
      <form onSubmit={(e) => { e.preventDefault(); void show(); }}>
        <h2>Show it once</h2>
        <p>Do it yourself in a page. Each click and each field becomes a step. Passwords are never kept.</p>
        <div className="make-line">
          <input className="field" autoFocus value={url} placeholder="Address to start at" aria-label="Address to start at" spellCheck={false} onChange={(e) => setUrl(e.target.value)} />
          <button className="button primary" disabled={!url.trim() || !!busy}>{busy === "show" ? "Opening…" : "Record"}</button>
        </div>
      </form>
      <form onSubmit={(e) => { e.preventDefault(); void say(); }}>
        <h2>Say it</h2>
        <p>{can ? `${muse} writes the steps. You read them before anything is saved.` : `Sign in to ${muse} to have it write the steps.`}</p>
        <div className="make-line">
          <input className="field" value={wish} disabled={!can} placeholder="Every step, in your words" aria-label="What it should do" onChange={(e) => setWish(e.target.value)} />
          <button className="button" disabled={!wish.trim() || !!busy || !can}>{busy === "say" ? "Writing…" : "Write it"}</button>
        </div>
        {busy === "say" && <div className="thread busy" />}
      </form>
      <button className="link-button" onClick={() => onDesk({ draft: emptyWorkflow(), edit: true })}>Or build it step by step</button>
      {problem && <p className="error" role="alert">{problem}</p>}
    </section>
  );
}

// ----------------------------------------------------- one workflow open ----

type Mode = "run" | "edit" | "history";

function DeskView({ desk, flow, ...shared }: Shared & { desk: Desk; flow?: Listed }) {
  const { accounts, tabs, activeId, onDesk, onUrl, onHelp } = shared;
  const [mode, setMode] = useState<Mode>(desk.edit || desk.draft ? "edit" : "run");
  const [draft, setDraft] = useState<Workflow | null>(desk.draft ?? null);
  const [past, setPast] = useState<Workflow[]>([]);
  const [problems, setProblems] = useState<Problem[]>([]);
  const [picked, setPicked] = useState<string | null>(null);
  const [replay, setReplay] = useState(0);
  const [failure, setFailure] = useState("");
  const [saving, setSaving] = useState(false);
  const run = useRun(mode === "edit" ? null : (desk.run ?? null));
  const shown = mode === "edit" ? (draft ?? flow!) : (run?.flow ?? flow ?? draft!);
  const account = run?.account || activeId;
  const hue = hueFor(accounts, account);
  const muse = nameIn(accounts, tabs, account);
  useEffect(() => {
    if (desk.run) setMode((m) => (m === "edit" ? "run" : m));
    setPicked(null);
  }, [desk.run]);

  const text = JSON.stringify(shown);
  useEffect(() => {
    if (mode !== "edit") return;
    const timer = window.setTimeout(() => void invoke<Problem[]>("workflow_check", { workflow: JSON.parse(text) as Workflow }).then(setProblems).catch(console.error), 200);
    return () => window.clearTimeout(timer);
  }, [text, mode]);

  const edit = (next: Workflow) => {
    setPast((p) => [...p.slice(-60), draft ?? flow!]);
    setDraft(next);
  };
  const changed = !!draft && (!flow || JSON.stringify(draft) !== JSON.stringify(bare(flow)));
  async function save() {
    if (!draft || saving) return;
    setSaving(true);
    setFailure("");
    try {
      const saved = await invoke<Workflow>("workflow_save", { workflow: draft, note: changeNote(flow, draft) });
      onDesk({ flow: saved.id });
      setDraft(null);
      setPast([]);
      setMode("run");
    } catch (e) {
      setFailure(`It was not saved: ${e}`);
    }
    setSaving(false);
  }
  const page = () => run && onHelp(run);

  return (
    <div className="desk">
      <FlowMap
        flow={shown}
        run={run}
        replay={replay}
        gem={<Mark name={muse} hue={hue} size={62} account={account} />}
        hue={hue}
        picked={picked}
        problems={mode === "edit" ? problems : []}
        onPick={setPicked}
        ask={run?.waiting ? <RunAsk run={run} onPage={page} /> : undefined}
      />
      <header className="desk-head">
        <button className="icon-button" onClick={() => onDesk({})} aria-label="All workflows" title="All workflows"><Icon name="back" /></button>
        <div>
          <h1>{shown.name || "New workflow"}</h1>
          {run && mode !== "edit" ? <p>{[...Object.values(run.inputs).filter(Boolean), run.by === "muse" ? `started by ${muse}` : ""].filter(Boolean).join(", ")}</p> : <p>{shown.about}</p>}
        </div>
      </header>
      <aside className="desk-side" style={{ "--hue": hue } as CSSProperties}>
        {flow && (
          <Segmented<Mode>
            label="What to do with it"
            value={mode}
            options={[{ value: "run", label: "Run" }, { value: "edit", label: "Edit" }, { value: "history", label: "History" }]}
            onChange={(m) => {
              setMode(m);
              setPicked(null);
              if (m === "edit") {
                if (desk.run) onDesk({ flow: flow.id });
                setDraft((d) => d ?? bare(flow));
              }
            }}
          />
        )}
        {mode === "run" && flow && (
          run ? (
            <RunPanel run={run} picked={picked} onPick={setPicked} onPage={page} onUrl={onUrl} onReplay={() => setReplay((n) => n + 1)} onDesk={onDesk} />
          ) : (
            <StartPanel key={flow.version} {...shared} flow={flow} desk={desk} />
          )
        )}
        {mode === "edit" && (
          <>
            <div className="desk-scroll">
              <EditPanel flow={shown} picked={picked} problems={problems} account={activeId} muse={signedIn(tabs, activeId) ? nameIn(accounts, tabs, activeId) : null} onPick={setPicked} onChange={edit} />
            </div>
            <footer className="desk-foot">
              {failure && <p className="error" role="alert">{failure}</p>}
              {problems.length > 0 && (
                <button className="link-button" onClick={() => setPicked(problems[0].step)}>
                  {problems.length === 1 ? "One thing to put right" : `${problems.length} things to put right`}
                </button>
              )}
              <div>
                <button className="button primary" disabled={!changed || saving} onClick={() => void save()}>{saving ? "Saving…" : "Save"}</button>
                <button className="icon-button" disabled={!past.length} title="Undo" aria-label="Undo" onClick={() => {
                  setDraft(past[past.length - 1]);
                  setPast(past.slice(0, -1));
                }}><Icon name="undo" /></button>
                <button className="button quiet" onClick={() => {
                  if (!flow) return onDesk({});
                  setDraft(null);
                  setPast([]);
                  setMode("run");
                }}>{changed ? "Discard" : "Close"}</button>
              </div>
            </footer>
          </>
        )}
        {mode === "history" && flow && <HistoryPanel flow={flow} run={desk.run} onDesk={onDesk} />}
      </aside>
    </div>
  );
}

/** Without what only the list adds. */
function bare(flow: Listed): Workflow {
  const { problems: _p, last_run: _l, ...rest } = flow;
  return rest;
}

/** What it asks for, then Run. */
function StartPanel({ accounts, tabs, activeId, flow, desk, onDesk }: Shared & { flow: Listed; desk: Desk }) {
  const [given, setGiven] = useState<Record<string, string>>(() =>
    Object.fromEntries(flow.inputs.map((i) => [i.name, desk.inputs?.[i.name] ?? (i.kind === "secret" ? "" : (flow.last_run?.inputs[i.name] || i.default || (i.kind === "choice" ? (i.options[0] ?? "") : "")))])),
  );
  const [who, setWho] = useState(activeId);
  const [problem, setProblem] = useState("");
  const [starting, setStarting] = useState(false);
  const [notices] = useCommand<string[]>("workflow_ready", { id: flow.id, account: who }, "tabs://changed");
  const missing = flow.inputs.some((i) => i.required && !given[i.name]?.trim());
  async function start() {
    if (starting) return;
    setStarting(true);
    setProblem("");
    try {
      const run = await invoke<string>("workflow_start", { id: flow.id, inputs: given, account: who });
      onDesk({ flow: flow.id, run });
    } catch (e) {
      setProblem(String(e));
      setStarting(false);
    }
  }
  return (
    <form className="desk-scroll start" onSubmit={(e) => { e.preventDefault(); void start(); }}>
      {desk.why && <p className="edit-note">{desk.why}</p>}
      {flow.inputs.map((i) => (
        <label key={i.name} className="edit-row">
          <span>{i.label || i.name}{!i.required && <em> (optional)</em>}</span>
          {i.kind === "choice" ? (
            <select className="field" value={given[i.name]} onChange={(e) => setGiven({ ...given, [i.name]: e.target.value })}>
              {i.options.map((o) => <option key={o}>{o}</option>)}
            </select>
          ) : (
            <input
              className="field"
              type={i.kind === "secret" ? "password" : "text"}
              inputMode={i.kind === "number" ? "numeric" : undefined}
              autoComplete="off"
              spellCheck={false}
              value={given[i.name] ?? ""}
              onChange={(e) => setGiven({ ...given, [i.name]: e.target.value })}
            />
          )}
          {i.hint && <small>{i.hint}</small>}
        </label>
      ))}
      {accounts.length > 1 && (
        <div className="edit-row">
          <span>Who runs it</span>
          <Segmented label="Who runs it" value={who} options={accounts.map((a) => ({ value: a.id, label: nameIn(accounts, tabs, a.id) }))} onChange={setWho} />
        </div>
      )}
      {flow.problems.map((p) => <p key={`${p.step}${p.text}`} className="error">{p.text}</p>)}
      {(notices ?? []).map((n) => <p key={n} className="edit-note notice">{n}</p>)}
      <button className="button primary large" disabled={missing || starting || flow.problems.length > 0}>{starting ? "Starting…" : "Run"}</button>
      {problem && <p className="error" role="alert">{problem}</p>}
      {flow.last_run && (
        <button type="button" className="link-button" onClick={() => onDesk({ flow: flow.id, run: flow.last_run!.id })}>
          {`Last run ${when(flow.last_run.started)}: ${RUN_WORDS[flow.last_run.status].toLowerCase()}`}
        </button>
      )}
    </form>
  );
}

/** The page the run works in, as it looks now. */
function PagePicture({ run, onPage }: { run: Run; onPage: () => void }) {
  const live = !isOver(run.status) && !!run.tab;
  const picture = useLook(live ? "workflow_look" : null, { run: run.id });
  if (!live) return null;
  return (
    <button className="run-page" onClick={onPage} title="Open the page">
      {picture ? <img src={picture} alt="The page it works in" /> : <span>Opening the page…</span>}
    </button>
  );
}

function RunPanel({ run, picked, onPick, onPage, onUrl, onReplay, onDesk }: {
  run: Run;
  picked: string | null;
  onPick: (step: string | null) => void;
  onPage: () => void;
  onUrl: (url: string) => void;
  onReplay: () => void;
  onDesk: (desk: Desk) => void;
}) {
  const over = isOver(run.status);
  const list = useRef<HTMLOListElement>(null);
  const top = useRef<HTMLDivElement>(null);
  const [problem, setProblem] = useState("");
  // Elapsed clocks tick while the run goes; they stop with it.
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (over) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [over]);
  const current = run.trail[run.trail.length - 1];
  // Keep the newest step in sight, unless another was picked.
  useEffect(() => {
    if (!picked && !over) list.current?.lastElementChild?.scrollIntoView({ block: "nearest" });
  }, [run.trail.length, picked, over]);
  // Over: what came of it is at the top.
  useEffect(() => {
    if (over) top.current?.scrollTo({ top: 0 });
  }, [over, run.id]);
  useEffect(() => {
    if (picked) list.current?.querySelector(".on")?.scrollIntoView({ block: "nearest" });
  }, [picked]);
  const again = () => void invoke<string>("workflow_retry", { run: run.id }).then((id) => onDesk({ flow: run.workflow, run: id })).catch((e) => setProblem(String(e)));
  return (
    <>
      <div className="desk-scroll" ref={top}>
        <PagePicture run={run} onPage={onPage} />
        <div className={`run-state ${run.status}`} role="status">
          <strong><i className={`run-dot ${run.status}`} />{RUN_WORDS[run.status]}</strong>
          <span>{over ? took(run.started, run.ended) : `${took(run.started, now)} · step ${run.trail.length} of ${run.flow.steps.length}`}</span>
          {!over && current && <p role="status">{run.waiting ? `Waiting for you: ${run.waiting.title}` : current.note || current.title}</p>}
          {over && run.message && <p>{linked(run.message, onUrl)}</p>}
        </div>
        <ol className="run-log" ref={list}>
          {run.trail.map((v, i) => <LogLine key={i} visit={v} now={now} on={picked === v.step} onPick={() => onPick(picked === v.step ? null : v.step)} />)}
        </ol>
        {problem && <p className="error" role="alert">{problem}</p>}
      </div>
      <footer className="desk-foot">
        <div>
          {over ? (
            <>
              {run.status !== "done" && run.trail.length > 0 && <button className="button primary" onClick={again}>Try again from there</button>}
              <button className={`button${run.status === "done" ? " primary" : ""}`} onClick={() => onDesk({ flow: run.workflow, inputs: run.inputs })}>{run.status === "done" ? "Run again" : "Start over"}</button>
              {run.trail.length > 1 && <button className="button quiet" onClick={onReplay}>Play it back</button>}
            </>
          ) : (
            <button className="button" onClick={() => void invoke("workflow_stop", { run: run.id }).catch((e) => setProblem(String(e)))}>Stop</button>
          )}
        </div>
      </footer>
    </>
  );
}

/** Addresses in a run's words can be opened. */
function linked(text: string, open: (url: string) => void): ReactNode[] {
  return text.split(/(https?:\/\/[^\s<>"')]+)/).map((part, i) =>
    i % 2 ? <button key={i} className="link-button" onClick={() => open(part)}>{part}</button> : part,
  );
}

function LogLine({ visit, now, on, onPick }: { visit: Visit; now: number; on: boolean; onPick: () => void }) {
  const more = visit.output.trim();
  const live = visit.status === "running" || visit.status === "waiting";
  return (
    <li className={`${visit.status}${on ? " on" : ""}`}>
      <button onClick={onPick} aria-expanded={on}>
        <strong>{visit.title}</strong>
        <time>{visit.ended ? took(visit.started, visit.ended).replace("under a second", "") : live ? took(visit.started, now) : ""}</time>
        {visit.note && <span>{visit.note}</span>}
      </button>
      {on && more && <pre>{more.length > 6000 ? `${more.slice(0, 6000)}\n…` : more}</pre>}
    </li>
  );
}

function HistoryPanel({ flow, run, onDesk }: { flow: Listed; run?: string; onDesk: (desk: Desk) => void }) {
  const [runs] = useCommand<RunLine[]>("workflow_runs", { workflow: flow.id }, "workflow://changed");
  const [versions] = useCommand<Workflow[]>("workflow_versions", { id: flow.id }, "workflow://changed");
  const [problem, setProblem] = useState("");
  const [removed, setRemoved] = useState(false);
  const older = useMemo(() => [flow, ...(versions ?? []).filter((v) => v.version !== flow.version)], [versions, flow]);
  const fail = (e: unknown) => setProblem(String(e));
  return (
    <div className="desk-scroll history">
      <h3>Runs</h3>
      {runs?.length === 0 && <p className="edit-note">It has not run yet.</p>}
      <div className="run-rows">{runs?.map((r) => <RunRow key={r.id} run={r} on={r.id === run} onOpen={() => onDesk({ flow: flow.id, run: r.id })} />)}</div>
      <h3>Versions</h3>
      <ol className="versions">
        {older.map((v) => (
          <li key={v.version}>
            <span>
              <strong>{`Version ${v.version}`}</strong>
              <small>{[v.note, when(v.updated_at * 1000)].filter(Boolean).join(", ")}</small>
            </span>
            {v.version === flow.version ? <em>In use</em> : (
              <button className="button small" onClick={() => void invoke("workflow_save", { workflow: { ...v, id: flow.id, version: flow.version }, note: `Back to version ${v.version}` }).catch(fail)}>Use this</button>
            )}
          </li>
        ))}
      </ol>
      {problem && <p className="error" role="alert">{problem}</p>}
      {removed ? (
        <div className="delete-sure">
          <p>Delete “{flow.name}” and its versions?</p>
          <button className="button danger" onClick={() => void invoke("workflow_delete", { id: flow.id }).then(() => onDesk({})).catch(fail)}>Delete</button>
          <button className="button" onClick={() => setRemoved(false)}>Keep it</button>
        </div>
      ) : (
        <button className="link-button" onClick={() => setRemoved(true)}>Delete this workflow</button>
      )}
    </div>
  );
}
