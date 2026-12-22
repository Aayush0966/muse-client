import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { ALLOW, ALWAYS, answerKey, DENY, expiry, inView, KEYS, READ_MS, SESSION } from "../approval";
import { hueFor, shortUrl, SIDEBAR } from "../storage";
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

/** One request, worded and ordered as in the chat (approval.ts). */
function NeedCard({ request, who, now, keys, onOpen }: { request: Approval; who: string; now: number; keys: boolean; onOpen: () => void }) {
  const answer = (allow: boolean, always = false) =>
    void invoke("answer_approval", { id: request.id, allow, always }).catch(console.error);
  const left = expiry(request.expires_at, now);
  return (
    <article className="need">
      <div className="need-who">
        {who} {request.tool || request.session ? "wants to run" : "needs your OK"}
      </div>
      <div className="need-title">{request.title}</div>
      {request.detail && request.detail !== request.title && (
        <div className={`need-detail${request.tool || request.session ? " code" : ""}`} style={request.session ? { maxHeight: 260 } : undefined}>
          {request.detail}
        </div>
      )}
      <div className="need-actions">
        <button className="button primary" title={keys ? KEYS.allow : undefined} onClick={() => answer(true)}>
          {ALLOW}
        </button>
        <button className="button" title={keys ? KEYS.deny : undefined} onClick={() => answer(false)}>
          {DENY}
        </button>
      </div>
      {request.always && (
        <button className="need-wider" onClick={() => answer(true, true)}>
          {request.tool ? ALWAYS : "Always allow"}
        </button>
      )}
      {request.session && (
        <button className="need-wider" onClick={() => answer(true, true)}>
          {SESSION}
        </button>
      )}
      <div className="need-foot">
        <span>{left}</span>
        {request.account && (
          <button className="need-go" onClick={onOpen}>
            Open chat
          </button>
        )}
      </div>
    </article>
  );
}

/** The things only you can unblock, except what the chat on screen shows. */
function NeedsYou({
  accounts,
  approvals,
  tabs,
  onShow,
}: {
  accounts: Account[];
  approvals: Approval[];
  tabs: TabStatus[];
  onShow: (tabId: string, accountId: string) => void;
}) {
  const waiting = tabs.filter((t) => t.attention);
  const first = approvals[0]?.id;
  const timed = approvals.some((r) => r.expires_at);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!timed) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [timed]);

  // Keys reach this window only while no page or chat has the keyboard, so
  // the cards mention them only then.
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const look = () => setFocused(document.hasFocus());
    window.addEventListener("focus", look);
    window.addEventListener("blur", look);
    return () => {
      window.removeEventListener("focus", look);
      window.removeEventListener("blur", look);
    };
  }, []);
  useEffect(() => {
    if (first === undefined) return;
    const since = Date.now();
    const onKey = (e: KeyboardEvent) => {
      const said = answerKey(e);
      if (!said) return;
      e.preventDefault();
      if (Date.now() - since >= READ_MS && inView(document.querySelector(".needs article"))) void invoke("answer_approval", { id: first, allow: said === "allow", always: false }).catch(console.error);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [first]);

  if (approvals.length === 0 && waiting.length === 0) return null;
  const nameOf = (id: string | null) =>
    tabs.find((t) => t.kind === "chat" && t.account_id === id)?.muse_name || accounts.find((a) => a.id === id)?.label || "Muse";
  return (
    <section className="needs" aria-label="Needs you">
      <h2>
        Needs you
        {focused && first !== undefined && (
          <span>
            <kbd>{KEYS.allow}</kbd> allow <kbd>{KEYS.deny}</kbd> don't
          </span>
        )}
      </h2>
      {approvals.map((r) => (
        <NeedCard
          key={r.id}
          request={r}
          who={nameOf(r.account)}
          now={now}
          keys={focused && r.id === first}
          onOpen={() => r.account && onShow(r.account, r.account)}
        />
      ))}
      {waiting.map((t) => (
        <button key={t.tab_id} className="need link" onClick={() => onShow(t.tab_id, t.account_id)}>
          <span className="need-who">{nameOf(t.account_id)} is waiting</span>
          <span className="need-detail">{t.attention}</span>
          <span className="need-go">Open to answer</span>
        </button>
      ))}
    </section>
  );
}

/** The sidebar's right edge: drag it, use the arrow keys, or double-click to
    go back to the usual width. */
function Edge({ width, onResize }: { width: number; onResize: (width: number, done: boolean) => void }) {
  const drag = useRef<{ from: number; width: number; now: number | null; frame: number } | null>(null);
  return (
    <div
      className="side-edge"
      role="separator"
      aria-orientation="vertical"
      aria-label="Sidebar width"
      aria-valuenow={width}
      aria-valuemin={SIDEBAR.min}
      aria-valuemax={SIDEBAR.max}
      tabIndex={0}
      title="Drag to resize. Double-click to reset."
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { from: e.clientX, width, now: null, frame: 0 };
      }}
      onPointerMove={(e) => {
        const held = drag.current;
        if (!held || (held.now === null && e.clientX === held.from)) return;
        const now = (held.now = held.width + e.clientX - held.from);
        cancelAnimationFrame(held.frame);
        held.frame = requestAnimationFrame(() => onResize(now, false));
      }}
      onLostPointerCapture={() => {
        const held = drag.current;
        drag.current = null;
        if (!held || held.now === null) return;
        cancelAnimationFrame(held.frame);
        onResize(held.now, true);
      }}
      onDoubleClick={() => onResize(SIDEBAR.usual, true)}
      onKeyDown={(e) => {
        const step = e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
        if (step) onResize(width + step, true);
      }}
    />
  );
}

export function Sidebar({
  accounts,
  activeId,
  visibleIds,
  tabs,
  approvals,
  chatOnScreen,
  width,
  onResize,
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
  /** The account whose chat is showing: its requests are answered there. */
  chatOnScreen: string | null;
  width: number;
  onResize: (width: number, done: boolean) => void;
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
        <NeedsYou accounts={accounts} approvals={approvals.filter((r) => !r.account || r.account !== chatOnScreen)} tabs={tabs} onShow={onShow} />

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
      <Edge width={width} onResize={onResize} />
    </aside>
  );
}
