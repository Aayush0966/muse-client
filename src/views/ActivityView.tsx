import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Page } from "../components/bits";
import { useTauriEvent } from "../hooks";

type Step = {
  id: string;
  at_ms: number;
  done_ms: number | null;
  source: "muse" | "app" | "think";
  name: string;
  title: string;
  detail: string;
  state: "running" | "done" | "failed";
};
type ChatActivity = {
  session: string | null;
  title: string;
  working: boolean;
  status: { text: string; emoji: string | null } | null;
  steps: Step[];
};
type MuseActivityReport = { account: string; name: string | null; working: boolean; chats: ChatActivity[] };

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
const mark = (s: Step) => (s.state === "running" ? "…" : s.state === "failed" ? "✕" : "✓");

/** What each Muse is doing right now, chat by chat: two tasks on one Muse show as two rows.
 * Read from the app's own state (src-tauri/src/gateway/service.rs), not from the Muse web page. */
export function ActivityView({ labels }: { labels: Record<string, string> }) {
  const [report, setReport] = useState<MuseActivityReport[] | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(() => {
    if (document.hidden) return;
    invoke<MuseActivityReport[]>("muse_activity").then(
      (r) => {
        setReport(r);
        setError("");
      },
      (e) => setError(String(e)),
    );
  }, []);
  useEffect(() => {
    load();
    const timer = setInterval(load, 2000);
    return () => clearInterval(timer);
  }, [load]);
  useTauriEvent("tabs://changed", load);

  const busy = report?.filter((m) => m.working).length ?? 0;
  return (
    <Page
      title="Activity"
      intro={busy ? `${busy} Muse${busy === 1 ? " is" : "s are"} working. Each chat that is running shows what it is doing and its latest steps.` : "Nothing is running. When a Muse works, you will see here what it is doing."}
    >
      {error && <p className="activity-note bad">{error}</p>}
      {report?.length === 0 && <p className="activity-note">No Muse has been opened yet.</p>}
      {report?.map((m) => (
        <section key={m.account} className="activity-muse">
          <h2>
            <span className={`dot${m.working ? " live" : ""}`} aria-hidden="true" />
            {labels[m.account] ?? m.name ?? m.account}
            <small>{m.working ? "Working" : "Idle"}</small>
          </h2>
          {m.chats.map((c) => (
            <article key={c.session ?? "main"} className={`activity-chat${c.working ? " on" : ""}`}>
              <header>
                <b>{c.title}</b>
                <span>{c.working ? (c.status ? [c.status.emoji, c.status.text].filter(Boolean).join(" ") : "Working…") : "Idle"}</span>
              </header>
              {c.steps.length === 0 ? (
                <p className="activity-note">{c.working ? "Thinking…" : "No recent steps."}</p>
              ) : (
                <ol>
                  {c.steps.map((s) => (
                    <li key={s.id} className={s.state}>
                      <span className="mark" aria-label={s.state}>{mark(s)}</span>
                      <time>{clock(s.at_ms)}</time>
                      <b>{s.title}</b>
                      <span className="detail">{s.detail}</span>
                      {s.source === "app" && <em>in this app</em>}
                    </li>
                  ))}
                </ol>
              )}
            </article>
          ))}
        </section>
      ))}
    </Page>
  );
}
