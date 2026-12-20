import { invoke } from "@tauri-apps/api/core";
import type { CSSProperties } from "react";
import { hueFor, shortUrl } from "../storage";
import type { Account, Approval, TabStatus, View } from "../types";
import { Favicon, Mark, TabActivity } from "./bits";
import { Icon } from "./icons";

/** Render the unified phase from Rust — never compute status here.
    Ready only when the backend says idle; unknown is Reconnecting. One short
    phrase, no timer: what Muse is doing, or simply "Working". */
function museStatus(chat: TabStatus | undefined, busy: boolean, asking: boolean) {
  if (asking) return { tone: "wait", text: "Needs your OK" };
  if (chat && !chat.signed_in) return { tone: "", text: "Not signed in" };
  if (chat?.takeover) return { tone: "wait", text: "Paused by you" };
  const phase = busy && chat?.phase === "idle" ? "working" : chat?.phase;
  if (phase === "waiting") return { tone: "wait", text: "Waiting for you" };
  if (phase === "reconnecting") return { tone: "", text: "Reconnecting…" };
  if (phase === "working") return { tone: "work", text: activityPhrase(chat?.activity) ?? "Working" };
  if (phase === "error") return { tone: "wait", text: "Sign-in problem" };
  if (chat?.unread) return { tone: "new", text: "New reply" };
  if (!chat || phase === undefined) return { tone: "", text: "Reconnecting…" };
  return { tone: "", text: "Ready" };
}

