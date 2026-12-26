import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { ALLOW, DENY } from "../approval";
import { useTauriEvent } from "../hooks";
import type { Target } from "../workflow";
import { isOver, type Run, type RunLine } from "../workflow";
import { Icon } from "./icons";

/** Every run that is going on, kept up to date. */
export function useLiveRuns(): Run[] {
  const [runs, setRuns] = useState<Run[]>([]);
  const put = (run: Run) => setRuns((all) => [...all.filter((r) => r.id !== run.id), ...(isOver(run.status) ? [] : [run])].sort((a, b) => a.started - b.started));
  useTauriEvent<Run>("workflow://run", put);
  useEffect(() => {
    void invoke<RunLine[]>("workflow_runs", { workflow: null })
      .then((lines) => Promise.all(lines.filter((l) => !isOver(l.status)).map((l) => invoke<Run>("workflow_run_get", { run: l.id }))))
      .then((found) => found.forEach(put))
      .catch(console.error);
  }, []);
  return runs;
}

/** One run, live or from the past. */
export function useRun(id: string | null): Run | null {
  const [run, setRun] = useState<Run | null>(null);
  useTauriEvent<Run>("workflow://run", (r) => {
    if (r.id === id) setRun(r);
  });
  useEffect(() => {
    let stale = false;
    setRun(null);
    // An event may be quicker than this answer, and is newer.
    if (id) void invoke<Run>("workflow_run_get", { run: id }).then((r) => !stale && setRun((had) => had ?? r)).catch(console.error);
    return () => {
      stale = true;
    };
  }, [id]);
  return run?.id === id ? run : null;
}

function Element({ target }: { target: Target }) {
  return (
    <>
      <strong>{target.text || target.name || "No words on it"}</strong>
      <small>{[target.role || target.tag, target.near && `in “${target.near.slice(0, 60)}”`].filter(Boolean).join(", ")}</small>
      <code>{target.selector || "No address"}</code>
    </>
  );
}

/** What a run needs from the user, with its answers. */
export function RunAsk({ run, onPage }: { run: Run; onPage: () => void }) {
  const [sent, setSent] = useState(false);
  const w = run.waiting;
  const key = `${w?.kind}${w?.approval}${w?.title}${run.trail.length}`;
  useEffect(() => setSent(false), [key]);
  if (!w) return null;
  const yes = (allow: boolean) => {
    setSent(true);
    void invoke("answer_approval", { id: w.approval, allow, always: false }).catch(() => setSent(false));
  };
  const say = (answer: string) => {
    setSent(true);
    void invoke("workflow_answer", { run: run.id, answer }).catch(() => setSent(false));
  };
  const page = !!run.tab && ["handoff", "stuck", "takeover", "heal", "click", "choose"].includes(w.kind);
  const [plain, line] = w.detail.includes("\n$ ") || w.detail.startsWith("$ ") ? split(w.detail) : [w.detail, ""];
  return (
    <section className="run-ask" role="alertdialog" aria-label={w.title}>
      <h2>{w.title}</h2>
      {w.kind === "heal" && w.was && w.now ? (
        <div className="heal">
          <div>
            <em>It was</em>
            <Element target={w.was} />
          </div>
          <Icon name="forward" size={18} />
          <div className="found">
            <em>{w.score ? `Now, ${w.score}% alike` : "Now"}</em>
            <Element target={w.now} />
          </div>
        </div>
      ) : (
        plain && <p>{plain}</p>
      )}
      {line && <div className="now-detail code">{line}</div>}
      <div className="run-answers">
        {w.kind === "handoff" || w.kind === "takeover" ? (
          <>
            <button className="button primary" onClick={onPage}>Open the page</button>
            {w.options.map((o) => <button key={o} className="button" disabled={sent} onClick={() => say(o)}>{o}</button>)}
          </>
        ) : w.approval !== null ? (
          <>
            <button className="button primary" disabled={sent} onClick={() => yes(true)}>{w.kind === "heal" ? "Yes, use it" : ALLOW}</button>
            <button className="button" disabled={sent} onClick={() => yes(false)}>{w.kind === "heal" ? "No" : DENY}</button>
          </>
        ) : (
          w.options.map((o, i) => <button key={o} className={`button${w.kind === "stuck" && i === 0 ? " primary" : ""}`} disabled={sent} onClick={() => say(o)}>{o}</button>)
        )}
        {page && w.kind !== "handoff" && w.kind !== "takeover" && <button className="button quiet" onClick={onPage}>See the page</button>}
      </div>
    </section>
  );
}

/** The words, and the exact lines that would run. */
function split(detail: string): [string, string] {
  const at = detail.startsWith("$ ") ? 0 : detail.indexOf("\n$ ") + 1;
  return [detail.slice(0, at).replace(/\s*Runs:\s*$/, "").trim(), detail.slice(at).trim()];
}
