import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { ALLOW, ALWAYS, answerKey, DENY, expiry, inView, KEYS, READ_MS, SESSION } from "../approval";
import { Favicon, Mark, Segmented } from "../components/bits";
import { museOf } from "../status";
import { gemFor, hueFor, shortUrl } from "../storage";
import type { Account, Approval, Finished, TabStatus } from "../types";
import type { Run } from "../workflow";
import type { Desk } from "./WorkflowsView";

type Show = (tabId: string, accountId: string) => void;

/** One request, worded and ordered as in the chat (approval.ts). */
function Request({ request, now, keys, more }: { request: Approval; now: number; keys: boolean; more: number }) {
  const answer = (allow: boolean, always = false) =>
    void invoke("answer_approval", { id: request.id, allow, always }).catch(console.error);
  const code = request.tool || request.session;
  return (
    <>
      {request.detail && request.detail !== request.title && <div className={`now-detail${code ? " code" : ""}`}>{request.detail}</div>}
      <div className="now-actions">
        <button className="button primary" title={keys ? KEYS.allow : undefined} onClick={() => answer(true)}>
          {ALLOW}
        </button>
        <button className="button" title={keys ? KEYS.deny : undefined} onClick={() => answer(false)}>
          {DENY}
        </button>
      </div>
      <div className="now-foot">
        {request.always && (
          <button className="link-button" onClick={() => answer(true, true)}>
            {request.tool ? ALWAYS : "Always allow"}
          </button>
        )}
        {request.session && (
          <button className="link-button" onClick={() => answer(true, true)}>
            {SESSION}
          </button>
        )}
        <span>{[expiry(request.expires_at, now), more > 0 && `${more} more after this`].filter(Boolean).join(". ")}</span>
      </div>
    </>
  );
}

/** What one Muse is doing, or what it needs from you. */
function MuseCard({ account, accounts, tabs, approvals, now, first, onShow }: {
  account: Account;
  accounts: Account[];
  tabs: TabStatus[];
  approvals: Approval[];
  now: number;
  /** The request the keys answer, while they can. */
  first: number | undefined;
  onShow: Show;
}) {
  const hue = hueFor(accounts, account.id);
  const { chat, pages, acting, waiting, status } = museOf(account.id, tabs, approvals.length > 0);
  const name = chat?.muse_name || account.label;
  // An empty new page is nothing to go back to.
  const visited = pages.filter((t) => shortUrl(t.url));
  const open = () => onShow(account.id, account.id);
  const signedOut = chat && !chat.signed_in;
  const request = approvals[0];

  let line: string;
  let title: string;
  let rest: ReactNode;
  if (request) {
    line = `${name} needs you`;
    title = request.title;
    rest = <Request request={request} now={now} keys={request.id === first} more={approvals.length - 1} />;
  } else if (waiting) {
    line = `${name} is waiting for you`;
    title = waiting.title || "It has a question";
    rest = (
      <>
        <div className="now-detail">{waiting.attention}</div>
        <button className="button primary" onClick={() => onShow(waiting.tab_id, waiting.account_id)}>Open to answer</button>
      </>
    );
  } else if (signedOut) {
    line = name;
    title = "Sign in to start";
    rest = <button className="button primary" onClick={open}>Sign in</button>;
  } else if (status.tone === "work") {
    line = `${name} is working`;
    title = status.text === "Working" ? "On what you asked" : status.text;
    rest = (
      <>
        <div className="thread busy" />
        {acting && <p className="now-note">In {acting.title || shortUrl(acting.url) || "a new tab"}</p>}
        <button className="button" onClick={() => (acting ? onShow(acting.tab_id, acting.account_id) : open())}>Watch it work</button>
      </>
    );
  } else if (status.tone === "new") {
    line = `${name} has answered`;
    title = "There is a new reply";
    rest = <button className="button primary" onClick={open}>Read it</button>;
  } else {
    line = name;
    title = status.text === "Ready" ? "Ready when you are" : status.text;
    rest = <button className="button" onClick={open}>Open the chat</button>;
  }

  return (
    <article className="now-card" style={{ "--hue": hue, "--gem": gemFor(hue) } as CSSProperties}>
      <span className="now-gem" aria-hidden="true" />
      <p className="now-line">{line}</p>
      <h2>{title}</h2>
      {!request && visited.length > 0 && (
        <div className="now-tabs">
          {visited.slice(0, 3).map((t) => (
            <button key={t.tab_id} onClick={() => onShow(t.tab_id, t.account_id)} title={t.title || shortUrl(t.url) || "New tab"}>
              <Favicon url={t.url} />
              <span>{t.title || shortUrl(t.url) || "New tab"}</span>
            </button>
          ))}
          {visited.length > 3 && <span>{visited.length - 3} more</span>}
        </div>
      )}
      {rest}
    </article>
  );
}

