import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type CSSProperties } from "react";
import { useCommand, useTauriEvent } from "../hooks";
import { sceneOf } from "../theme";
import type { Settings } from "../types";
import { museOf } from "../status";
import { hueFor } from "../storage";
import type { Account, Approval, TabStatus, View } from "../types";
import { isOver, type Run } from "../workflow";
import { Mark } from "./bits";
import { Icon } from "./icons";

const NAV: { view: View; label: string }[] = [
  { view: "now", label: "Today" },
  { view: "chat", label: "Chats" },
  { view: "board", label: "Board" },
  { view: "workflows", label: "Workflows" },
  { view: "usage", label: "Usage" },
];

const MEETING = { view: "meetings" as View, label: "Meetings" };

/** Something that needs you and is not on this screen. */
export type Ask = { who: string; title: string; hue?: string; open: () => void };

/** The one bar across the window: where you are, and every Muse with what it
    is doing. A Muse's pages are in its chat's Activity panel. */
export function TopBar({
  accounts,
  activeId,
  tabs,
  approvals,
  asks,
  meeting,
  runs,
  view,
  onShow,
  onView,
  onRun,
  onPalette,
}: {
  accounts: Account[];
  activeId: string;
  tabs: TabStatus[];
  approvals: Approval[];
  /** What needs you and is not on screen, the most pressing first. */
  asks: Ask[];
  /** There is a call to go back to; whether a Muse is in it now. */
  meeting: { live: boolean } | null;
  /** Workflows running now. */
  runs: Run[];
  view: View;
  onShow: (tabId: string, accountId: string) => void;
  onView: (view: View) => void;
  onRun: (run: Run) => void;
  onPalette: () => void;
}) {
  const [settings] = useCommand<Settings>("get_settings", {}, "settings://changed");
  const dark = settings?.theme.endsWith("-dark");
  const [settled, setSettled] = useState<Record<string, number>>({});
  useTauriEvent<string>("app://settled", id => {
    const until = Date.now() + 90_000;
    setSettled(previous => ({ ...previous, [id]: until }));
  });
  useEffect(() => {
    const next = Object.values(settled);
    if (!next.length) return;
    const timer = window.setTimeout(() => {
      setSettled(old => Object.fromEntries(Object.entries(old).filter(([, until]) => until > Date.now())));
    }, Math.max(0, Math.min(...next) - Date.now()));
    return () => clearTimeout(timer);
  }, [settled]);
  useEffect(() => {
    setSettled(old => {
      const running = tabs.filter(t => t.kind === "chat" && t.phase === "working" && old[t.account_id]);
      if (!running.length) return old;
      const next = { ...old };
      for (const tab of running) delete next[tab.account_id];
      return next;
    });
  }, [tabs]);
  const paused = tabs.some((t) => t.takeover);
  const run = runs.find((r) => r.waiting) ?? runs[0];
  return (
    <header className="top">
      <button className="pill brand" title="Today" onClick={() => onView("now")}><i /><span>Muse</span></button>
      <nav className="pill top-nav" aria-label="Screens">
        {[...NAV, MEETING].map((n) => (
          <button
            key={n.view}
            aria-current={view === n.view ? "page" : undefined}
            aria-label={n.label}
            title={n.label}
            onClick={() => onView(n.view)}
          >
            <Icon name={n.view} size={17} />
            <span>{n.label}</span>
            {n.view === "workflows" && runs.length > 0 && <span className="live-dot" aria-label="Running" />}
            {n.view === "meetings" && meeting?.live && <span className="live-dot" aria-label="In a call" />}
          </button>
        ))}
      </nav>
      <span className="top-gap" />
      {asks.length > 0 ? <AskPill asks={asks} /> : view === "chat" && run && <RunPill run={run} hue={hueFor(accounts, run.account)} onOpen={onRun} />}
      <div className="pill top-muses">
        <div className="muses">
          {accounts.map((a) => {
            const { chat, status } = museOf(a.id, tabs, approvals.some((r) => r.account === a.id));
            const done = chat?.phase === "idle" && chat.signed_in && status.tone !== "wait" && status.tone !== "work" && !!settled[a.id];
            const activity = done ? "Finished" : status.text;
            const name = chat?.muse_name || a.label;
            const hue = hueFor(accounts, a.id);
            return (
              <button
                key={a.id}
                className="muse"
                style={{ "--hue": hue } as CSSProperties}
                aria-current={view === "chat" && a.id === activeId}
                aria-label={`${name}: ${activity}`}
                title={[name === a.label ? name : `${name} (${a.label})`, activity].join("\n")}
                onClick={() => onShow(a.id, a.id)}
              >
                <Mark name={name} hue={hue} size={32} account={a.id} />
                <span className="muse-name">{name}</span>
                <span role="status" className="muse-state">
                  {done ? <span className="finished"><Icon name="check" /><span>Finished</span></span>
                    : status.tone === "work" ? <span className="working-label">Working</span> : null}
                </span>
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
        {settings && sceneOf(settings.theme) && (
          <button className="icon-button" title={dark ? "Light mode" : "Dark mode"} aria-label={dark ? "Light mode" : "Dark mode"}
            onClick={() => {
              const theme = dark ? settings.theme.slice(0, -5) : settings.theme + "-dark";
              void invoke("set_settings", { settings: { ...settings, theme } }).catch(console.error);
            }}>
            <Icon name={dark ? "sun" : "moon"} />
          </button>
        )}
        <button className={`icon-button${view === "settings" ? " on" : ""}`} onClick={() => onView("settings")} title="Settings" aria-label="Settings">
          <Icon name="settings" />
        </button>
      </div>
    </header>
  );
}

/** A question that waits elsewhere in the app, and the way to it. It is not
    answered here: you see what you say yes to first. */
function AskPill({ asks }: { asks: Ask[] }) {
  const [ask] = asks;
  return (
    <div className="pill run-pill ask-pill" style={{ "--hue": ask.hue ?? "var(--text)" } as CSSProperties}>
      <span className="ask-words" role="status">
        <span className="dot wait" aria-hidden="true" />
        <span title={ask.title}><strong>{ask.who}</strong> {ask.title}</span>
        {asks.length > 1 && <small>{asks.length - 1} more</small>}
      </span>
      <button className="button primary small" onClick={ask.open}>Answer</button>
    </div>
  );
}

/** A running workflow while you are in its page: what it does or needs, and
    the way back to it. */
function RunPill({ run, hue, onOpen }: { run: Run; hue: string; onOpen: (run: Run) => void }) {
  if (isOver(run.status)) return null;
  const w = run.waiting;
  const goOn = w?.kind === "handoff" ? w.options[0] : undefined;
  const last = run.trail[run.trail.length - 1];
  const doing = w?.title ?? last?.note ?? last?.title ?? run.name;
  return (
    <div className="pill run-pill" style={{ "--hue": hue } as CSSProperties}>
      <button className="run-pill-open" onClick={() => onOpen(run)} title={`${run.name}: back to the workflow`}>
        <span className={w ? "dot wait" : "live-dot"} aria-hidden="true" />
        <span role="status">{doing}{run.trail.length > 0 && <small>{` · step ${run.trail.length} of ${run.flow.steps.length}`}</small>}</span>
      </button>
      {goOn && <button className="button primary small" onClick={() => void invoke("workflow_answer", { run: run.id, answer: goOn }).catch(console.error)}>{goOn}</button>}
    </div>
  );
}
