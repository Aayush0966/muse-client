import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Mark, Page } from "../components/bits";
import { useTauriEvent } from "../hooks";
import { hueFor } from "../storage";
import type { Account, Schedule } from "../types";

const when = (utc: string | null) => {
  const date = utc ? new Date(/[zZ]|[+-]\d\d:?\d\d$/.test(utc) ? utc : `${utc}Z`) : null;
  return date && !Number.isNaN(date.getTime())
    ? date.toLocaleString([], { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
    : null;
};

function AccountTasks({ account, hue, name, turn }: { account: Account; hue: string; name: string; turn: number }) {
  const [tasks, setTasks] = useState<Schedule[] | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [note, setNote] = useState<Record<string, string>>({});
  /** The task whose Delete was pressed once. */
  const [sure, setSure] = useState("");

  const load = useCallback(async () => {
    setError("");
    try {
      setTasks(await invoke<Schedule[]>("muse_tasks", { account: account.id }));
    } catch (e) {
      setError(String(e));
    }
  }, [account.id]);
  useEffect(() => void load(), [load, turn]);

  async function act(task: Schedule, action: "run" | "pause" | "resume" | "delete") {
    setBusy(task.id);
    setSure("");
    try {
      await invoke("muse_task", { account: account.id, id: task.id, action });
      setNote((all) => ({ ...all, [task.id]: action === "run" ? "Started. The result arrives in the chat." : "" }));
      await load();
    } catch (e) {
      setNote((all) => ({ ...all, [task.id]: String(e) }));
    }
    setBusy("");
  }

  return (
    <section className="group" style={{ "--hue": hue } as CSSProperties}>
      <h2>
        <span className="task-who">
          <Mark name={name} hue={hue} size={26} account={account.id} />
          {name}
        </span>
      </h2>
      {error && (
        <p className="error">
          {error}{" "}
          <button className="button small" onClick={() => void load()}>
            Try again
          </button>
        </p>
      )}
      {!tasks && !error && <p className="usage-note">Asking muse.ai…</p>}
      {tasks?.length === 0 && <p className="empty">Nothing scheduled.</p>}
      {!!tasks?.length && (
        <div className="list">
          {tasks.map((t) => (
            <article key={t.id} className="item">
              <div className="item-text">
                <strong>{t.title || (t.is_heartbeat ? "Heartbeat" : "Untitled task")}</strong>
                <span>
                  {!t.enabled ? "Paused" : when(t.next_run_at_utc) ? `Next: ${when(t.next_run_at_utc)}` : "No run planned"}
                  {t.is_heartbeat && " · Muse's regular check-in"}
                </span>
                {note[t.id] && <em>{note[t.id]}</em>}
              </div>
              <button className="button small" disabled={!!busy} onClick={() => void act(t, "run")}>
                Run now
              </button>
              <button className="button quiet small" disabled={!!busy} onClick={() => void act(t, t.enabled ? "pause" : "resume")}>
                {t.enabled ? "Pause" : "Resume"}
              </button>
              {!t.is_heartbeat && (
                <button
                  className={`button small ${sure === t.id ? "danger" : "quiet"}`}
                  disabled={!!busy}
                  onClick={() => (sure === t.id ? void act(t, "delete") : setSure(t.id))}
                  onBlur={() => setSure("")}
                >
                  {sure === t.id ? "Really delete" : "Delete"}
                </button>
              )}
            </article>
          ))}
        </div>
      )}
    </section>
  );
}

export function TasksView({
  accounts,
  activeId,
  museNameOf,
  onWritten,
}: {
  accounts: Account[];
  activeId: string;
  museNameOf: (id: string) => string | null | undefined;
  onWritten: () => void;
}) {
  const [turn, setTurn] = useState(0);
  const [wish, setWish] = useState("");
  const [error, setError] = useState("");
  useTauriEvent("login://changed", () => setTurn((n) => n + 1));
  const nameOf = (a: Account) => museNameOf(a.id) || a.label;
  const active = accounts.find((a) => a.id === activeId) ?? accounts[0];

  // Muse sets schedules up itself; this only words the request for you to send.
  async function schedule() {
    if (!wish.trim()) return;
    try {
      await invoke("send_to_chat", { accountId: active.id, text: `Schedule this task for me: ${wish.trim()}`, submit: false });
      onWritten();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <Page
      title="Tasks"
      intro="What each Muse does on a schedule, even while this app is closed."
      actions={
        <button className="button" onClick={() => setTurn((n) => n + 1)}>
          Refresh
        </button>
      }
    >
      <form
        className="new-task"
        onSubmit={(e) => {
          e.preventDefault();
          void schedule();
        }}
      >
        <input
          className="field"
          value={wish}
          onChange={(e) => setWish(e.target.value)}
          placeholder="Every weekday at 8, summarise the news I care about"
          aria-label="Describe a task to schedule"
        />
        <button className="button primary" disabled={!wish.trim()}>
          Write to {nameOf(active)}
        </button>
      </form>
      {error && <p className="error">{error}</p>}
      {accounts.map((a) => (
        <AccountTasks key={a.id} account={a} hue={hueFor(accounts, a.id)} name={nameOf(a)} turn={turn} />
      ))}
    </Page>
  );
}
