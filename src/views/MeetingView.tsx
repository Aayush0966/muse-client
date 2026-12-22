import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type FormEvent } from "react";
import { Mark, Segmented } from "../components/bits";
import { Icon, type IconName } from "../components/icons";
import { useCommand } from "../hooks";
import { hueFor } from "../storage";
import type { Account, Meeting, MeetingWhen, TabStatus } from "../types";

const WHEN: { value: MeetingWhen; label: string }[] = [
  { value: "asked", label: "Someone asks it" },
  { value: "told", label: "I tell it to" },
  { value: "helpful", label: "It can help" },
];

export const inMeeting = (m: Meeting | null | undefined) => !!m && !["summary", "over", "failed"].includes(m.phase);

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** What is going on, in a few words and one line. */
function state(m: Meeting): [string, string] {
  const { muse } = m;
  switch (m.phase) {
    case "opening":
    case "lobby":
      return ["Joining the call", m.note || "The meeting opens in its own window."];
    case "waiting":
      return ["Waiting to be let in", m.note];
    case "summary":
      return ["The call is over", `${muse} is writing a summary.`];
    case "over":
      return ["The call is over", m.note];
    case "failed":
      return [`${muse} could not join`, m.note];
  }
  if (m.speaking) return [`${muse} is talking`, m.note];
  if (m.thinking) return [`${muse} is thinking`, m.note];
  if (!m.hear) return [`${muse} cannot hear`, m.note || "Turn on hearing to let it follow along."];
  const how = !m.talk
    ? "It follows along and stays silent."
    : m.when === "told"
      ? "It speaks only when you tell it to."
      : m.when === "helpful"
        ? `Say “${muse}” to ask it something. It may also join in by itself.`
        : `Say “${muse}” to ask it something.`;
  return [`${muse} is listening`, m.note || how];
}

function Toggle({ icon, label, on, note, onChange }: { icon: IconName; label: string; on: boolean; note: string; onChange: (on: boolean) => void }) {
  return (
    <button type="button" role="switch" aria-checked={on} className="meet-toggle" onClick={() => onChange(!on)}>
      <Icon name={icon} size={22} />
      <span>
        <strong>{label}</strong>
        <small>{note}</small>
      </span>
    </button>
  );
}

function useMinutes(since: number, running: boolean) {
  const [, tick] = useState(0);
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => tick((n) => n + 1), 15_000);
    return () => window.clearInterval(timer);
  }, [running]);
  const minutes = Math.floor((Date.now() - since) / 60_000);
  return minutes < 1 ? "just joined" : minutes === 1 ? "1 minute in" : `${minutes} minutes in`;
}

function Join({ accounts, tabs }: { accounts: Account[]; tabs: TabStatus[] }) {
  const chat = (id: string) => tabs.find((t) => t.kind === "chat" && t.account_id === id);
  const ready = accounts.filter((a) => chat(a.id)?.signed_in);
  const nameOf = (a: Account) => chat(a.id)?.muse_name || a.label;
  const [who, setWho] = useState("");
  const [link, setLink] = useState("");
  const [talk, setTalk] = useState(true);
  const [when, setWhen] = useState<MeetingWhen>("asked");
  const [problem, setProblem] = useState("");
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => box.current?.focus({ preventScroll: true }), []);
  const [found] = useCommand<{ missing: string | null }>("meet_state");
  const missing = found?.missing;
  const chosen = ready.find((a) => a.id === who) ?? ready[0];
  const blocked = missing ?? (chosen ? null : "Sign in to a Muse first.");

  async function join(byHand: boolean) {
    if (!chosen || !link.trim()) return;
    setProblem("");
    try {
      await invoke("meet_join", { account: chosen.id, link, talk, when, byHand });
    } catch (e) {
      setProblem(String(e));
    }
  }

  return (
    <div className="meet-screen"><div className="meet">
      <form
        className="meet-stage idle join"
        onSubmit={(e) => {
          e.preventDefault();
          void join(false);
        }}
      >
        <h1>Bring a Muse to a meeting</h1>
        <p className="meet-state">It hears the call, answers when asked, and writes a summary afterwards.</p>
        <span className="meet-ribbon" aria-hidden="true" />
        {blocked ? (
          <p className="meet-blocked" role="status">{blocked}</p>
        ) : (
          <>
            <div className="meet-link">
              <input ref={box} value={link} onChange={(e) => setLink(e.target.value)} aria-label="Google Meet link" placeholder="Paste a Google Meet link" spellCheck={false} />
              <button className="button primary large" disabled={!link.trim()}>Join</button>
            </div>
            {problem && <p className="error" role="alert">{problem}</p>}
          </>
        )}
      </form>
      <aside className="meet-side">
        <section className="meet-card">
          {ready.length > 1 && (
            <div className="meet-choice">
              <strong>Who goes</strong>
              <Segmented label="Who goes" value={chosen.id} options={ready.map((a) => ({ value: a.id, label: nameOf(a) }))} onChange={setWho} />
            </div>
          )}
          <Toggle icon="mic" label="Talk in the meeting" on={talk} note={talk ? "It introduces itself when it joins" : "Off, it only listens"} onChange={setTalk} />
          <div className="meet-choice">
            <strong>Speak when</strong>
            <Segmented label="When to speak" value={when} options={WHEN} onChange={setWhen} />
          </div>
        </section>
        <section className="meet-card">
          <h2>Tell the others first</h2>
          <p>
            Everyone sees “{chosen ? nameOf(chosen) : "Muse"} (AI)” in the list, and someone has to let it in. What people say is sent to Meta to be written down, and then to your Muse. Some places
            require everyone to agree.
          </p>
          <p>Your own microphone and speakers are not used. Join the call yourself as you always do.</p>
        </section>
        {!blocked && (
          <button type="button" className="link-button" disabled={!link.trim()} onClick={() => void join(true)} title="Opens the meeting window and leaves the joining to you">
            Join by hand instead
          </button>
        )}
      </aside>
    </div></div>
  );
}

