import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./App.css";
import { AgentsPanel } from "./components/AgentsPanel";
import { QuickSwitcher } from "./components/QuickSwitcher";
import {
  AttachedPanel,
  NavigatePanel,
  SkillsPanel,
  ToolsPanel,
  UpdatesPanel,
} from "./components/SidebarSections";
import { PaneStrip, TabRow } from "./components/TabViews";
import {
  fileName,
  loadAccounts,
  loadAttached,
  loadBool,
  loadSkillsByAccount,
  loadStringArray,
  museDisplayName,
  shortUrl,
  SIDEBAR_WIDTH_PX,
  STORAGE_ACCOUNTS,
  STORAGE_ACTIVE,
  STORAGE_ATTACHED,
  STORAGE_SKILL_LIST,
  STORAGE_SKILLS,
  STORAGE_SPLIT,
  TABSTRIP_HEIGHT_PX,
} from "./storage";
import type { Account, AttachedFile, QuickItem, TabStatus } from "./types";

type ShellState = { accounts: Account[]; activeId: string };

function initialState(): ShellState {
  const accounts = loadAccounts();
  const saved = localStorage.getItem(STORAGE_ACTIVE);
  const activeId = saved && accounts.some((a) => a.id === saved) ? saved : accounts[0].id;
  return { accounts, activeId };
}

