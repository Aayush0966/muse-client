import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "@fontsource-variable/figtree";
import "@fontsource-variable/newsreader";
import "@fontsource-variable/newsreader/wght-italic.css";
import "./App.css";
import { AskMuse } from "./components/AskMuse";
import { Avatars } from "./components/bits";
import { Palette, type Command } from "./components/Palette";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { useCommand, useTauriEvent } from "./hooks";
import {
  fileName,
  hueFor,
  loadAccounts,
  loadAttached,
  loadBool,
  museDisplayName,
  shortUrl,
  SIDEBAR_WIDTH_PX,
  STORAGE_ACCOUNTS,
  STORAGE_ACTIVE,
  STORAGE_ATTACHED,
  STORAGE_SPLIT,
  TOOLBAR_HEIGHT_PX,
} from "./storage";
import type { Account, AgentConfig, Approvals, AttachedFile, TabStatus, View } from "./types";
import { SettingsView } from "./views/SettingsView";
import { SharedView } from "./views/SharedView";
import { SkillsView } from "./views/SkillsView";
import { UsageView } from "./views/UsageView";
import { DebugView } from "./views/DebugView";
import { ActivityView } from "./views/ActivityView";

// The generated-interface engine is large; it loads when one of its screens opens.
const WorkspaceView = lazy(() => import("./genui/workspace/WorkspaceView").then((m) => ({ default: m.WorkspaceView })));
const PlaygroundView = lazy(() => import("./genui/playground/PlaygroundView").then((m) => ({ default: m.PlaygroundView })));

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

