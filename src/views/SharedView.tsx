import { invoke } from "@tauri-apps/api/core";
import { Page } from "../components/bits";
import { useCommand } from "../hooks";
import type { Account, Approvals, AttachedFile, Handoff, Note } from "../types";

const time = (at: number) => new Date(at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

function Inbox({ account }: { account: Account }) {
  const [items, refresh] = useCommand<Handoff[]>("get_inbox", { accountId: account.id }, "agents://changed");
  if (!items?.length) return null;
  return (
    <section className="group">
      <h2>
        Waiting for {account.label}
        <button className="button quiet small" onClick={() => void invoke("clear_inbox", { accountId: account.id }).then(refresh)}>
          Clear
        </button>
      </h2>
      <div className="list">
        {items.map((h) => (
          <article key={h.id} className="item">
            <div className="item-text">
              <span className="wrap">{h.message}</span>
              <em>{time(h.at)}</em>
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}

/** What the Muses pass between them, the files you gave them, and what happened. */
export function SharedView({
  accounts,
  activeId,
  museName,
  files,
  onRemoveFile,
  onSent,
}: {
  accounts: Account[];
  activeId: string;
  museName: string;
  files: AttachedFile[];
  onRemoveFile: (path: string) => void;
  onSent: () => void;
}) {
  const [notes] = useCommand<Record<string, Note>>("get_notes", {}, "agents://changed");
  const [approvals] = useCommand<Approvals>("get_approvals", {}, "approvals://changed");
  const nameOf = (id: string | null) => accounts.find((a) => a.id === id)?.label ?? "Muse";
  const entries = Object.entries(notes ?? {}).sort((a, b) => b[1].at - a[1].at);
  return (
    <Page title="Shared" intro="Files you hand over, notes both Muses keep, and what they've done.">
      {accounts.map((a) => (
        <Inbox key={a.id} account={a} />
      ))}
      <section className="group">
        <h2>Files</h2>
        {files.length === 0 ? (
          <p className="empty">Drop a file on the sidebar or on this screen to keep it here.</p>
        ) : (
          <div className="list">
            {files.map((f) => (
              <article key={f.path} className="item">
                <div className="item-text">
                  <strong>{f.name}</strong>
                  <span>{f.path}</span>
                </div>
                <button
                  className="button small"
                  onClick={() =>
                    void invoke("send_to_chat", { accountId: activeId, text: `File on my laptop: ${f.path}`, submit: false })
                      .then(onSent)
                      .catch(console.error)
                  }
                >
                  Mention to {museName}
                </button>
                <button className="button quiet small" onClick={() => onRemoveFile(f.path)}>
                  Remove
                </button>
              </article>
            ))}
          </div>
        )}
      </section>
      <section className="group">
        <h2>Notes</h2>
        {entries.length === 0 ? (
          <p className="empty">Nothing yet. A Muse saves plans and findings here so the other one can read them.</p>
        ) : (
          <div className="list">
            {entries.map(([key, note]) => (
              <article key={key} className="item">
                <div className="item-text">
                  <strong>{key}</strong>
                  <span className="wrap">{note.value.slice(0, 600)}</span>
                  <em>
                    {nameOf(note.by)}, {time(note.at)}
                  </em>
                </div>
              </article>
            ))}
          </div>
        )}
      </section>
      <section className="group">
        <h2>Activity since the app started</h2>
        {!approvals?.history.length ? (
          <p className="empty">Tools a Muse runs, and your yes or no, show up here.</p>
        ) : (
          <ul className="activity">
            {approvals.history.map((h, i) => (
              <li key={i}>
                <time>{time(h.at)}</time>
                <span>
                  {nameOf(h.account)}: {h.text}
                </span>
                <b className={h.outcome}>{h.outcome}</b>
              </li>
            ))}
          </ul>
        )}
      </section>
    </Page>
  );
}
