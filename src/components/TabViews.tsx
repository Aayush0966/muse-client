import { useState } from "react";
import { faviconFor, shortUrl } from "../storage";
import type { Account, TabStatus } from "../types";

/** A tab's favicon, or the first letter of its name when there is none. */
export function TabIcon({ tab, fallback }: { tab: TabStatus | undefined; fallback: string }) {
  const [broken, setBroken] = useState(false);
  const icon = tab && !broken ? faviconFor(tab.url) : null;
  return icon ? <img src={icon} alt="" onError={() => setBroken(true)} /> : <>{fallback.charAt(0).toUpperCase()}</>;
}

function statusLine(t: TabStatus | undefined, page: boolean, labelOf: (id: string) => string) {
  if (!t) return { state: "idle", text: "Not opened yet" };
  if (t.takeover) return { state: "takeover", text: "You're in control" };
  if (t.working) return { state: "working", text: "Muse is working" };
  if (t.claimed_by) return { state: "claimed", text: `Claimed by ${labelOf(t.claimed_by)}` };
  if (t.asleep) return { state: "asleep", text: "Asleep · opens instantly" };
  if (t.unread) return { state: "unread", text: "New activity" };
  return { state: "idle", text: page && t.by_muse ? "Opened by Muse" : "Idle" };
}

/** One row in the sidebar Tabs panel: an account's chat, or a page tab under it. */
export function TabRow({
  tab,
  account,
  onScreen,
  labelOf,
  onOpen,
  onTakeover,
  onClose,
}: {
  tab: TabStatus | undefined;
  account: Account;
  onScreen: boolean;
  labelOf: (id: string) => string;
  onOpen: () => void;
  onTakeover: (t: TabStatus, on: boolean) => void;
  onClose: (tabId: string) => void;
}) {
  const page = tab?.kind === "page";
  const tabId = tab?.tab_id ?? account.id;
  const status = statusLine(tab, page, labelOf);
  const classes = [
    "tab-row",
    page && "page",
    tab?.muse_here && "muse-here",
    onScreen && "active",
    tab?.attention && "attention",
    tab?.asleep && "asleep",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <div className={classes} onClick={onOpen} title={tab?.url || account.label}>
      <span className="tab-icon">
        <TabIcon tab={tab} fallback={page ? "•" : account.label} />
      </span>
      <span className="tab-text">
        <span className="tab-line">
          {page ? (
            <span className="tab-title">{tab?.title || shortUrl(tab?.url ?? "") || "New tab"}</span>
          ) : (
            <span className="tab-account">{account.label}</span>
          )}
          {(tab?.unseen || tab?.unread) && <span className="tab-new">new</span>}
          {tab?.muse_here && <span className="tab-here">Muse is here</span>}
        </span>
        {!page && <span className="tab-title">{tab?.title || "Untitled"}</span>}
        {tab?.url && <span className="tab-url">{shortUrl(tab.url)}</span>}
        {tab?.attention ? (
          <span className="tab-attn">Muse needs you: {tab.attention}</span>
        ) : (
          <span className={`tab-status ${status.state}`}>
            <span className="tab-dot" />
            {status.text}
          </span>
        )}
      </span>
      <span className="tab-actions">
        {tab && (
          <button
            className={`tab-take${tab.takeover ? " done" : ""}`}
            onClick={(e) => {
              e.stopPropagation();
              onTakeover(tab, !tab.takeover);
            }}
            title={tab.takeover ? "Hand this tab back to Muse" : "Stop Muse acting in this tab"}
          >
            {tab.takeover ? "Done" : "Take over"}
          </button>
        )}
        {page && (
          <button
            className="tab-close"
            onClick={(e) => {
              e.stopPropagation();
              onClose(tabId);
            }}
            title="Close tab"
          >
            ×
          </button>
        )}
      </span>
    </div>
  );
}

/** The strip above a pane: the account's chat, then its page tabs. */
export function PaneStrip({
  account,
  tabs,
  onOpen,
  onClose,
}: {
  account: Account;
  tabs: (TabStatus | undefined)[];
  onOpen: (tabId: string) => void;
  onClose: (tabId: string) => void;
}) {
  return (
    <div className="pane-strip">
      {tabs.map((t, i) => {
        const page = t?.kind === "page";
        const tabId = t?.tab_id ?? account.id;
        const on = t ? t.shown : i === 0;
        const classes = [
          "strip-tab",
          on && "on",
          t?.working && "working",
          (t?.unseen || t?.unread) && "unseen",
          t?.attention && "attention",
          t?.takeover && "takeover",
          t?.asleep && "asleep",
        ]
          .filter(Boolean)
          .join(" ");
        return (
          <div
            key={tabId}
            className={classes}
            onClick={() => onOpen(tabId)}
            title={t?.attention ? `Muse needs you: ${t.attention}` : t?.url || account.label}
          >
            <span className="tab-icon">
              <TabIcon tab={t} fallback={page ? "•" : account.label} />
            </span>
            <span className="strip-label">
              {page ? t?.title || shortUrl(t?.url ?? "") || "New tab" : account.label}
            </span>
            {(t?.working || t?.unseen || t?.unread || t?.attention) && <span className="strip-dot" />}
            {page && (
              <button
                className="strip-close"
                onClick={(e) => {
                  e.stopPropagation();
                  onClose(tabId);
                }}
                title="Close tab"
              >
                ×
              </button>
            )}
          </div>
        );
      })}
    </div>
  );
}