export default function App() {
  const [shell, setShell] = useState<ShellState>(initialState);
  const { accounts, activeId } = shell;
  const [split, setSplit] = useState<boolean>(() => loadBool(STORAGE_SPLIT));
  const [attached, setAttached] = useState<AttachedFile[]>(loadAttached);
  const [tabs, setTabs] = useState<TabStatus[]>([]);
  const [view, setView] = useState<View | null>(null);
  const [palette, setPalette] = useState(false);
  const [asking, setAsking] = useState<{ tabId: string; accountId: string } | null>(null);

  const otherId = accounts.find((a) => a.id !== activeId)?.id;
  // The active account is first (the left pane); the bridge relies on that.
  const visibleIds = split && otherId ? [activeId, otherId] : [activeId];

  // Persist shell state.
  useEffect(() => {
    localStorage.setItem(STORAGE_ACCOUNTS, JSON.stringify(accounts));
    localStorage.setItem(STORAGE_ACTIVE, activeId);
  }, [accounts, activeId]);
  useEffect(() => localStorage.setItem(STORAGE_SPLIT, JSON.stringify(split)), [split]);
  useEffect(() => localStorage.setItem(STORAGE_ATTACHED, JSON.stringify(attached)), [attached]);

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
    const want = new Set(tabs.filter((t) => t.kind === "page" && t.working && !t.takeover && !t.asleep).map((t) => t.tab_id));
    for (const id of want) if (!veiled.current.has(id)) void invoke("veil_tab", { tabId: id, on: true }).catch(console.error);
    for (const id of veiled.current) if (!want.has(id)) void invoke("veil_tab", { tabId: id, on: false }).catch(console.error);
    veiled.current = want;
  }, [tabs]);
  useTauriEvent("tabs://changed", () => void refreshTabs());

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
  const covered = !!view || palette || !!asking;
  useEffect(() => void invoke("set_covered", { covered }).catch(console.error), [covered]);

  const [approvals] = useCommand<Approvals>("get_approvals", {}, "approvals://changed");
  const [config] = useCommand<AgentConfig>("get_agent_config", { accounts: accounts.map((a) => a.id) }, "agents://changed");

  const avatars = useAvatars(tabs);
  const chatOf = (id: string) => tabs.find((t) => t.kind === "chat" && t.account_id === id);
  const shownTab = (id: string) => tabs.find((t) => t.account_id === id && t.shown);
  const museNameOf = (id: string) => chatOf(id)?.muse_name;
  const nameOf = (id: string) => museDisplayName(accounts.find((a) => a.id === id)?.label ?? "Muse", museNameOf(id));

  /** Put a tab on screen, leaving whatever screen was open. */
  function show(tabId: string, accountId: string) {
    setView(null);
    if (!visibleIds.includes(accountId)) {
      setShell((prev) => ({ ...prev, activeId: accountId }));
    }
    void invoke("show_tab", { tabId }).catch((e) => console.error("show tab failed", e));
  }
  function switchTo(accountId: string) {
    setView(null);
    setShell((prev) => ({ ...prev, activeId: accountId }));
  }
  function newTab(accountId: string) {
    switchTo(accountId);
    void invoke("open_new_tab", { accountId }).catch(console.error);
  }
  function openUrl(url: string) {
    setView(null);
    void invoke("open_tab", { accountId: activeId, url, show: true }).catch(console.error);
  }
  function openView(next: View) {
    setView((current) => (current === next ? null : next));
  }
  const backToChat = () => show(activeId, activeId);

  useTauriEvent<string[]>("bridge://visible-accounts", (ids) => {
    if (!Array.isArray(ids) || ids.length === 0) return;
    setShell((prev) => (prev.accounts.some((a) => a.id === ids[0]) ? { ...prev, activeId: ids[0] } : prev));
    setSplit(ids.length > 1);
  });
  // A notification or Ctrl+Tab wants a tab on screen.
  useTauriEvent<{ tab_id: string; account_id: string | null }>("app://reveal", ({ tab_id, account_id }) => {
    setPalette(false);
    setAsking(null);
    show(tab_id, account_id ?? tab_id);
  });
  useTauriEvent("app://palette", () => setPalette((open) => !open));
  useTauriEvent<number>("app://account", (i) => {
    if (accounts[i]) switchTo(accounts[i].id);
  });

  // Files dropped on the sidebar or on a screen.
  useTauriEvent<{ paths: string[] }>("tauri://drag-drop", (payload) => {
    const paths = payload?.paths;
    if (!Array.isArray(paths)) return;
    setAttached((prev) => {
      const seen = new Set(prev.map((f) => f.path));
      return [...prev, ...paths.filter((p) => p && !seen.has(p)).map((p) => ({ path: p, name: fileName(p) }))];
    });
    setView("shared");
  });

  // Ctrl+K and Ctrl+1..9 come from Rust on Linux; this covers other systems.
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" && view && !palette && !asking) {
        setView(null);
        return;
      }
      if (!(e.ctrlKey || e.metaKey)) return;
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((open) => !open);
      } else if (/^[1-9]$/.test(e.key) && accounts[Number(e.key) - 1]) {
        e.preventDefault();
        switchTo(accounts[Number(e.key) - 1].id);
      } else if (e.key === "Tab") {
        e.preventDefault();
        newTab(activeId);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const paused = tabs.some((t) => t.takeover);
  const commands: Command[] = [
    ...accounts.flatMap((a) =>
      tabs
        .filter((t) => t.account_id === a.id)
        .map((t) => ({
          key: t.tab_id,
          label: t.kind === "chat" ? `Chat with ${nameOf(a.id)}` : t.title || shortUrl(t.url) || "New tab",
          hint: t.kind === "chat" ? "Chat" : `${a.label}, ${shortUrl(t.url) || "new tab"}`,
          run: () => show(t.tab_id, a.id),
        })),
    ),
    {
      key: "ask",
      label: "Ask Muse about this tab",
      hint: "Action",
      run: () => setAsking({ tabId: shownTab(activeId)?.tab_id ?? activeId, accountId: activeId }),
    },
    { key: "new", label: "New tab", hint: "Action", run: () => newTab(activeId) },
    ...(accounts.length > 1
      ? [{ key: "split", label: split ? "Show one Muse" : "Show two Muses side by side", hint: "Action", run: () => setSplit(!split) }]
      : []),
    {
      key: "pause",
      label: paused ? "Let Muse act again" : "Pause Muse everywhere",
      hint: "Action",
      run: () => void invoke("set_all_takeover", { on: !paused }).catch(console.error),
    },
    ...(["skills", "shared", "activity", "workspace", "playground", "usage", "settings", "debug"] as View[]).map((v) => ({
      key: v,
      label: v.charAt(0).toUpperCase() + v.slice(1),
      hint: "Screen",
      run: () => openView(v),
    })),
  ];

  const inboxCount = Object.values(config?.inbox ?? {}).reduce((sum, n) => sum + n, 0);

  return (
    <Avatars.Provider value={avatars}>
    <div className="app" style={{ gridTemplateColumns: `${SIDEBAR_WIDTH_PX}px minmax(0, 1fr)` }}>
      <Sidebar
        accounts={accounts}
        activeId={activeId}
        visibleIds={visibleIds}
        tabs={tabs}
        approvals={approvals?.pending ?? []}
        view={view}
        split={split}
        badges={{ shared: inboxCount, activity: tabs.filter((t) => t.kind === "chat" && t.working).length }}
        onShow={show}
        onNewTab={newTab}
        onView={openView}
        onSplit={() => setSplit(!split)}
        onPalette={() => setPalette(true)}
      />

      <main className="content">
        {view === "skills" && <SkillsView accounts={accounts} activeId={activeId} museNameOf={museNameOf} />}
        {view === "shared" && (
          <SharedView
            accounts={accounts}
            activeId={activeId}
            museName={nameOf(activeId)}
            onAsk={() => setAsking({ tabId: shownTab(activeId)?.tab_id ?? activeId, accountId: activeId })}
            files={attached}
            onRemoveFile={(path) => setAttached((prev) => prev.filter((f) => f.path !== path))}
            onSent={backToChat}
          />
        )}
        {view === "usage" && <UsageView accounts={accounts} museNameOf={museNameOf} />}
        {view === "debug" && <DebugView />}
        {view === "activity" && <ActivityView labels={Object.fromEntries(accounts.map((a) => [a.id, a.label]))} />}
        <Suspense fallback={null}>
          {view === "workspace" && <WorkspaceView accounts={accounts} activeId={activeId} openUrl={openUrl} onOpenChat={(id) => show(id, id)} />}
          {view === "playground" && <PlaygroundView />}
        </Suspense>
        {view === "settings" && (
          <SettingsView
            accounts={accounts}
            museNameOf={museNameOf}
            onAdd={() => {
              const account: Account = { id: crypto.randomUUID(), label: `Account ${accounts.length + 1}` };
              setShell({ accounts: [...accounts, account], activeId: account.id });
            }}
            onRename={(id, label) => setShell({ accounts: accounts.map((a) => (a.id === id ? { ...a, label } : a)), activeId })}
            onRemove={(id) => {
              const rest = accounts.filter((a) => a.id !== id);
              if (rest.length > 0) setShell({ accounts: rest, activeId: activeId === id ? rest[0].id : activeId });
            }}
          />
        )}
        {!view && (
          <div className="toolbars" style={{ height: TOOLBAR_HEIGHT_PX }}>
            {visibleIds.map((id) => (
              <Toolbar
                key={id}
                accountId={id}
                accounts={accounts}
                tab={shownTab(id)}
                hue={hueFor(accounts, id)}
                museName={nameOf(id)}
                shortName={museNameOf(id) || (accounts.find((a) => a.id === id)?.label ?? "Muse")}
                onAsk={() => setAsking({ tabId: shownTab(id)?.tab_id ?? id, accountId: id })}
              />
            ))}
          </div>
        )}
      </main>

      {palette && <Palette commands={commands} openUrl={openUrl} onClose={() => setPalette(false)} />}
      {asking && (
        <AskMuse
          accounts={accounts}
          tab={tabs.find((t) => t.tab_id === asking.tabId)}
          accountId={asking.accountId}
          museNameOf={museNameOf}
          onClose={() => setAsking(null)}
        />
      )}
    </div>
    </Avatars.Provider>
  );
}
