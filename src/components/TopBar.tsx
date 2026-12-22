import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, type CSSProperties } from "react";
import { museOf } from "../status";
import { hueFor, shortUrl } from "../storage";
import type { Account, Approval, TabStatus, View } from "../types";
import { Favicon, Mark } from "./bits";
import { Icon } from "./icons";

const NAV: { view: View; label: string }[] = [
  { view: "now", label: "Now" },
  { view: "chat", label: "Chat" },
  { view: "meetings", label: "Meetings" },
  { view: "skills", label: "Skills" },
  { view: "usage", label: "Usage" },
];

/** The pages a Muse has open, beside its chat. */
function Tabs({ pages, onShow, onNew }: { pages: TabStatus[]; onShow: (tabId: string, accountId: string) => void; onNew: () => void }) {
  const strip = useRef<HTMLDivElement>(null);
  const shown = pages.find((t) => t.shown)?.tab_id;
  useEffect(() => {
    strip.current?.querySelector(".shown")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [shown, pages.length]);
  return (
    <div className="tabs">
      <div className="tab-strip" ref={strip}>
        {pages.map((t) => {
          const title = t.title || shortUrl(t.url) || "New tab";
          const tone = t.attention ? "wait" : t.unseen ? "new" : "";
          const acting = t.muses.find((m) => m.action);
          return (
            <div key={t.tab_id} className={`tab${t.shown ? " shown" : ""}${t.asleep ? " asleep" : ""}`}>
              <button
                className="tab-main"
                onClick={() => onShow(t.tab_id, t.account_id)}
                aria-current={t.shown}
                title={[title, shortUrl(t.url), acting && `${acting.name || "Muse"}: ${acting.action}`, t.asleep && "Asleep"].filter(Boolean).join("\n")}
              >
                {t.takeover ? <Icon name="hand" size={14} /> : <Favicon url={t.url} />}
                <span className="tab-title">{title}</span>
                {acting ? <span className="live-dot" aria-label="Muse is working here" /> : tone && <span className={`dot ${tone}`} />}
              </button>
              <button
                className="tab-close"
                onClick={() => void invoke("close_tab", { tabId: t.tab_id }).catch(console.error)}
                title="Close tab"
                aria-label={`Close ${title}`}
              >
                <Icon name="close" size={12} />
              </button>
            </div>
          );
        })}
      </div>
      <button className="icon-button" onClick={onNew} title="New tab (Ctrl+Tab)" aria-label="New tab">
        <Icon name="plus" />
      </button>
    </div>
  );
}

/** The one bar across the window: where you are, the open Muse's pages, and
    every Muse with what it is doing. */
export function TopBar({
  accounts,
  activeId,
  tabs,
  approvals,
  waiting,
  meeting,
  view,
  onShow,
  onNewTab,
  onView,
  onPalette,
}: {
  accounts: Account[];
  activeId: string;
  tabs: TabStatus[];
  approvals: Approval[];
  /** Things that need you and are not on screen: the Now screen has them. */
  waiting: number;
  /** A Muse is in a call now. */
  meeting: boolean;
  view: View;
  onShow: (tabId: string, accountId: string) => void;
  onNewTab: (accountId: string) => void;
  onView: (view: View) => void;
  onPalette: () => void;
}) {
  const paused = tabs.some((t) => t.takeover);
  return (
    <header className="top">
      <nav className="pill top-nav" aria-label="Screens">
        {NAV.map((n) => (
          <button
            key={n.view}
            aria-current={view === n.view ? "page" : undefined}
            aria-label={n.view === "now" && waiting ? `Now, ${waiting} need you` : n.label}
            title={n.label}
            onClick={() => onView(n.view)}
          >
            <Icon name={n.view} size={17} />
            <span>{n.label}</span>
            {n.view === "now" && waiting > 0 && view !== "now" && <span className="badge">{waiting}</span>}
            {n.view === "meetings" && meeting && <span className="live-dot" aria-label="In a call" />}
          </button>
        ))}
      </nav>
      {view === "chat" ? (
        <Tabs pages={tabs.filter((t) => t.kind === "page" && t.account_id === activeId)} onShow={onShow} onNew={() => onNewTab(activeId)} />
      ) : (
        <span className="tabs" />
      )}
      <div className="pill top-muses">
        <div className="muses">
          {accounts.map((a) => {
            const { chat, status } = museOf(a.id, tabs, approvals.some((r) => r.account === a.id));
            const name = chat?.muse_name || a.label;
            const hue = hueFor(accounts, a.id);
            return (
              <button
                key={a.id}
                className="muse"
                style={{ "--hue": hue } as CSSProperties}
                aria-current={view === "chat" && a.id === activeId}
                aria-label={`${name}: ${status.text}`}
                title={[name === a.label ? name : `${name} (${a.label})`, status.text].join("\n")}
                onClick={() => onShow(a.id, a.id)}
              >
                <Mark name={name} hue={hue} size={32} account={a.id} />
                <span className="muse-name">{name}</span>
                {status.tone === "wait" ? <span className="badge">!</span> : status.tone && <span className={status.tone === "work" ? "live-dot" : "dot new"} aria-hidden="true" />}
              </button>
            );
          })}
        </div>
        <button className="icon-button" onClick={onPalette} title="Search (Ctrl+K)" aria-label="Search">
          <Icon name="search" />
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
        <button className={`icon-button${view === "settings" ? " on" : ""}`} onClick={() => onView("settings")} title="Settings" aria-label="Settings">
          <Icon name="settings" />
        </button>
      </div>
    </header>
  );
}