const STORAGE_WAY = "muse-client.way";

/** A workflow on its way: which step, and what it needs. */
function RunCard({ run, onOpen }: { run: Run; onOpen: () => void }) {
  const choosing = run.waiting && run.waiting.approval === null;
  const steps = run.flow.steps.length;
  return (
    <article className="now-card">
      <p className="now-line run-line">{choosing ? `${run.name} needs you` : run.name}</p>
      <h2>{run.waiting?.title ?? run.trail[run.trail.length - 1]?.title ?? "Starting"}</h2>
      <div className={`thread${run.waiting ? "" : " busy"}`} />
      <p className="now-note">{`Step ${run.trail.length}, of ${steps} on the path`}</p>
      <button className={`button${choosing ? " primary" : ""}`} onClick={onOpen}>{choosing ? "Open to answer" : "Watch it run"}</button>
    </article>
  );
}

function summary(working: number, needs: number): string {
  const running = working === 0 ? "" : working === 1 ? "One task is running." : `${working} tasks are running.`;
  const asking = needs === 0 ? "" : needs === 1 ? "One needs your answer." : `${needs} need your answer.`;
  if (!running && !asking) return "Nothing is running. Give a Muse something to do.";
  if (!running) return needs === 1 ? "One question is waiting for you." : `${needs} questions are waiting for you.`;
  return `${running} ${asking || "Nothing needs you."}`;
}

