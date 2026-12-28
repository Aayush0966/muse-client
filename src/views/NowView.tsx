import { OpenChats } from "./Board";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { useCommand, useLook, useTauriEvent } from "../hooks";
import { ALLOW, ALWAYS, answerKey, DENY, expiry, inView, KEYS, READ_MS, SESSION } from "../approval";
import { Favicon, Mark, Segmented } from "../components/bits";
import { FlowLine } from "../components/FlowMap";
import { Icon } from "../components/icons";
import { museOf } from "../status";
import { gemFor, hueFor, shortUrl } from "../storage";
import type { Account, Approval, Finished, TabStatus, Usage, View } from "../types";
import { RUN_WORDS, when, type Listed, type Run, type RunLine } from "../workflow";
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

/** What each Muse has used of its plan. Asked once in ten minutes: every
    visit to this screen would ask muse.ai again. */
const USAGE_MS = 600_000;
const usages = new Map<string, { at: number; usage: Usage }>();
function useUsage(account: string, signedIn: boolean) {
  const [usage, setUsage] = useState(usages.get(account)?.usage);
  useEffect(() => {
    if (!signedIn || Date.now() - (usages.get(account)?.at ?? 0) < USAGE_MS) return;
    let gone = false;
    void invoke<Usage>("muse_usage", { account }).then((next) => {
      usages.set(account, { at: Date.now(), usage: next });
      if (!gone) setUsage(next);
    }, () => {}); // The Usage screen says why.
    return () => {
      gone = true;
    };
  }, [account, signedIn]);
  return signedIn ? usage : undefined;
}

function Room({ usage }: { usage: Usage }) {
  const percent = usage.main.percent === null ? null : Math.round(usage.main.percent);
  if (percent === null) return null;
  return (
    <div className="now-room">
      <span>{[usage.plan, usage.extra?.value, usage.note].filter(Boolean).join(" · ")}</span>
      <span>{percent >= 90 ? `Almost used up: ${percent}% of the plan` : `${percent}% of the plan used`}</span>
      <div className={`meter-track${percent >= 90 ? " high" : ""}`} role="meter" aria-label="Plan used" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
        <div style={{ width: percent > 0 ? `max(6px, ${percent}%)` : 0 }} />
      </div>
    </div>
  );
}

