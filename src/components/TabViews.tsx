import { useState } from "react";
import { faviconFor, museDisplayName, shortUrl } from "../storage";
import type { Account, TabStatus } from "../types";

/** A tab's favicon, or the first letter of its name when there is none. */
export function TabIcon({ tab, fallback }: { tab: TabStatus | undefined; fallback: string }) {
  const [broken, setBroken] = useState(false);
  const icon = tab && !broken ? faviconFor(tab.url) : null;
  return icon ? <img src={icon} alt="" onError={() => setBroken(true)} /> : <>{fallback.charAt(0).toUpperCase()}</>;
}

function statusLine(
  t: TabStatus | undefined,
  page: boolean,
  who: string,
  labelOf: (id: string) => string,
) {
  if (!t) return { state: "idle", text: "Not opened yet" };
  if (t.takeover) return { state: "takeover", text: "You're in control" };
  if (t.working) return { state: "working", text: `${who} is working` };
  if (t.claimed_by) return { state: "claimed", text: `Claimed by ${labelOf(t.claimed_by)}` };
  if (t.asleep) return { state: "asleep", text: "Asleep · opens instantly" };
  if (t.unread) return { state: "unread", text: "New activity" };
  return { state: "idle", text: page && t.by_muse ? `Opened by ${who}` : "Idle" };
}

/** One row in the sidebar Tabs panel: an account's chat, or a page tab under it. */
export function TabRow({
  tab,
  account,
  onScreen,
  labelOf,
  museNameOf,
  onOpen,
  onTakeover,
  onCall,
  onClose,
}: {
  tab: TabStatus | undefined;
  account: Account;
  onScreen: boolean;
  labelOf: (id: string) => string;
  museNameOf: (id: string) => string | null | undefined;
  onOpen: () => void;
  onTakeover: (t: TabStatus, on: boolean) => void;
  onCall: (t: TabStatus) => void;
  onClose: (tabId: string) => void;
}) {
  const page = tab?.kind === "page";
  const tabId = tab?.tab_id ?? account.id;
  const whoId = tab?.muse_by ?? account.id;
  const who = museDisplayName(labelOf(whoId), tab?.muse_name ?? museNameOf(whoId));
  const urlLabel = tab?.url ? shortUrl(tab.url) : "";
  const ownMuse = museNameOf(account.id)?.trim();
  const chatTitle =
    ownMuse && ownMuse.toLowerCase() !== account.label.trim().toLowerCase()
      ? `${ownMuse} · ${tab?.title || "Muse"}`
      : tab?.title || "Untitled";
  const status = statusLine(tab, page, who, labelOf);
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
    <div className={classes} onClick={onOpen} title={urlLabel || tab?.title || account.label}>
      <span className="tab-icon">
        <TabIcon tab={tab} fallback={page ? "•" : account.label} />
      </span>
      <span className="tab-text">
        <span className="tab-line">
          {page ? (
            <span className="tab-title">{tab?.title || urlLabel || "New tab"}</span>
          ) : (
            <span className="tab-account">{account.label}</span>
          )}
          {(tab?.unseen || tab?.unread) && <span className="tab-new">new</span>}
        </span>
        {tab?.muse_here && (
          <span className="tab-here" title={`${who} is working on this tab`}>
            {who} is here
          </span>
        )}
        {!page && <span className="tab-title">{chatTitle}</span>}
        {urlLabel && <span className="tab-url">{urlLabel}</span>}
        {tab?.attention ? (
          <span className="tab-attn">{who} needs you: {tab.attention}</span>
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
            className="tab-call"
            onClick={(e) => {
              e.stopPropagation();
              onCall(tab);
            }}
            title="Call a Muse to this tab"
          >
            Call
          </button>
        )}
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
  labelOf,
  museNameOf,
  onOpen,
  onClose,
  onNewTab,
  onCallMuse,
}: {
  account: Account;
  tabs: (TabStatus | undefined)[];
  labelOf: (id: string) => string;
  museNameOf: (id: string) => string | null | undefined;
  onOpen: (tabId: string) => void;
  onClose: (tabId: string) => void;
  onNewTab: () => void;
  onCallMuse: (tabId: string) => void;
}) {
  const shownTabId = tabs.find((t) => t?.shown)?.tab_id ?? account.id;
  return (
    <div className="pane-strip">
      {tabs.map((t, i) => {
        const page = t?.kind === "page";
        const tabId = t?.tab_id ?? account.id;
        const on = t ? t.shown : i === 0;
        const urlLabel = t?.url ? shortUrl(t.url) : "";
        const whoId = t?.muse_by ?? account.id;
        const rawMuseName = (t?.muse_name ?? museNameOf(whoId))?.trim();
        const fullWho = museDisplayName(labelOf(whoId), rawMuseName);
        const stripWho = page
          ? fullWho
          : rawMuseName && rawMuseName.toLowerCase() !== account.label.trim().toLowerCase()
            ? rawMuseName
            : "";
        const badge = t?.working
          ? { cls: "working", text: stripWho ? `${stripWho} · working` : "Working" }
          : t?.muse_here
            ? { cls: "here", text: stripWho ? `${stripWho} · here` : "Here" }
            : t?.attention
              ? { cls: "attention", text: stripWho ? `${stripWho} · needs you` : "Needs you" }
              : page && t?.by_muse
                ? { cls: "by-muse", text: fullWho }
                : null;
        const tip = t?.attention
          ? `${fullWho} needs you: ${t.attention}`
          : t?.working
            ? `${fullWho} is working on this tab${urlLabel ? ` — ${urlLabel}` : ""}`
            : t?.muse_here
              ? `${fullWho} is here${urlLabel ? ` — ${urlLabel}` : ""}`
              : urlLabel || account.label;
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
            title={tip}
          >
            <span className="tab-icon">
              <TabIcon tab={t} fallback={page ? "•" : account.label} />
            </span>
            <span className="strip-label">
              {page ? t?.title || urlLabel || "New tab" : account.label}
            </span>
            {badge && <span className={`strip-badge ${badge.cls}`}>{badge.text}</span>}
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
      <button className="strip-add" onClick={onNewTab} title="New tab (Ctrl+Tab)">
        +
      </button>
      <button
        className="strip-call"
        onClick={() => onCallMuse(shownTabId)}
        title="Call a Muse to work on this tab"
      >
        Call Muse
      </button>
    </div>
  );
}