/** The first screen: start something, and see what is going on. */
export function NowView({ accounts, tabs, approvals, finished, runs, onShow, onDesk }: {
  accounts: Account[];
  tabs: TabStatus[];
  approvals: Approval[];
  finished: Finished[];
  runs: Run[];
  onShow: Show;
  onDesk: (desk: Desk) => void;
}) {
  const muses = accounts.map((a) => ({ account: a, ...museOf(a.id, tabs, approvals.some((r) => r.account === a.id)) }));
  const ready = muses.filter((m) => m.chat?.signed_in);
  const nameOf = (id: string | null) => muses.find((m) => m.account.id === id)?.chat?.muse_name || accounts.find((a) => a.id === id)?.label || "Muse";

  // Muse works it out, or one of your workflows does it the same way again.
  const [way, setWay] = useState<"muse" | "workflow">(() => (localStorage.getItem(STORAGE_WAY) === "workflow" ? "workflow" : "muse"));
  const [who, setWho] = useState("any");
  const [text, setText] = useState("");
  const [problem, setProblem] = useState("");
  const [sending, setSending] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const field = box.current;
    if (!field) return;
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, 180)}px`;
  }, [text]);

  // "Either" is whoever is free.
  const chosen = ready.find((m) => m.account.id === who) ?? ready.find((m) => m.status.tone !== "work" && m.status.tone !== "wait") ?? ready[0];
  async function start() {
    if (!text.trim() || (way === "muse" && !chosen) || sending) return;
    setSending(true);
    setProblem("");
    if (way === "workflow") {
      try {
        // Nothing runs yet: you see what it would do, and with what.
        const found = await invoke<{ id: string; inputs: Record<string, string>; why: string }>("workflow_pick", { wish: text.trim(), account: chosen?.account.id ?? accounts[0].id });
        onDesk({ flow: found.id, inputs: found.inputs, why: found.why });
      } catch (e) {
        setProblem(String(e));
        setSending(false);
      }
      return;
    }
    try {
      await invoke("start_task", { account: chosen!.account.id, text: text.trim() });
      onShow(chosen!.account.id, chosen!.account.id);
    } catch (e) {
      setProblem(`That was not sent: ${e}`);
      setSending(false);
    }
  }

  const first = approvals[0]?.id;
  const timed = approvals.some((r) => r.expires_at);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!timed) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [timed]);
  useEffect(() => {
    if (first === undefined) return;
    const since = Date.now();
    const onKey = (e: KeyboardEvent) => {
      const said = answerKey(e);
      if (!said) return;
      e.preventDefault();
      const card = document.querySelector(`[data-request="${first}"] .now-actions`);
      if (Date.now() - since >= READ_MS && inView(card)) void invoke("answer_approval", { id: first, allow: said === "allow", always: false }).catch(console.error);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [first]);

  const working = muses.filter((m) => m.status.tone === "work").length;
  const orphans = approvals.filter((r) => !accounts.some((a) => a.id === r.account));
  const needs = approvals.length + muses.filter((m) => m.waiting).length;
  const midnight = new Date().setHours(0, 0, 0, 0);
  const today = finished.filter((f) => f.at >= midnight && accounts.some((a) => a.id === f.account)).slice(0, 4);

  return (
    <div className="now">
      <div className="now-silk" aria-hidden="true" />
      <h1>What needs doing?</h1>
      <p className="now-summary">{summary(working + runs.filter((r) => !r.waiting).length, needs + runs.filter((r) => r.waiting && r.waiting.approval === null).length)}</p>
      <form
        className="now-start"
        onSubmit={(e) => {
          e.preventDefault();
          void start();
        }}
      >
        <textarea
          ref={box}
          rows={1}
          autoFocus
          value={text}
          aria-label="New task"
          placeholder={way === "workflow" ? "Check pull request 14 in owner/repo" : ready.length ? "Describe the result you want" : "Sign in to a Muse to start"}
          disabled={way === "muse" && ready.length === 0}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void start();
            }
          }}
        />
        <Segmented
          label="How it is done"
          value={way}
          options={[{ value: "muse", label: "AI" }, { value: "workflow", label: "Workflow" }]}
          onChange={(w) => {
            setWay(w);
            localStorage.setItem(STORAGE_WAY, w);
            setProblem("");
          }}
        />
        {way === "muse" && ready.length > 1 && (
          <Segmented
            label="Who does it"
            value={ready.some((m) => m.account.id === who) ? who : "any"}
            options={[...ready.map((m) => ({ value: m.account.id, label: nameOf(m.account.id) })), { value: "any", label: ready.length === 2 ? "Either" : "Any" }]}
            onChange={setWho}
          />
        )}
        <button className="button primary large" disabled={!text.trim() || (way === "muse" && !chosen) || sending}>
          {way === "workflow" ? (sending ? "Looking…" : "Find it") : sending ? "Starting…" : "Start"}
        </button>
      </form>
      {problem && <p className="error" role="alert">{problem}</p>}

      <div className="now-cards">
        {orphans.map((r) => (
          <article key={r.id} className="now-card" data-request={r.id}>
            <p className="now-line">Muse needs you</p>
            <h2>{r.title}</h2>
            <Request request={r} now={now} keys={r.id === first} more={0} />
          </article>
        ))}
        {runs.map((r) => (
          <div key={r.id} className="now-slot">
            <RunCard run={r} onOpen={() => onDesk({ flow: r.workflow, run: r.id })} />
          </div>
        ))}
        {accounts.map((a) => {
          const mine = approvals.filter((r) => r.account === a.id);
          return (
            <div key={a.id} className="now-slot" data-request={mine[0]?.id}>
              <MuseCard account={a} accounts={accounts} tabs={tabs} approvals={mine} now={now} first={first} onShow={onShow} />
            </div>
          );
        })}
        {today.length > 0 && (
          <div className="now-slot">
            <article className="now-card">
              <h2>Finished today</h2>
              <ul className="now-done">
                {today.map((f) => {
                  const hue = hueFor(accounts, f.account);
                  return (
                    <li key={f.at}>
                      <button onClick={() => onShow(f.account, f.account)}>
                        <Mark name={nameOf(f.account)} hue={hue} size={30} account={f.account} />
                        <span>
                          <strong>{f.title || `${nameOf(f.account)} finished a task`}</strong>
                          <small>
                            {nameOf(f.account)}, {new Date(f.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                          </small>
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </article>
          </div>
        )}
      </div>
    </div>
  );
}
