import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./fonts";
import { refreshUsage, useUsageTracking } from "./usage";
import "./App.css";
import "./riviera.css";
import { Avatars, Favicon, Mark } from "./components/bits";
import { Icon } from "./components/icons";
import { Palette, type Command } from "./components/Palette";
import { RecordBar } from "./components/RecordBar";
import { useLiveRuns } from "./components/RunBits";
import { PageBar } from "./components/PageBar";
import { TopBar, type Ask } from "./components/TopBar";
import { useCommand, useTauriEvent } from "./hooks";
import {
  BESIDE_PX,
  hueFor,
  loadAccounts,
  loadFinished,
  museDisplayName,
  shortUrl,
  STORAGE_ACCOUNTS,
  STORAGE_ACTIVE,
  STORAGE_FINISHED,
} from "./storage";
import type { Account, Approvals, Meeting, TabStatus, View } from "./types";
import { Call, inMeeting, Join } from "./views/MeetingView";
import { NowView } from "./views/NowView";
import { SettingsView } from "./views/SettingsView";
import { initTheme } from "./theme";
import { SkillsView } from "./views/SkillsView";
import { WorkflowsView, type Desk } from "./views/WorkflowsView";
import type { Taping } from "./workflow";
import { DebugView } from "./views/DebugView";

type ShellState = { accounts: Account[]; activeId: string };

function initialState(): ShellState {
  const accounts = loadAccounts();
  const saved = localStorage.getItem(STORAGE_ACTIVE);
  const activeId = saved && accounts.some((a) => a.id === saved) ? saved : accounts[0].id;
  return { accounts, activeId };
}

/** Each account's Muse picture, fetched again when it changes. */
function useAvatars(tabs: TabStatus[]) {
  const [pictures, setPictures] = useState<Record<string, string>>({});
  const wanted = tabs
    .filter((t) => t.kind === "chat" && t.avatar)
    .map((t) => `${t.account_id}:${t.avatar}`)
    .sort()
    .join(",");
  useEffect(() => {
    let stale = false;
    const made: string[] = [];
    void Promise.all(
      wanted.split(",").filter(Boolean).map(async (entry) => {
        const account = entry.slice(0, entry.lastIndexOf(":"));
        try {
          const url = URL.createObjectURL(new Blob([await invoke<ArrayBuffer>("muse_avatar", { account })]));
          made.push(url);
          return [account, url] as const;
        } catch {
          return null;
        }
      }),
    ).then((found) => {
      if (!stale) setPictures(Object.fromEntries(found.filter((f) => f !== null)));
    });
    return () => {
      stale = true;
      // After the new pictures are on screen.
      window.setTimeout(() => made.forEach(URL.revokeObjectURL), 5000);
    };
  }, [wanted]);
  return pictures;
}

/** What Muses finished lately, kept on this computer for the Now screen. */
function useFinished() {
  const [finished, setFinished] = useState(loadFinished);
  useTauriEvent<{ account_id: string; title: string | null }>("app://finished", ({ account_id, title }) => {
    const next = [{ account: account_id, title, at: Date.now() }, ...loadFinished()].slice(0, 20);
    localStorage.setItem(STORAGE_FINISHED, JSON.stringify(next));
    setFinished(next);
    void refreshUsage(account_id, 30_000);
  });
  return finished;
}

initTheme();