/** A status line worth showing: real words, not a code or presence word. */
function activityPhrase(text: string | null | undefined): string | null {
  const words = text?.trim().replace(/[.…]+$/, "");
  if (!words || words.length < 3 || /^(working|online|busy|active|thinking)$/i.test(words)) return null;
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The things only you can unblock. */
function NeedsYou({
  accounts,
  approvals,
  tabs,
  onReveal,
}: {
  accounts: Account[];
  approvals: Approval[];
  tabs: TabStatus[];
  onReveal: (tab: TabStatus) => void;
}) {
  const waiting = tabs.filter((t) => t.attention);
  if (approvals.length === 0 && waiting.length === 0) return null;
  const nameOf = (id: string | null) => accounts.find((a) => a.id === id)?.label ?? "Muse";
  const answer = (id: number, allow: boolean, always = false) =>
    void invoke("answer_approval", { id, allow, always }).catch(console.error);
  return (
    <section className="needs" aria-label="Needs you">
      <h2>Needs you</h2>
      {approvals.map((r) => (
        <div key={r.id} className="need">
          <div className="need-who">
            {nameOf(r.account)} wants to {r.tool ? "run a tool" : "check with you"}
          </div>
          {!r.detail.startsWith(r.title) && <div className="need-title">{r.title}</div>}
          <div className={`need-detail${r.tool || r.session ? " code" : ""}`} style={r.session ? { maxHeight: 260 } : undefined}>
            {r.detail}
          </div>
          <div className="need-actions">
            <button className="button primary" onClick={() => answer(r.id, true)}>
              Allow
            </button>
            <button className="button" onClick={() => answer(r.id, false)}>
              Deny
            </button>
            {r.always && (
              <button className="button quiet" onClick={() => answer(r.id, true, true)}>
                Always
              </button>
            )}
            {r.session && (
              <button className="button quiet" onClick={() => answer(r.id, true, true)}>
                This session
              </button>
            )}
          </div>
        </div>
      ))}
      {waiting.map((t) => (
        <button key={t.tab_id} className="need link" onClick={() => onReveal(t)}>
          <span className="need-who">{nameOf(t.account_id)} is waiting</span>
          <span className="need-detail">{t.attention}</span>
          <span className="need-go">Open to answer</span>
        </button>
      ))}
    </section>
  );
}

export function Sidebar({
  accounts,
  activeId,
  visibleIds,
  tabs,
  approvals,
  view,
  badges,
  onShow,
  onNewTab,
  onView,
  onPalette,
}: {
  accounts: Account[];
  activeId: string;
  visibleIds: string[];
  tabs: TabStatus[];
  approvals: Approval[];
  view: View | null;
  badges: Partial<Record<View, number>>;
  onShow: (tabId: string, accountId: string) => void;
  onNewTab: (accountId: string) => void;
  onView: (view: View) => void;
  onPalette: () => void;
}) {
  const paused = tabs.some((t) => t.takeover);
  const NAV: { view: View; label: string }[] = [
    { view: "skills", label: "Skills" },
    { view: "usage", label: "Usage" },
    { view: "settings", label: "Settings" },
    { view: "debug", label: "Debug" },
  ];
  return (
    <aside className="sidebar">
      <header className="side-head">
        <button className="search" onClick={onPalette}>
          <Icon name="search" size={14} />
          <span>Search</span>
          <kbd>Ctrl K</kbd>
        </button>
        <button
          className={`icon-button${paused ? " warn" : ""}`}
          onClick={() => void invoke("set_all_takeover", { on: !paused }).catch(console.error)}
          title={paused ? "Let Muse act again" : "Stop Muse acting in every tab"}
          aria-label={paused ? "Resume Muse" : "Pause Muse"}
          aria-pressed={paused}
        >
          <Icon name={paused ? "play" : "pause"} />
        </button>
      </header>

      <div className="side-scroll">
        <NeedsYou accounts={accounts} approvals={approvals} tabs={tabs} onReveal={(t) => onShow(t.tab_id, t.account_id)} />

        {accounts.map((a) => {
          const chat = tabs.find((t) => t.kind === "chat" && t.account_id === a.id);
          const pages = tabs.filter((t) => t.kind === "page" && t.account_id === a.id);
          const hue = hueFor(accounts, a.id);
          const busy = tabs.some((t) => t.kind === "page" && t.muses.some((m) => m.account_id === a.id && m.action));
          const status = museStatus(chat, busy, approvals.some((r) => r.account === a.id));
          const onScreen = !view && visibleIds.includes(a.id);
          const chatShown = onScreen && (chat?.shown ?? true);
          return (
            <section key={a.id} className="muse" style={{ "--hue": hue } as CSSProperties}>
              <div className={`muse-head${chatShown ? " shown" : ""}${a.id === activeId ? " active" : ""}`}>
                <button className="row-main" onClick={() => onShow(a.id, a.id)}>
                  <Mark name={chat?.muse_name || a.label} hue={hue} size={34} account={a.id} />
                  <span className="muse-text">
                    <span className="muse-title">
                      <span className="muse-name">{chat?.muse_name || a.label}</span>
                      {chat?.muse_name && chat.muse_name.toLowerCase() !== a.label.toLowerCase() && (
                        <span className="muse-account">{a.label}</span>
                      )}
                    </span>
                    <span className={`muse-status ${status.tone}`} title={chat?.activity ?? undefined}>
                      {status.tone === "work" && <span className="live-dot" aria-hidden="true" />}
                      <span className="muse-status-text">{status.text}</span>
                    </span>
                  </span>
                </button>
                <button className="row-tool" onClick={() => onNewTab(a.id)} title="New tab (Ctrl+Tab)" aria-label={`New tab for ${a.label}`}>
                  <Icon name="plus" size={14} />
                </button>
              </div>
              {pages.map((t) => {
                const title = t.title || shortUrl(t.url) || "New tab";
                const tone = t.attention ? "wait" : t.unseen ? "new" : "";
                return (
                  <div key={t.tab_id} className={`tab${onScreen && t.shown ? " shown" : ""}${t.asleep ? " asleep" : ""}`}>
                    <button
                      className="row-main"
                      onClick={() => onShow(t.tab_id, a.id)}
                      title={[shortUrl(t.url), t.asleep ? "Asleep" : ""].filter(Boolean).join("\n")}
                    >
                      <Favicon url={t.url} />
                      <span className="tab-text">
                        <span className="tab-title">{title}</span>
                        <TabActivity muses={t.muses} accounts={accounts} />
                      </span>
                      {t.takeover && <Icon name="hand" size={12} />}
                      {tone && <span className={`dot ${tone}`} />}
                    </button>
                    <button
                      className="row-tool"
                      onClick={() => void invoke("close_tab", { tabId: t.tab_id }).catch(console.error)}
                      title="Close tab"
                      aria-label={`Close ${title}`}
                    >
                      <Icon name="close" size={12} />
                    </button>
                  </div>
                );
              })}
            </section>
          );
        })}
      </div>

      <nav className="side-nav">
        {NAV.map((n) => (
          <button key={n.view} className={view === n.view ? "on" : ""} onClick={() => onView(n.view)}>
            <Icon name={n.view} size={18} />
            <span>{n.label}</span>
            {!!badges[n.view] && <span className="badge">{badges[n.view]}</span>}
          </button>
        ))}
      </nav>
    </aside>
  );
}
