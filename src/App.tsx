import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "@fontsource-variable/figtree";
import "@fontsource-variable/newsreader";
import "@fontsource-variable/newsreader/wght-italic.css";
import "./App.css";
import { Avatars, Favicon, Mark } from "./components/bits";
import { Icon } from "./components/icons";
import { Palette, type Command } from "./components/Palette";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { useCommand, useTauriEvent } from "./hooks";
import {
  hueFor,
  loadAccounts,
  museDisplayName,
  shortUrl,
  SIDEBAR,
  STORAGE_ACCOUNTS,
  STORAGE_ACTIVE,
  STORAGE_SIDEBAR,
  TOOLBAR_HEIGHT_PX,
} from "./storage";
import type { Account, Approvals, Settings, TabStatus, View } from "./types";
import { SettingsView } from "./views/SettingsView";
import { initTheme } from "./theme";
import { SkillsView } from "./views/SkillsView";
import { UsageView } from "./views/UsageView";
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

/** The sidebar's width: dragged here, kept in the settings, and mirrored so
    the first paint is right. Rust moves the pane beside it (lib.rs). */
function useSidebarWidth() {
  const [width, setWidth] = useState(() => Number(localStorage.getItem(STORAGE_SIDEBAR)) || SIDEBAR.usual);
  const [settings] = useCommand<Settings>("get_settings", {}, "settings://changed");
  useEffect(() => {
    if (settings?.sidebar_width) setWidth(settings.sidebar_width);
  }, [settings]);
  const resize = (next: number, done: boolean) => {
    const to = Math.round(Math.min(SIDEBAR.max, Math.max(SIDEBAR.min, next)));
    setWidth(to);
    if (done) localStorage.setItem(STORAGE_SIDEBAR, String(to));
    void invoke("set_sidebar_width", { width: to, done }).catch(console.error);
  };
  return [width, resize] as const;
}

initTheme();

export default function App() {
  const [shell, setShell] = useState<ShellState>(initialState);
  const { accounts, activeId } = shell;
  const [tabs, setTabs] = useState<TabStatus[]>([]);
  const [view, setView] = useState<View | null>(null);
  const [palette, setPalette] = useState(false);
  const [sidebarWidth, resizeSidebar] = useSidebarWidth();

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
  const covered = !!view || palette;
  useEffect(() => void invoke("set_covered", { covered }).catch(console.error), [covered]);

  const [approvals] = useCommand<Approvals>("get_approvals", {}, "approvals://changed");

  const avatars = useAvatars(tabs);
  const chatOf = (id: string) => tabs.find((t) => t.kind === "chat" && t.account_id === id);
  const shown = tabs.find((t) => t.account_id === activeId && t.shown);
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
  // Quick ask's "Open in chat" (quick.rs).
  useTauriEvent<string>("quick://open", (accountId) => {
    if (accounts.some((a) => a.id === accountId)) show(accountId, accountId);
  });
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
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" && view && !palette) {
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
    ...(["skills", "usage", "settings", "debug"] as View[]).map((v) => ({
      key: v,
      label: v.charAt(0).toUpperCase() + v.slice(1),
      hint: "Screen",
      icon: <Icon name={v} />,
      run: () => openView(v),
    })),
  ];


  return (
    <Avatars.Provider value={avatars}>
    <div className="app" style={{ gridTemplateColumns: `min(${sidebarWidth}px, 50vw) minmax(0, 1fr)` }}>
      <Sidebar
        accounts={accounts}
        activeId={activeId}
        visibleIds={visibleIds}
        tabs={tabs}
        approvals={approvals?.pending ?? []}
        chatOnScreen={!view && shown?.kind === "chat" && shown.signed_in ? activeId : null}
        width={sidebarWidth}
        onResize={resizeSidebar}
        view={view}
        badges={{}}
        onShow={show}
        onNewTab={newTab}
        onView={openView}
        onPalette={() => setPalette(true)}
      />

      <main className="content">
        {view === "skills" && <SkillsView accounts={accounts} activeId={activeId} museNameOf={museNameOf} />}
        {view === "usage" && <UsageView accounts={accounts} museNameOf={museNameOf} />}
        {view === "debug" && <DebugView />}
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
        {/* The chat has its own header and covers this whole area (lib.rs). */}
        {!view && shown?.kind === "page" && (
          <div className="toolbars" style={{ height: TOOLBAR_HEIGHT_PX }}>
            <Toolbar accounts={accounts} tab={shown} hue={hueFor(accounts, activeId)} />
          </div>
        )}
      </main>

      {palette && <Palette commands={commands} openUrl={openUrl} onClose={() => setPalette(false)} />}
    </div>
    </Avatars.Provider>
  );
}