function Say({ meeting }: { meeting: Meeting }) {
  const [text, setText] = useState("");
  const [problem, setProblem] = useState("");
  const inCall = meeting.phase === "in" || meeting.phase === "hand";
  async function send(aloud: boolean) {
    if (!text.trim()) return;
    try {
      await invoke("meet_say", { text, aloud });
      setText("");
      setProblem("");
    } catch (e) {
      setProblem(String(e));
    }
  }
  return (
    <form
      className="meet-say"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        void send(false);
      }}
    >
      <input value={text} onChange={(e) => setText(e.target.value)} aria-label={`Message to ${meeting.muse}`} placeholder={`Tell ${meeting.muse} privately`} />
      <button className="button" disabled={!text.trim()}>Tell {meeting.muse}</button>
      <button type="button" className="button primary" disabled={!text.trim() || !inCall || !meeting.talk} title="Says your words in the call, exactly as typed" onClick={() => void send(true)}>
        Say it aloud
      </button>
      {problem && <p className="error" role="alert">{problem}</p>}
    </form>
  );
}

function Call({ meeting, accounts }: { meeting: Meeting; accounts: Account[] }) {
  const { muse } = meeting;
  const live = inMeeting(meeting);
  const inCall = meeting.phase === "in" || meeting.phase === "hand";
  const minutes = useMinutes(meeting.since, inCall);
  const hue = hueFor(accounts, meeting.account);
  const [title, note] = state(meeting);
  const run = (command: string, args?: Record<string, unknown>) => void invoke(command, args).catch(console.error);
  const change = (change: Partial<Pick<Meeting, "hear" | "talk" | "when">>) => run("meet_set", change);

  // Follow the talk, unless the reader scrolled up.
  const list = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useLayoutEffect(() => {
    if (list.current && follow.current) list.current.scrollTop = list.current.scrollHeight;
  }, [meeting.lines.length, meeting.now, meeting.summary]);

  const [copied, setCopied] = useState(false);
  const mood = meeting.speaking ? " talking" : live && meeting.hear && inCall ? " hearing" : live || meeting.phase === "failed" ? "" : " idle";
  return (
    <div className="meet-screen" style={{ "--hue": hue } as CSSProperties}><div className="meet">
      <section className={`meet-stage${mood}`}>
        <h1 aria-live="polite">{title}</h1>
        <p className="meet-state">{note}</p>
        <span className="meet-ribbon" aria-hidden="true" />
        {live ? (
          <>
            <div className="meet-toggles">
              <Toggle icon="speaker" label="Hear the meeting" on={meeting.hear} note={meeting.hear ? "On" : "Off, nothing is sent"} onChange={(hear) => change({ hear })} />
              <Toggle icon="mic" label="Talk in the meeting" on={meeting.talk} note={meeting.talk ? "On" : "Off, replies show here"} onChange={(talk) => change({ talk })} />
            </div>
            <div className="meet-choice">
              <strong>Speak when</strong>
              <Segmented label="When to speak" value={meeting.when} options={WHEN} onChange={(when) => change({ when })} />
              {meeting.speaking ? (
                <button className="button" onClick={() => run("meet_hush")}>Stop talking</button>
              ) : (
                <button className="button" disabled={!inCall || meeting.thinking} onClick={() => run("meet_answer")}>Answer now</button>
              )}
            </div>
          </>
        ) : (
          <div className="meet-toggles">
            {meeting.phase === "failed" && (
              <button
                className="button primary large"
                title="Opens the meeting window and leaves the joining to you"
                onClick={() => run("meet_join", { account: meeting.account, link: meeting.link, talk: meeting.talk, when: meeting.when, byHand: true })}
              >
                Join by hand
              </button>
            )}
            <button className={`button large${meeting.phase === "failed" ? "" : " primary"}`} disabled={meeting.phase === "summary"} onClick={() => run("meet_clear")}>Done</button>
          </div>
        )}
      </section>
      <aside className="meet-side">
        <section className="meet-card meet-talk">
          <header>
            <div>
              <h2>{meeting.title || "Google Meet"}</h2>
              <p>{inCall ? `Google Meet, ${minutes}` : meeting.link}</p>
            </div>
            {live && <button className="button" onClick={() => run("meet_leave")}>Leave</button>}
          </header>
          <div
            className="meet-lines"
            ref={list}
            tabIndex={0}
            role="log"
            aria-label="What was said"
            onScroll={(e) => {
              const box = e.currentTarget;
              follow.current = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
            }}
          >
            {meeting.lines.length === 0 && !meeting.now && (
              <p className="meet-quiet">
                {live
                  ? "What people say shows here."
                  : meeting.phase === "failed"
                    ? `You can also join by hand: the meeting opens in its own window, and you type “${meeting.shown}” and press the button there yourself. ${muse} hears and talks just the same.`
                    : "Nothing was said."}
              </p>
            )}
            {meeting.lines.map((l, i) => {
              const same = l.who === "call" && meeting.lines[i - 1]?.who === "call" && l.at - meeting.lines[i - 1].at < 60_000;
              return (
                <div key={`${l.at}-${i}`} className={`meet-line from-${l.who}${same ? " same" : ""}`}>
                  {l.who === "muse" ? <Mark name={muse} hue={hue} size={38} account={meeting.account} /> : <span className="meet-face" aria-hidden="true"><Icon name={l.who === "you" ? "chat" : "speaker"} size={16} /></span>}
                  <div>
                    {!same && (
                      <p className="meet-who">
                        <strong>{l.who === "muse" ? muse : l.who === "you" ? "You" : "In the call"}</strong> <time>{clock(l.at)}</time>
                        {l.who !== "call" && !l.aloud && <em>Only you see this</em>}
                      </p>
                    )}
                    <p className="meet-words">{l.text}</p>
                    {l.who === "muse" && !l.aloud && inCall && meeting.talk && (
                      <button className="link-button" onClick={() => run("meet_say", { text: l.text, aloud: true })}>Say it aloud</button>
                    )}
                  </div>
                </div>
              );
            })}
            {meeting.now && (
              <div className="meet-line unfinished">
                <span className="meet-face" aria-hidden="true"><Icon name="speaker" size={16} /></span>
                <p className="meet-words">{meeting.now}</p>
              </div>
            )}
            {meeting.summary && (
              <article className="meet-summary">
                <h3>Summary</h3>
                <p>{meeting.summary}</p>
                <button
                  className="button small"
                  onClick={() =>
                    void navigator.clipboard.writeText(meeting.summary).then(() => {
                      setCopied(true);
                      window.setTimeout(() => setCopied(false), 1500);
                    })
                  }
                >
                  {copied ? "Copied" : "Copy"}
                </button>
              </article>
            )}
          </div>
          <p className="meet-foot">
            {live ? `Everyone sees “${meeting.shown}” in the list. What they say goes to Meta to be written down.` : meeting.session && meeting.lines.length > 0 ? `This is also in ${muse}'s list of chats.` : ""}
          </p>
        </section>
        {live && <Say meeting={meeting} />}
      </aside>
    </div></div>
  );
}

/** A Muse in a Google Meet call (src-tauri/src/meet). */
export function MeetingView({ accounts, tabs, meeting }: { accounts: Account[]; tabs: TabStatus[]; meeting: Meeting | null }) {
  return meeting ? <Call meeting={meeting} accounts={accounts} /> : <Join accounts={accounts} tabs={tabs} />;
}