export default function App() {
  const [shell, setShell] = useState<ShellState>(initialState);
  const { accounts, activeId } = shell;
  const [tabs, setTabs] = useState<TabStatus[]>([]);
  const [view, setView] = useState<View>(() => localStorage.getItem("muse-client.last-view") === "chat" ? "chat" : "now");
  useEffect(() => { localStorage.setItem("muse-client.last-view", view); }, [view]);
  const [palette, setPalette] = useState(false);
  const [section, setSection] = useState("look");
  useUsageTracking(tabs);
  const finished = useFinished();
  const [desk, setDesk] = useState<Desk>({});
  const runs = useLiveRuns();
  const [taping] = useCommand<Taping>("workflow_record_state");
  const [changedTaping, setTaping] = useState<Taping>();
  useTauriEvent<Taping>("workflow://recording", setTaping);
  const tape = changedTaping ?? taping;

  // One Muse on screen at a time: the active account.
  const visibleIds = [activeId];

  // Persist shell state.
  useEffect(() => {
    localStorage.setItem(STORAGE_ACCOUNTS, JSON.stringify(accounts));
    localStorage.setItem(STORAGE_ACTIVE, activeId);
  }, [accounts, activeId]);

  // Tab status (src-tauri/src/tabs.rs). No polling: re-read on each
  // tabs://changed event, plus one timer for when a "working" state ends.
  const tabsReady = useRef(false);
  const tabsTimer = useRef<number | undefined>(undefined);
  const tabReads = useRef({ started: 0, applied: 0 });
  const refreshTabs = useCallback(async () => {
    if (!tabsReady.current) return;
    const version = ++tabReads.current.started;
    try {
      const list = await invoke<TabStatus[]>("get_tabs_status");
      if (version < tabReads.current.applied) return;
      tabReads.current.applied = version;
      setTabs(list);
      window.clearTimeout(tabsTimer.current);
      const left = list.filter((t) => t.working && t.working_ms_left > 0).map((t) => t.working_ms_left);
      if (left.length > 0) {
        tabsTimer.current = window.setTimeout(() => void refreshTabs(), Math.min(...left) + 50);
      }
    } catch (e) {
      console.error("failed to read tab status", e);
    }
  }, []);
  useEffect(() => () => window.clearTimeout(tabsTimer.current), []);

  // While Muse works in a page tab, a veil in that page swallows the user's
  // clicks and keys until they press "Take over" (src-tauri/src/tabs.rs).
  const veiled = useRef(new Set<string>());
  useEffect(() => {
    const existing = new Set(tabs.map((t) => t.tab_id));
    const want = new Set(tabs.filter((t) => t.kind === "page" && t.working && !t.takeover && !t.asleep).map((t) => t.tab_id));
    for (const id of want) if (!veiled.current.has(id)) void invoke("veil_tab", { tabId: id, on: true }).catch(console.error);
    for (const id of veiled.current) if (!want.has(id) && existing.has(id)) void invoke("veil_tab", { tabId: id, on: false }).catch(console.error);
    veiled.current = want;
  }, [tabs]);
  const tabFrame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(tabFrame.current), []);
  useTauriEvent("tabs://changed", () => {
    if (tabFrame.current) return;
    tabFrame.current = requestAnimationFrame(() => {
      tabFrame.current = 0;
      void refreshTabs();
    });
  });

  // Tell Rust about the accounts and which are on screen.
  // Only the visible ones get a webview; the rest load when first opened.
  const panes = visibleIds.join(",");
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await invoke("sync_accounts", { accounts });
        if (cancelled) return;
        await invoke("set_visible_accounts", { ids: panes.split(",") });
        if (cancelled) return;
        tabsReady.current = true;
        void refreshTabs();
        for (const a of accounts) void invoke("set_account_skills", { id: a.id }).catch(console.error);
      } catch (e) {
        console.error("failed to sync accounts", e);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [accounts, panes, refreshTabs]);

  // Panes are drawn above this interface, so hide them under screens and dialogs.
  const covered = view !== "chat" || palette;
  useEffect(() => void invoke("set_covered", { covered }).catch(console.error), [covered]);

  const [approvals] = useCommand<Approvals>("get_approvals", {}, "approvals://changed");

  const pending = approvals?.pending ?? [];

  // Read once; after that each change brings the whole meeting with it.
  const [meet] = useCommand<{ meeting: Meeting | null }>("meet_state");
  const [changedMeeting, setMeeting] = useState<Meeting | null>();
  useTauriEvent<Meeting | null>("meet://changed", setMeeting);
  const meeting = changedMeeting === undefined ? (meet?.meeting ?? null) : changedMeeting;

  const avatars = useAvatars(tabs);
  const chatOf = (id: string) => tabs.find((t) => t.kind === "chat" && t.account_id === id);
  const shown = tabs.find((t) => t.account_id === activeId && t.shown);
  const museNameOf = (id: string) => chatOf(id)?.muse_name;
  const nameOf = (id: string) => museDisplayName(accounts.find((a) => a.id === id)?.label ?? "Muse", museNameOf(id));

  /** Put a tab on screen, leaving whatever screen was open. */
  function show(tabId: string, accountId: string) {
    setView("chat");
    if (!visibleIds.includes(accountId)) {
      setShell((prev) => ({ ...prev, activeId: accountId }));
    }
    void invoke("show_tab", { tabId }).catch((e) => console.error("show tab failed", e));
  }
  // Quick ask's "Open in chat" (quick.rs).
  useTauriEvent<string>("quick://open", (accountId) => {
    if (accounts.some((a) => a.id === accountId)) show(accountId, accountId);
  });
  // Top pill's "Open in Muse" (pill.rs): Rust switches that account's chat to
  // the dedicated pill session before emitting this event.
  useTauriEvent<{ account: string; session: string | null }>("pill://open", ({ account }) => {
    setPalette(false);
    if (accounts.some((a) => a.id === account)) show(account, account);
  });
  function switchTo(accountId: string) {
    setView("chat");
    setShell((prev) => ({ ...prev, activeId: accountId }));
  }
  function newTab(accountId: string) {
    switchTo(accountId);
    void invoke("open_new_tab", { accountId }).catch(console.error);
  }
  function openUrl(url: string) {
    setView("chat");
    void invoke("open_tab", { accountId: activeId, url, show: true }).catch(console.error);
  }
  function openDesk(next: Desk) {
    setPalette(false);
    setDesk(next);
    setView("workflows");
  }
  // From a notification, or one Muse started while you were looking.
  useTauriEvent<string>("workflow://open", (id) => {
    const run = runs.find((r) => r.id === id);
    if (run) return openDesk({ flow: run.workflow, run: id });
    void invoke<{ workflow: string }>("workflow_run_get", { run: id }).then((r) => openDesk({ flow: r.workflow, run: id })).catch(console.error);
  });
  // You went to a run's page to do something for it: once that is done, back
  // to the run.
  const helping = useRef<string | null>(null);
  function help(run: { id: string; tab: string | null; account: string }) {
    if (!run.tab) return;
    show(run.tab, run.account);
    helping.current = run.id;
  }
  useTauriEvent<{ id: string; workflow: string; waiting: unknown }>("workflow://run", (run) => {
    if (run.id !== helping.current || run.waiting) return;
    helping.current = null;
    if (view === "chat") openDesk({ flow: run.workflow, run: run.id });
  });
  function openSettings(at: string) {
    setSection(at);
    setView("settings");
  }
  // A meeting starts from Settings and has the whole screen while it lasts.
  const met = !!meeting;
  useEffect(() => {
    if (met && view === "settings" && section === "meetings") setView("meetings");
    if (!met && view === "meetings") openSettings("meetings");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [met]);
  /** "Chat" goes to the chat itself, also from one of the Muse's pages. */
  function openView(next: View) {
    if (next === "chat" && view === "chat") show(activeId, activeId);
    else if (next === "meetings" && !meeting) openSettings("meetings");
    else if (next === "workflows" && view === "workflows") setDesk({});
    else setView(next);
  }

  // A notification or Ctrl+Tab wants a tab on screen.
  useTauriEvent<{ tab_id: string; account_id: string | null }>("app://reveal", ({ tab_id, account_id }) => {
    setPalette(false);
    show(tab_id, account_id ?? tab_id);
  });
  useTauriEvent("app://palette", () => setPalette((open) => !open));
  useTauriEvent<number>("app://account", (i) => {
    if (accounts[i]) switchTo(accounts[i].id);
  });

  // Ctrl+K and Ctrl+1..9 come from Rust on Linux; this covers other systems.
  const onKeyDownRef = useRef<(e: KeyboardEvent) => void>(() => {});
  onKeyDownRef.current = (e: KeyboardEvent) => {
    if (e.key === "Escape" && view !== "now" && view !== "chat" && !palette) {
      setView("chat");
      return;
    }
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
    if (e.key.toLowerCase() === "k") {
      e.preventDefault();
      setPalette((open) => !open);
    } else if (e.key.toLowerCase() === "m" && e.isTrusted && !e.repeat) {
      e.preventDefault();
      setPalette(false);
      void invoke("toggle_chat_mic", { account: activeId }).catch(console.error);
    } else if (e.key.toLowerCase() === "w" && view === "chat" && shown?.kind === "page") {
      e.preventDefault();
      void invoke("close_tab", { tabId: shown.tab_id }).catch(console.error);
    } else if (/^[1-9]$/.test(e.key) && accounts[Number(e.key) - 1]) {
      e.preventDefault();
      switchTo(accounts[Number(e.key) - 1].id);
    } else if (e.key === "Tab") {
      e.preventDefault();
      newTab(activeId);
    }
  };
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => onKeyDownRef.current(e);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // The chat on screen shows its own requests; the rest wait on Now.
  const chatInView = shown?.kind === "chat" || window.innerWidth >= BESIDE_PX;
  const seen = view === "chat" && chatInView && chatOf(activeId)?.signed_in ? activeId : null;
  // A run open on the Workflows screen asks its own questions there.
  const atHand = view === "workflows" ? desk.run : null;
  const asked = runs.find((r) => r.id === atHand)?.waiting?.approval;
  // Each question once: not the ones on screen, nor the ones the pill asks.
  const inPill = approvals?.in_pill ?? [];
  const waitingRuns = runs.filter((r) => r.waiting && r.waiting.approval === null && r.id !== atHand);
  const helpedHere = (r: (typeof runs)[number]) => view === "chat" && r.waiting?.kind === "handoff" && r.tab === shown?.tab_id;
  const asks: Ask[] = view === "now" ? [] : [
    ...pending
      .filter((r) => (!r.account || r.account !== seen) && r.id !== asked && !inPill.includes(r.id))
      .map((r) => {
        const run = r.gate ? runs.find((x) => x.waiting?.approval === r.id) : undefined;
        return {
          who: run?.name ?? (r.account ? museNameOf(r.account) || nameOf(r.account) : "Muse"),
          title: r.title,
          hue: r.account ? hueFor(accounts, r.account) : undefined,
          open: () => (run ? openDesk({ flow: run.workflow, run: run.id }) : setView("now")),
        };
      }),
    ...waitingRuns
      .filter((r) => !helpedHere(r))
      .map((r) => ({ who: r.name, title: r.waiting!.title, hue: hueFor(accounts, r.account), open: () => openDesk({ flow: r.workflow, run: r.id }) })),
    ...tabs
      .filter((t) => t.attention && !(view === "chat" && t === shown) && !runs.some((r) => r.waiting && r.tab === t.tab_id))
      .map((t) => ({ who: museNameOf(t.account_id) || nameOf(t.account_id), title: t.attention!, hue: hueFor(accounts, t.account_id), open: () => show(t.tab_id, t.account_id) })),
  ];

  const paused = tabs.some((t) => t.takeover);
  const commands: Command[] = !palette ? [] : [
    ...accounts.map((a) => ({
      key: "account:" + a.id, label: a.label, hint: "Account · " + nameOf(a.id),
      icon: <Mark name={nameOf(a.id)} hue={hueFor(accounts, a.id)} size={20} account={a.id} />,
      run: () => show(chatOf(a.id)?.tab_id ?? a.id, a.id),
    })),
    ...accounts.flatMap((a) =>
      tabs
        .filter((t) => t.account_id === a.id)
        .map((t) => ({
          key: t.tab_id,
          label: t.kind === "chat" ? `Chat with ${nameOf(a.id)}` : t.title || shortUrl(t.url) || "New tab",
          hint: t.kind === "chat" ? "Chat" : `${a.label}, ${shortUrl(t.url) || "new tab"}`,
          icon:
            t.kind === "chat" ? (
              <Mark name={museNameOf(a.id) || a.label} hue={hueFor(accounts, a.id)} size={20} account={a.id} />
            ) : (
              <Favicon url={t.url} />
            ),
          run: () => show(t.tab_id, a.id),
        })),
    ),
    { key: "new", label: "New tab", hint: "Action", icon: <Icon name="plus" />, run: () => newTab(activeId) },
    {
      key: "dictate",
      label: `Dictate to ${nameOf(activeId)}`,
      hint: "Ctrl M",
      icon: <Icon name="mic" />,
      run: () => void invoke("toggle_chat_mic", { account: activeId }).catch(console.error),
    },
    {
      key: "reload-chat",
      label: `Reload the chat with ${nameOf(activeId)}`,
      hint: "Action",
      icon: <Icon name="reload" />,
      run: () => void invoke("browser_reload", { id: activeId }).catch(console.error),
    },
    {
      key: "pause",
      label: paused ? "Let Muse act again" : "Pause Muse everywhere",
      hint: "Action",
      icon: <Icon name={paused ? "play" : "pause"} />,
      run: () => void invoke("set_all_takeover", { on: !paused }).catch(console.error),
    },
    { key: "usage", label: "Usage", hint: "Settings", icon: <Icon name="usage" />, run: () => openSettings("usage") },
    { key: "skills", label: "Skills", hint: "Settings", icon: <Icon name="skills" />, run: () => openSettings("skills") },
    ...(["now", "workflows", "settings", "debug"] as View[]).map((v) => ({
      key: v,
      label: v.charAt(0).toUpperCase() + v.slice(1),
      hint: "Screen",
      icon: <Icon name={v} />,
      run: () => openView(v),
    })),
  ];


  return (
    <Avatars.Provider value={avatars}>
    <div className="app">
      {tape?.on ? (
        <RecordBar
          taping={tape}
          onPage={() => show(tape.tab, tape.account)}
          onDone={(draft) => (draft ? openDesk({ draft, edit: true }) : openDesk({}))}
        />
      ) : <TopBar
        accounts={accounts}
        activeId={activeId}
        tabs={tabs}
        approvals={pending}
        asks={asks}
        meeting={meeting && { live: inMeeting(meeting) }}
        runs={runs}
        view={view}
        onShow={show}
        onView={openView}
        onRun={(run) => openDesk({ flow: run.workflow, run: run.id })}
        onPalette={() => setPalette(true)}
      />}

      <main className="content">
        {view === "now" && <NowView accounts={accounts} tabs={tabs} approvals={pending} finished={finished} runs={runs} onShow={show} onDesk={openDesk} onView={openView} />}
        {view === "workflows" && <WorkflowsView accounts={accounts} tabs={tabs} activeId={activeId} desk={desk} onDesk={setDesk} onShow={show} onHelp={help} onUrl={openUrl} />}
        {view === "meetings" && meeting && <Call meeting={meeting} accounts={accounts} />}
        {view === "debug" && <DebugView />}
        {view === "settings" && (
          <SettingsView
            accounts={accounts}
            museNameOf={museNameOf}
            section={section}
            onSection={setSection}
            skills={<SkillsView accounts={accounts} activeId={activeId} museNameOf={museNameOf} />}
            meetings={
              meeting ? (
                <section className="group">
                  <h2>Meetings</h2>
                  <p>{meeting.muse} is at {meeting.title || "a meeting"}.</p>
                  <button className="button primary" onClick={() => setView("meetings")}>Open the meeting</button>
                </section>
              ) : (
                <Join accounts={accounts} tabs={tabs} />
              )
            }
            onAdd={() => {
              const account: Account = { id: crypto.randomUUID(), label: `Account ${accounts.length + 1}` };
              setShell({ accounts: [...accounts, account], activeId: account.id });
            }}
            onDebug={() => setView("debug")}
            onRename={(id, label) => setShell({ accounts: accounts.map((a) => (a.id === id ? { ...a, label } : a)), activeId })}
            onRemove={(id) => {
              const rest = accounts.filter((a) => a.id !== id);
              if (rest.length > 0) setShell({ accounts: rest, activeId: activeId === id ? rest[0].id : activeId });
            }}
          />
        )}
        {/* The chat has its own header and covers its part of this area; the
            page beside it starts under this bar (lib.rs). */}
        {view === "chat" && shown?.kind === "page" && (
          <PageBar accounts={accounts} pages={tabs.filter((t) => t.kind === "page" && t.account_id === activeId)} tab={shown} hue={hueFor(accounts, activeId)} onShow={show} />
        )}
      </main>

      {palette && <Palette accounts={accounts} show={show} openFlow={(flow) => openDesk({ flow })} commands={commands} openUrl={openUrl} onClose={() => setPalette(false)} />}
    </div>
    </Avatars.Provider>
  );
}