/** Listen to a Tauri event for the component's lifetime. */
function useTauriEvent<T>(name: string, handler: (payload: T) => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen<T>(name, (event) => latest.current(event.payload)).then((u) => {
      if (disposed) u();
      else unlisten = u;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [name]);
}

export default function App() {
  const [shell, setShell] = useState<ShellState>(initialState);
  const { accounts, activeId } = shell;
  const [split, setSplit] = useState<boolean>(() => loadBool(STORAGE_SPLIT));
  const [skillList, setSkillList] = useState<string[]>(() => loadStringArray(STORAGE_SKILL_LIST));
  const [skillsByAccount, setSkillsByAccount] = useState<Record<string, string[]>>(loadSkillsByAccount);
  const [attached, setAttached] = useState<AttachedFile[]>(loadAttached);
  const [quickOpen, setQuickOpen] = useState(false);
  const [bridgeStatus, setBridgeStatus] = useState("");
  const [tabList, setTabList] = useState<TabStatus[]>([]);
  const [callTarget, setCallTarget] = useState<{
    tabId: string;
    accountId: string;
    title: string;
    url: string;
  } | null>(null);
  const [callAgent, setCallAgent] = useState("");
  const [callNote, setCallNote] = useState("");
  const [calling, setCalling] = useState(false);
  const [callError, setCallError] = useState("");
  const callInputRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (callTarget) callInputRef.current?.focus();
  }, [callTarget]);
  const [sharing, setSharing] = useState<{ available: boolean; running: boolean; origin?: string }>({
    available: false,
    running: false,
  });
  const [sharingError, setSharingError] = useState("");
  async function tabShare(action: "start" | "stop" | "status") {
    try {
      setSharing(await invoke("gadget_session", { action }));
      if (action !== "status") setSharingError("");
    } catch (err) {
      if (action !== "status") setSharingError(String(err));
    }
  }
  useEffect(() => {
    void tabShare("status");
    const t = setInterval(() => {
      void tabShare("status");
    }, 5000);
    return () => clearInterval(t);
  }, []);

  const otherId = accounts.find((a) => a.id !== activeId)?.id;
  const activeAccount = accounts.find((a) => a.id === activeId);
  const visibleIds = split && otherId ? [activeId, otherId] : [activeId];

  // Persist shell state.
  useEffect(() => {
    localStorage.setItem(STORAGE_ACCOUNTS, JSON.stringify(accounts));
    localStorage.setItem(STORAGE_ACTIVE, activeId);
  }, [accounts, activeId]);
  useEffect(() => localStorage.setItem(STORAGE_SPLIT, JSON.stringify(split)), [split]);
  useEffect(() => localStorage.setItem(STORAGE_SKILL_LIST, JSON.stringify(skillList)), [skillList]);
  useEffect(() => localStorage.setItem(STORAGE_SKILLS, JSON.stringify(skillsByAccount)), [skillsByAccount]);
  useEffect(() => localStorage.setItem(STORAGE_ATTACHED, JSON.stringify(attached)), [attached]);

  // Tabs panel (src-tauri/src/tabs.rs). No polling: re-read on each
  // tabs://changed event, plus one timer for when a "working" state ends.
  const tabsReady = useRef(false);
  const tabsTimer = useRef<number | undefined>(undefined);
  const refreshTabs = useCallback(async () => {
    if (!tabsReady.current) return;
    try {
      const list = await invoke<TabStatus[]>("get_tabs_status");
      setTabList(list);
      window.clearTimeout(tabsTimer.current);
      const left = list
        .filter((t) => t.working && t.working_ms_left > 0)
        .map((t) => t.working_ms_left);
      if (left.length > 0) {
        tabsTimer.current = window.setTimeout(() => void refreshTabs(), Math.min(...left) + 50);
      }
    } catch (e) {
      console.error("failed to read tab status", e);
    }
  }, []);
  useEffect(() => () => window.clearTimeout(tabsTimer.current), []);
  useTauriEvent("tabs://changed", () => void refreshTabs());

  // Tell Rust about the accounts and which are on screen. Only the visible
  // ones get a webview; the rest load the first time they're opened.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await invoke("sync_accounts", { accounts });
        if (cancelled) return;
        await invoke("set_visible_accounts", { ids: split && otherId ? [activeId, otherId] : [activeId] });
        if (cancelled) return;
        tabsReady.current = true;
        void refreshTabs();
      } catch (e) {
        console.error("failed to sync accounts", e);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [accounts, activeId, split, otherId, refreshTabs]);

  // Every account's skill choice goes to Rust, which serves it to that
  // account's agent (/skills) and its webview.
  useEffect(() => {
    for (const a of accounts) {
      invoke("set_account_skills", { id: a.id, skills: skillsByAccount[a.id] ?? [] }).catch((e) =>
        console.error("failed to set skills", e),
      );
    }
  }, [accounts, skillsByAccount]);

  // Bridge status, and account switches the bridge makes.
  useEffect(() => {
    invoke<string>("bridge_status").then(setBridgeStatus).catch(() => setBridgeStatus("off"));
  }, []);
  useTauriEvent<string[]>("bridge://visible-accounts", (ids) => {
    if (!Array.isArray(ids) || ids.length === 0) return;
    setShell((prev) => (prev.accounts.some((a) => a.id === ids[0]) ? { ...prev, activeId: ids[0] } : prev));
    setSplit(ids.length > 1);
  });

  // Files dropped anywhere on the window.
  useTauriEvent<{ paths: string[] }>("tauri://drag-drop", (payload) => {
    const paths = payload?.paths;
    if (!Array.isArray(paths)) return;
    setAttached((prev) => {
      const seen = new Set(prev.map((f) => f.path));
      const next = [...prev];
      for (const p of paths) {
        if (typeof p === "string" && p && !seen.has(p)) {
          seen.add(p);
          next.push({ path: p, name: fileName(p) });
        }
      }
      return next;
    });
  });

  const chatOf = (id: string) => tabList.find((t) => t.kind === "chat" && t.account_id === id);
  const pagesOf = (id: string) => tabList.filter((t) => t.kind === "page" && t.account_id === id);
  const shownTabId = tabList.find((t) => t.account_id === activeId && t.shown)?.tab_id ?? activeId;
  const labelOf = (id: string) => accounts.find((a) => a.id === id)?.label ?? id;
  const museNameOf = (id: string) => chatOf(id)?.muse_name;
  const anyTakeover = tabList.some((t) => t.takeover);

  async function focusTab(tabId: string, accountId: string) {
    if (!visibleIds.includes(accountId)) setShell((prev) => ({ ...prev, activeId: accountId }));
    await invoke("show_tab", { tabId }).catch((e) => console.error("show tab failed", e));
  }
  const closeTab = (tabId: string) => void invoke("close_tab", { tabId }).catch(console.error);
  const openNewTab = (accountId?: string) =>
    void invoke("open_new_tab", { accountId: accountId ?? activeId }).catch((e) =>
      console.error("open new tab failed", e),
    );
  function openCallDialog(tabId: string, fallbackAccountId: string) {
    const t = tabList.find((item) => item.tab_id === tabId);
    const accountId = t?.account_id ?? fallbackAccountId;
    setCallTarget({
      tabId,
      accountId,
      title: t?.title || (t?.kind === "page" ? shortUrl(t.url) || "New tab" : labelOf(accountId)),
      url: t?.url || "",
    });
    setCallAgent(t?.muse_by ?? accountId);
    setCallNote("");
    setCallError("");
  }
  async function submitCallMuse() {
    if (!callTarget || calling) return;
    setCalling(true);
    setCallError("");
    try {
      await invoke("call_muse_to_tab", {
        tabId: callTarget.tabId,
        accountId: callAgent || callTarget.accountId,
        message: callNote.trim() || null,
      });
      setCallTarget(null);
      setCallNote("");
    } catch (e) {
      setCallError(String(e));
    } finally {
      setCalling(false);
    }
  }
  async function setTakeover(t: TabStatus, on: boolean) {
    try {
      await invoke(on ? "take_over_tab" : "release_tab", { tabId: t.tab_id });
      if (on) await focusTab(t.tab_id, t.account_id);
    } catch (e) {
      console.error("takeover failed", e);
    }
  }

  const quickItems: QuickItem[] = accounts.flatMap((a) => {
    const chat = chatOf(a.id);
    const chatWho = museDisplayName(a.label, chat?.muse_name);
    return [
      {
        key: a.id,
        label: chatWho,
        sub: ["Chat", chat?.working ? "Working" : null].filter(Boolean).join(" · "),
        pick: () => void focusTab(a.id, a.id),
      },
      ...pagesOf(a.id).map((t) => {
        const urlLabel = shortUrl(t.url);
        const whoId = t.muse_by ?? a.id;
        const who = museDisplayName(labelOf(whoId), t.muse_name ?? museNameOf(whoId));
        return {
          key: t.tab_id,
          label: t.title || urlLabel || "New tab",
          sub: [who, urlLabel, t.working ? "Working" : t.muse_here ? "Here" : null, t.asleep ? "asleep" : null]
            .filter(Boolean)
            .join(" · "),
          pick: () => void focusTab(t.tab_id, a.id),
        };
      }),
    ];
  });

  // Ctrl+Tab opens a new tab, Ctrl/Cmd+1..9 switch account, Ctrl/Cmd+K opens the quick switcher.
  // (Ctrl+Shift+M, handled in Rust, shows or hides Muse from anywhere.)
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      const typing = target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;
      if (quickOpen) return;
      if (callTarget) {
        if (e.key === "Escape" && !calling) setCallTarget(null);
        return;
      }
      if (e.ctrlKey && !e.metaKey && !e.shiftKey && !e.altKey && e.key === "Tab") {
        e.preventDefault();
        openNewTab(activeId);
        return;
      }
      if (!(e.ctrlKey || e.metaKey) || typing) return;
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuickOpen(true);
      } else if (/^[1-9]$/.test(e.key)) {
        const idx = Number(e.key) - 1;
        if (idx < accounts.length) {
          e.preventDefault();
          setShell({ accounts, activeId: accounts[idx].id });
        }
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [quickOpen, callTarget, calling, accounts, activeId]);

  function addAccount() {
    const account: Account = { id: crypto.randomUUID(), label: `Account ${accounts.length + 1}` };
    setShell({ accounts: [...accounts, account], activeId: account.id });
  }
  function removeAccount(id: string) {
    if (accounts.length <= 1) return;
    if (!window.confirm("Remove this account? You will need to sign in again if you add it back.")) return;
    const rest = accounts.filter((a) => a.id !== id);
    setShell({ accounts: rest, activeId: activeId === id ? rest[0].id : activeId });
  }
  function renameAccount(id: string, current: string) {
    const label = window.prompt("Rename account", current)?.trim();
    if (label) setShell({ accounts: accounts.map((a) => (a.id === id ? { ...a, label } : a)), activeId });
  }
  function toggleSkill(skill: string) {
    setSkillsByAccount((prev) => {
      const enabled = prev[activeId] ?? [];
      const next = enabled.includes(skill) ? enabled.filter((s) => s !== skill) : [...enabled, skill];
      return { ...prev, [activeId]: next };
    });
  }
  function removeSkill(skill: string) {
    setSkillList((prev) => prev.filter((s) => s !== skill));
    setSkillsByAccount((prev) =>
      Object.fromEntries(Object.entries(prev).map(([k, v]) => [k, v.filter((s) => s !== skill)])),
    );
  }

  return (
    <div className="app">
      <aside className="sidebar" style={{ width: SIDEBAR_WIDTH_PX }}>
        <div className="sidebar-title">Muse</div>
        {bridgeStatus && <div className="section-note">Bridge: {bridgeStatus}</div>}
        {sharing.available && (
          <div className="section">
            <button className="mini-button" onClick={() => void tabShare(sharing.running ? "stop" : "start")}>
              {sharing.running ? "Stop Muse access" : "Share this tab with Muse"}
            </button>
            <div className="section-note">
              {sharingError ||
                (sharing.running
                  ? `Shared: ${sharing.origin}. Up to 10 minutes.`
                  : "Shares only the selected HTTPS tab and site. Clicks and typing require approval.")}
            </div>
          </div>
        )}

        <div className="section tabs-section">
          <div className="section-title tabs-head">
            <span>Tabs</span>
            <button
              className="tab-all"
              onClick={() => void invoke("set_all_takeover", { on: !anyTakeover }).catch(console.error)}
              title={anyTakeover ? "Hand every tab back to Muse" : "Stop Muse acting in every tab"}
            >
              {anyTakeover ? "Resume all" : "Take over all"}
            </button>
          </div>
          {accounts.map((a) => (
            <div key={a.id} className="tab-group">
              {[chatOf(a.id), ...pagesOf(a.id)].map((t, i) => {
                const page = t?.kind === "page";
                const tabId = t?.tab_id ?? a.id;
                return (
                  <TabRow
                    key={tabId}
                    tab={t}
                    account={a}
                    onScreen={visibleIds.includes(a.id) && (t ? t.shown : i === 0)}
                    labelOf={labelOf}
                    museNameOf={museNameOf}
                    onOpen={() => {
                      if (page) void focusTab(tabId, a.id);
                      else {
                        setShell({ accounts, activeId: a.id });
                        void invoke("show_tab", { tabId: a.id }).catch(() => {});
                      }
                    }}
                    onTakeover={(tab, on) => void setTakeover(tab, on)}
                    onCall={(tab) => openCallDialog(tab.tab_id, a.id)}
                    onClose={closeTab}
                  />
                );
              })}
            </div>
          ))}
        </div>

        <div className="account-list">
          {accounts.map((a, i) => (
            <div
              key={a.id}
              className={`account${a.id === activeId ? " active" : ""}`}
              onClick={() => setShell({ accounts, activeId: a.id })}
              onDoubleClick={() => renameAccount(a.id, a.label)}
              title={`Click to switch. Double-click to rename. (Ctrl+${i + 1})`}
            >
              <span className="account-dot">{a.label.charAt(0).toUpperCase()}</span>
              <span className="account-label">{a.label}</span>
              <button
                className="account-remove"
                disabled={accounts.length <= 1}
                onClick={(e) => {
                  e.stopPropagation();
                  removeAccount(a.id);
                }}
                title="Remove account"
              >
                ×
              </button>
            </div>
          ))}
        </div>
        <button className="add-account" onClick={addAccount}>
          + Add account
        </button>

        <label className="toggle-row" title="Show two accounts side by side">
          <input
            type="checkbox"
            checked={split}
            disabled={accounts.length < 2}
            onChange={(e) => setSplit(e.target.checked)}
          />
          Split view
        </label>

        <AgentsPanel accounts={accounts} />
        <SkillsPanel
          accountLabel={activeAccount?.label ?? "Account"}
          skills={skillList}
          enabled={skillsByAccount[activeId] ?? []}
          onToggle={toggleSkill}
          onAdd={(skill) => setSkillList((prev) => [...prev, skill])}
          onRemove={removeSkill}
        />
        <NavigatePanel activeId={activeId} shownTabId={shownTabId} />
        <ToolsPanel />
        <AttachedPanel files={attached} onRemove={(path) => setAttached((prev) => prev.filter((f) => f.path !== path))} />
        <UpdatesPanel />

        <div className="sidebar-hint">
          Sign in inside each account's panel. Sites Muse opens appear as tabs under its account and
          sleep when unused. Ctrl+Tab opens a new tab, Ctrl+1..9 switches accounts, Ctrl+K jumps to
          a tab, Ctrl+Shift+M shows or hides Muse from anywhere.
        </div>
      </aside>

      <main className="content">
        <div className="pane-strips" style={{ height: TABSTRIP_HEIGHT_PX }}>
          {visibleIds.map((id) => {
            const account = accounts.find((a) => a.id === id);
            return account ? (
              <PaneStrip
                key={id}
                account={account}
                tabs={[chatOf(id), ...pagesOf(id)]}
                labelOf={labelOf}
                museNameOf={museNameOf}
                onOpen={(tabId) => void focusTab(tabId, id)}
                onClose={closeTab}
                onNewTab={() => openNewTab(id)}
                onCallMuse={(tabId) => openCallDialog(tabId, id)}
              />
            ) : null;
          })}
        </div>
        {accounts.length === 0 && <div className="empty">Add an account to get started.</div>}
      </main>

      {quickOpen && <QuickSwitcher items={quickItems} onClose={() => setQuickOpen(false)} />}
      {callTarget && (
        <div className="quick-overlay" onClick={() => !calling && setCallTarget(null)}>
          <div className="quick-box call-box" onClick={(e) => e.stopPropagation()}>
            <div className="call-head">Call Muse to this tab</div>
            <div className="call-target">
              {callTarget.title}
              {callTarget.url && shortUrl(callTarget.url) ? ` · ${shortUrl(callTarget.url)}` : ""}
            </div>
            <div className="call-accounts">
              {accounts.map((a) => {
                const name = museDisplayName(a.label, museNameOf(a.id));
                return (
                  <button
                    key={a.id}
                    type="button"
                    className={`call-account${callAgent === a.id ? " active" : ""}`}
                    onClick={() => setCallAgent(a.id)}
                  >
                    {name}
                  </button>
                );
              })}
            </div>
            <input
              ref={callInputRef}
              className="text-input quick-input"
              value={callNote}
              onChange={(e) => setCallNote(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && !calling) setCallTarget(null);
                else if (e.key === "Enter") void submitCallMuse();
              }}
              placeholder="What should Muse do on this tab? (optional)"
            />
            {callError && <div className="section-note error-note">{callError}</div>}
            <div className="call-actions">
              <button
                type="button"
                className="mini-button"
                disabled={calling}
                onClick={() => setCallTarget(null)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="mini-button call-submit"
                disabled={calling}
                onClick={() => void submitCallMuse()}
              >
                {calling
                  ? "Calling…"
                  : `Call ${museDisplayName(labelOf(callAgent || callTarget.accountId), museNameOf(callAgent || callTarget.accountId))}`}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
