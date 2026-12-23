import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type FormEvent } from "react";
import { Mark, Segmented } from "../components/bits";
import { Icon } from "../components/icons";
import { useCommand } from "../hooks";
import { hueFor } from "../storage";
import type { Account, Meeting, TabStatus } from "../types";

export const inMeeting = (m: Meeting | null | undefined) => !!m && !["summary", "over", "failed"].includes(m.phase);

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

const QUICK_PROMPTS = [
  "Summarize what was said so far",
  "What did they just say?",
  "List any action items or decisions",
];

/** What is going on, in a few words and one line. */
function state(m: Meeting): [string, string] {
  const { muse } = m;
  switch (m.phase) {
    case "opening":
    case "lobby":
      return ["Joining silently", m.note || "Opening Google Meet with mic and camera off."];
    case "waiting":
      return ["Waiting to be let in", m.note];
    case "summary":
      return ["The call is over", `${muse} is writing a summary.`];
    case "over":
      return ["The call is over", m.note];
    case "failed":
      return [`${muse} could not join`, m.note];
  }
  if (!m.hear) return [`${muse} is paused`, m.note || "Turn on hearing to capture the transcript."];
  return [`${muse} is listening`, m.note || "Silent listener — ask anything privately on the right."];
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
      await invoke("meet_join", { account: chosen.id, link, byHand });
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
        <h1>Listen to a meeting</h1>
        <p className="meet-state">Muse joins silently, transcribes live, and answers your questions right here in this tab.</p>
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
        {ready.length > 1 && (
          <section className="meet-card">
            <div className="meet-choice">
              <strong>Who listens</strong>
              <Segmented label="Who listens" value={chosen.id} options={ready.map((a) => ({ value: a.id, label: nameOf(a) }))} onChange={setWho} />
            </div>
          </section>
        )}
        <section className="meet-card">
          <h2>Silent listener</h2>
          <p>
            Everyone sees “{chosen ? nameOf(chosen) : "Muse"} (AI)” in the call with mic and camera permanently off. It never speaks in the meeting — use the private chat here to ask what someone
            said or get an instant summary.
          </p>
          <p>What people say goes to Meta for live transcription. Tell the others before joining, and join the call yourself as usual.</p>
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

function MeetingChat({ meeting, hue }: { meeting: Meeting; hue: string }) {
  const { muse } = meeting;
  const [text, setText] = useState("");
  const [problem, setProblem] = useState("");
  const list = useRef<HTMLDivElement>(null);
  const follow = useRef(true);

  useLayoutEffect(() => {
    if (list.current && follow.current) list.current.scrollTop = list.current.scrollHeight;
  }, [meeting.chat.length, meeting.reply_now, meeting.thinking]);

  async function ask(question: string) {
    const trimmed = question.trim();
    if (!trimmed) return;
    setProblem("");
    try {
      await invoke("meet_say", { text: trimmed });
      setText("");
    } catch (e) {
      setProblem(String(e));
    }
  }

  return (
    <aside className="meet-side">
      <section className="meet-card meet-talk meet-chat">
        <header>
          <div>
            <h2>Ask {muse}</h2>
            <p>Private chat about this meeting</p>
          </div>
        </header>
        <div
          className="meet-lines"
          ref={list}
          tabIndex={0}
          role="log"
          aria-label={`Chat with ${muse}`}
          onScroll={(e) => {
            const box = e.currentTarget;
            follow.current = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
          }}
        >
          {meeting.chat.length === 0 && !meeting.reply_now && !meeting.thinking && (
            <div className="meet-empty-chat">
              <p className="meet-quiet">Ask anything about what’s being said — replies show only here, never in the call.</p>
              <div className="meet-prompts">
                {QUICK_PROMPTS.map((q) => (
                  <button key={q} type="button" className="button small" onClick={() => void ask(q)}>
                    {q}
                  </button>
                ))}
              </div>
            </div>
          )}
          {meeting.chat.map((m, i) => (
            <div key={`${m.at}-${i}`} className={`meet-line from-${m.who}`}>
              {m.who === "muse" ? (
                <Mark name={muse} hue={hue} size={34} account={meeting.account} />
              ) : (
                <span className="meet-face" aria-hidden="true"><Icon name="chat" size={15} /></span>
              )}
              <div>
                <p className="meet-who">
                  <strong>{m.who === "muse" ? muse : "You"}</strong> <time>{clock(m.at)}</time>
                </p>
                <p className="meet-words">{m.text}</p>
              </div>
            </div>
          ))}
          {(meeting.reply_now || meeting.thinking) && (
            <div className="meet-line from-muse unfinished">
              <Mark name={muse} hue={hue} size={34} account={meeting.account} />
              <div>
                <p className="meet-who"><strong>{muse}</strong></p>
                <p className="meet-words">{meeting.reply_now || "Thinking…"}</p>
              </div>
            </div>
          )}
        </div>
      </section>
      <form
        className="meet-say"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          void ask(text);
        }}
      >
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          aria-label={`Ask ${muse} about the meeting`}
          placeholder={`Ask ${muse} — e.g. “What did they just say?”`}
        />
        <button className="button primary" disabled={!text.trim()}>Ask</button>
        {problem && <p className="error" role="alert">{problem}</p>}
      </form>
    </aside>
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

  const list = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useLayoutEffect(() => {
    if (list.current && follow.current) list.current.scrollTop = list.current.scrollHeight;
  }, [meeting.lines.length, meeting.now, meeting.summary]);

  const [copied, setCopied] = useState(false);

  return (
    <div className="meet-screen" style={{ "--hue": hue } as CSSProperties}><div className="meet meet-active">
      <section className="meet-card meet-talk meet-transcript">
        <header>
          <div>
            <h2>{meeting.title || "Google Meet"}</h2>
            <p>{inCall ? `${title} · ${minutes}` : `${title}${note ? ` — ${note}` : ""}`}</p>
          </div>
          <div className="meet-head-actions">
            {live ? (
              <>
                <button
                  type="button"
                  role="switch"
                  aria-checked={meeting.hear}
                  className={`button small${meeting.hear ? " primary" : ""}`}
                  onClick={() => run("meet_set", { hear: !meeting.hear })}
                >
                  {meeting.hear ? "Hearing on" : "Hearing off"}
                </button>
                <button className="button small" onClick={() => run("meet_leave")}>Leave</button>
              </>
            ) : (
              <>
                {meeting.phase === "failed" && (
                  <button
                    className="button small primary"
                    title="Opens the meeting window and leaves the joining to you"
                    onClick={() => run("meet_join", { account: meeting.account, link: meeting.link, byHand: true })}
                  >
                    Join by hand
                  </button>
                )}
                <button className="button small primary" disabled={meeting.phase === "summary"} onClick={() => run("meet_clear")}>Done</button>
              </>
            )}
          </div>
        </header>
        {note && inCall && <p className="meet-banner-note">{note}</p>}
        <div
          className="meet-lines"
          ref={list}
          tabIndex={0}
          role="log"
          aria-label="Live transcript"
          onScroll={(e) => {
            const box = e.currentTarget;
            follow.current = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
          }}
        >
          {meeting.lines.length === 0 && !meeting.now && (
            <p className="meet-quiet">
              {live
                ? "Live transcript appears here as people speak."
                : meeting.phase === "failed"
                  ? `You can join by hand: the meeting opens in Chrome, you sign in or press Ask to join as “${meeting.shown}”, and ${muse} transcribes everything silently.`
                  : "Nothing was heard in the call."}
            </p>
          )}
          {meeting.lines.map((l, i) => {
            const same = i > 0 && l.at - meeting.lines[i - 1].at < 60_000;
            return (
              <div key={`${l.at}-${i}`} className={`meet-line from-call${same ? " same" : ""}`}>
                <span className="meet-face" aria-hidden="true"><Icon name="speaker" size={16} /></span>
                <div>
                  {!same && (
                    <p className="meet-who">
                      <strong>In the call</strong> <time>{clock(l.at)}</time>
                    </p>
                  )}
                  <p className="meet-words">{l.text}</p>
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
          {live ? `Listening silently as “${meeting.shown}” (mic & camera off).` : meeting.session && meeting.lines.length > 0 ? `Saved in ${muse}'s chat list.` : ""}
        </p>
      </section>
      <MeetingChat meeting={meeting} hue={hue} />
    </div></div>
  );
}

/** A Muse silently listening to a Google Meet call (src-tauri/src/meet). */
export function MeetingView({ accounts, tabs, meeting }: { accounts: Account[]; tabs: TabStatus[]; meeting: Meeting | null }) {
  return meeting ? <Call meeting={meeting} accounts={accounts} /> : <Join accounts={accounts} tabs={tabs} />;
}