/** What one Muse is doing, or what it needs from you. */
function MuseCard({ account, accounts, tabs, approvals, now, first, last, onShow }: {
  account: Account;
  accounts: Account[];
  tabs: TabStatus[];
  approvals: Approval[];
  now: number;
  /** The request the keys answer, while they can. */
  first: number | undefined;
  /** What it finished last. */
  last: string | null | undefined;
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
  const usage = useUsage(account.id, !!chat?.signed_in);
  const working = !request && !waiting && !signedOut && status.tone === "work";
  const picture = useLook(working && acting ? "page_look" : null, { tabId: acting?.tab_id });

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
        {picture ? (
          <button className="now-look" title="Open the page" onClick={() => acting && onShow(acting.tab_id, acting.account_id)}>
            <img src={picture} alt="The page it works in" />
          </button>
        ) : null}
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
      {!request && !working && visited.length > 0 && (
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
      {!request && !working && last && <p className="now-note" title={last}>Last: {last}</p>}
      {!request && !working && usage && <Room usage={usage} />}
      {rest}
    </article>
  );
}

type Done = { key: string; at: number; title: string; said: string; tone: string; mark: ReactNode; open: () => void };

/** What was finished, by a Muse or a workflow, newest first. */
function Day({ done, more, onMore }: { done: Done[]; more: number; onMore: () => void }) {
  const midnight = new Date().setHours(0, 0, 0, 0);
  const today = done.some((d) => d.at >= midnight);
  return (
    <aside className="now-card now-day" aria-label="Finished">
      <h2>{today || !done.length ? "Today" : "Lately"}</h2>
      {done.length > 0 ? (
        <ul className="now-done">
          {done.map((d) => (
            <li key={d.key}>
              <button onClick={d.open}>
                {d.mark}
                <span>
                  <strong>{d.title}</strong>
                  <small>
                    {d.tone && <i className={`run-dot ${d.tone}`} />}
                    {[d.said, d.at >= midnight ? new Date(d.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : when(d.at)].filter(Boolean).join(", ")}
                  </small>
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="now-none">Nothing is finished yet. What your Muses and workflows get done is listed here, with how it went.</p>
      )}
      {more > 0 && <button className="link-button" onClick={onMore}>All workflow runs</button>}
    </aside>
  );
}

/** The workflows you used last, ready with what you gave them then. */
function Flows({ flows, onDesk }: { flows: Listed[]; onDesk: (desk: Desk) => void }) {
  const near = [...flows].sort((a, b) => (b.last_run?.started ?? 0) - (a.last_run?.started ?? 0)).slice(0, 4);
  if (near.length === 0) return null;
  return (
    <section className="now-flows">
      <header>
        <h2>{near[0].last_run ? "Do it again" : "Ready to run"}</h2>
        <button className="link-button" onClick={() => onDesk({})}>All workflows</button>
      </header>
      <div>
        {near.map((f) => (
          <button key={f.id} className="now-flow" onClick={() => onDesk({ flow: f.id, inputs: f.last_run?.inputs })}>
            <FlowLine flow={f} />
            <strong>{f.name}</strong>
            <small>
              {f.last_run ? <><i className={`run-dot ${f.last_run.status}`} />{`${RUN_WORDS[f.last_run.status]}, ${when(f.last_run.ended || f.last_run.started)}`}</> : "Not run yet"}
            </small>
          </button>
        ))}
      </div>
    </section>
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
      <h2>{run.waiting?.title ?? run.trail[run.trail.length - 1]?.note ?? run.trail[run.trail.length - 1]?.title ?? "Starting"}</h2>
      <div className={`thread${run.waiting ? "" : " busy"}`} />
      <p className="now-note">{`Step ${run.trail.length}, of ${steps} on the path`}</p>
      <button className={`button${choosing ? " primary" : ""}`} onClick={onOpen}>{choosing ? "Open to answer" : "Watch it run"}</button>
    </article>
  );
}

/** The state of things in a sentence or two. */
function summary(working: string[], needs: number, done: number, free: string[]): string {
  const all = (names: string[]) => (names.length < 3 ? names.join(" and ") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);
  const out = [];
  if (needs) out.push(needs === 1 ? "One question is waiting for you." : `${needs} questions are waiting for you.`);
  if (working.length) out.push(`${all(working)} ${working.length === 1 ? "is" : "are"} at work.`);
  else if (!needs && free.length) out.push(`${all(free)} ${free.length === 1 ? "is" : "are"} free.`);
  if (done) out.push(done === 1 ? "One thing was finished today." : `${done} things were finished today.`);
  return out.join(" ") || "Sign in to a Muse, or run a workflow.";
}

/** The first screen: start something, and see what is going on. */
export function NowView({ accounts, tabs, approvals, finished, runs, onShow, onDesk, onView }: {
  accounts: Account[];
  tabs: TabStatus[];
  approvals: Approval[];
  finished: Finished[];
  runs: Run[];
  onShow: Show;
  onDesk: (desk: Desk) => void;
  onView: (view: View) => void;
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

  const [saved] = useCommand<Listed[]>("workflow_list", {}, "workflow://changed");
  const flows = (saved ?? []).filter(f => f.made_by === "muse");
  const [past, reread] = useCommand<RunLine[]>("workflow_runs", { workflow: null }, "workflow://changed");
  useTauriEvent<Run>("workflow://run", (r) => {
    if (r.ended) void reread();
  });

  const orphans = approvals.filter((r) => !accounts.some((a) => a.id === r.account));
  const choosing = runs.filter((r) => r.waiting && r.waiting.approval === null);
  // A page a run handed over is that run's question, not another one.
  const needs = approvals.length + choosing.length + muses.filter((m) => m.waiting && !choosing.some((r) => r.tab === m.waiting?.tab_id)).length;
  const midnight = new Date().setHours(0, 0, 0, 0);
  // One you stopped or said no to is in its own history, not in your day.
  const over = (past ?? []).filter((r) => r.ended && r.status !== "stopped" && flows.some(f => f.id === r.workflow));
  const done: Done[] = [
    ...finished
      .filter((f) => accounts.some((a) => a.id === f.account))
      .map((f) => ({
        key: `m${f.at}`,
        at: f.at,
        title: f.title || `${nameOf(f.account)} finished a task`,
        said: nameOf(f.account),
        tone: "",
        mark: <Mark name={nameOf(f.account)} hue={hueFor(accounts, f.account)} size={30} account={f.account} />,
        open: () => onShow(f.account, f.account),
      })),
    ...over.map((r) => ({
      key: r.id,
      at: r.ended,
      title: r.message.split("\n")[0] || r.name,
      said: r.message ? r.name : RUN_WORDS[r.status],
      tone: r.status,
      mark: <span className="now-mark"><Icon name="workflows" size={16} /></span>,
      open: () => onDesk({ flow: r.workflow, run: r.id }),
    })),
  ].sort((a, b) => b.at - a.at);
  const doneToday = done.filter((d) => d.at >= midnight && d.tone !== "failed").length;

  return (
    <div className="now">
      <div className="now-silk" aria-hidden="true" />
      <div className="bloom" aria-hidden="true"><i /></div>
      <h1>Where to?</h1>
      <p className="now-summary">{summary([...muses.filter((m) => m.status.tone === "work").map((m) => nameOf(m.account.id)), ...runs.filter((r) => !r.waiting).map((r) => `“${r.name}”`)], needs, doneToday, ready.filter((m) => m.status.text === "Ready").map((m) => nameOf(m.account.id)))}</p>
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
          placeholder={way === "workflow" ? "Check pull request 14 in owner/repo" : ready.length ? "What would you like to get done?" : "Sign in to a Muse to start"}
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
          options={[{ value: "muse", label: "Muse" }, { value: "workflow", label: "Workflow" }]}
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

      <div className="now-board">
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
              <MuseCard account={a} accounts={accounts} tabs={tabs} approvals={mine} now={now} first={first} last={finished.find((f) => f.account === a.id)?.title} onShow={onShow} />
            </div>
          );
        })}
      </div>
      {done.length > 0 && <Day done={done.slice(0, 5)} more={over.length} onMore={() => onView("workflows")} />}
      </div>
      <OpenChats accounts={accounts} show={onShow} />
      <Flows flows={flows} onDesk={onDesk} />
    </div>
  );
}
