import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import "./App.css";

type Account = { id: string; label: string };
type AttachedFile = { path: string; name: string };
// Mirrors TabStatus in src-tauri/src/tabs.rs.
type TabStatus = {
  account_id: string;
  url: string;
  title: string | null;
  working: boolean;
  working_ms_left: number;
  takeover: boolean;
  muse_here: boolean;
};

const STORAGE_ACCOUNTS = "muse-client.accounts";
const STORAGE_ACTIVE = "muse-client.activeId";
const STORAGE_SPLIT = "muse-client.split";
const STORAGE_SKILL_LIST = "muse-client.skillList";
const STORAGE_SKILLS = "muse-client.skills";
const STORAGE_ATTACHED = "muse-client.attached";
// The GitHub repo to check for releases. Set this to the real repo once the
// project is published; until then the check reports "no releases found".
const UPDATE_REPO = "Aayush0966/muse-client";
// Must match SIDEBAR_WIDTH in src-tauri/src/lib.rs.
const SIDEBAR_WIDTH_PX = 220;

function loadAccounts(): Account[] {
  try {
    const raw = localStorage.getItem(STORAGE_ACCOUNTS);
    if (raw) {
      const parsed = JSON.parse(raw) as Account[];
      if (Array.isArray(parsed) && parsed.length > 0) {
        const clean = parsed.filter(
          (a) => a && typeof a.id === "string" && typeof a.label === "string",
        );
        if (clean.length > 0) return clean;
      }
    }
  } catch {
    // ignore and fall through to defaults
  }
  return [
    { id: crypto.randomUUID(), label: "Account 1" },
    { id: crypto.randomUUID(), label: "Account 2" },
  ];
}

function loadStringArray(key: string): string[] {
  try {
    const raw = localStorage.getItem(key);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (Array.isArray(parsed)) return parsed.filter((s) => typeof s === "string");
    }
  } catch {
    // ignore
  }
  return [];
}

function loadSkillsByAccount(): Record<string, string[]> {
  try {
    const raw = localStorage.getItem(STORAGE_SKILLS);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object") {
        const out: Record<string, string[]> = {};
        for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
          if (Array.isArray(v)) out[k] = v.filter((s) => typeof s === "string");
        }
        return out;
      }
    }
  } catch {
    // ignore
  }
  return {};
}

function loadAttached(): AttachedFile[] {
  try {
    const raw = localStorage.getItem(STORAGE_ATTACHED);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (Array.isArray(parsed)) {
        return parsed.filter(
          (f): f is AttachedFile =>
            !!f && typeof (f as AttachedFile).path === "string" && typeof (f as AttachedFile).name === "string",
        );
      }
    }
  } catch {
    // ignore
  }
  return [];
}

function loadBool(key: string): boolean {
  try {
    return localStorage.getItem(key) === "true";
  } catch {
    return false;
  }
}

// "github.com/user/repo" from a full URL, for a one-line row.
function shortUrl(url: string): string {
  try {
    const u = new URL(url);
    const rest = (u.pathname + u.search).replace(/\/$/, "");
    return u.host.replace(/^www\./, "") + rest;
  } catch {
    return url;
  }
}

function faviconFor(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:" ? `${u.origin}/favicon.ico` : null;
  } catch {
    return null;
  }
}

function fileName(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] || path;
}

type ShellState = { accounts: Account[]; activeId: string };

function initialState(): ShellState {
  const accounts = loadAccounts();
  const saved = localStorage.getItem(STORAGE_ACTIVE);
  const activeId =
    saved && accounts.some((a) => a.id === saved) ? saved : accounts[0].id;
  return { accounts, activeId };
}

export default function App() {
  const [shell, setShell] = useState<ShellState>(initialState);
  const { accounts, activeId } = shell;
  const [split, setSplit] = useState<boolean>(() => loadBool(STORAGE_SPLIT));
  const [skillList, setSkillList] = useState<string[]>(() => loadStringArray(STORAGE_SKILL_LIST));
  const [skillsByAccount, setSkillsByAccount] = useState<Record<string, string[]>>(() =>
    loadSkillsByAccount(),
  );
  const [attached, setAttached] = useState<AttachedFile[]>(() => loadAttached());
  const [navUrl, setNavUrl] = useState("https://muse.ai");
  const [toolCmd, setToolCmd] = useState("");
  const [toolOut, setToolOut] = useState("");
  const [newSkill, setNewSkill] = useState("");
  const [updateStatus, setUpdateStatus] = useState("");
  const [quickOpen, setQuickOpen] = useState(false);
  const [quickQuery, setQuickQuery] = useState("");
  const quickInputRef = useRef<HTMLInputElement | null>(null);

  const activeSkills = skillsByAccount[activeId] ?? [];
  const otherId = accounts.find((a) => a.id !== activeId)?.id;
  const activeAccount = accounts.find((a) => a.id === activeId);

  // Persist shell state to localStorage.
  useEffect(() => {
    localStorage.setItem(STORAGE_ACCOUNTS, JSON.stringify(accounts));
    localStorage.setItem(STORAGE_ACTIVE, activeId);
  }, [accounts, activeId]);
  useEffect(() => {
    localStorage.setItem(STORAGE_SPLIT, JSON.stringify(split));
  }, [split]);
  useEffect(() => {
    localStorage.setItem(STORAGE_SKILL_LIST, JSON.stringify(skillList));
  }, [skillList]);
  useEffect(() => {
    localStorage.setItem(STORAGE_SKILLS, JSON.stringify(skillsByAccount));
  }, [skillsByAccount]);
  useEffect(() => {
    localStorage.setItem(STORAGE_ATTACHED, JSON.stringify(attached));
  }, [attached]);

  // Tabs panel (src-tauri/src/tabs.rs). No polling: re-read on each
  // tabs://changed event, plus one timer for when a "working" state expires.
  const [tabStatus, setTabStatus] = useState<Record<string, TabStatus>>({});
  const [brokenIcons, setBrokenIcons] = useState<Record<string, boolean>>({});
  const tabsReady = useRef(false);
  const tabsTimer = useRef<number | undefined>(undefined);
  const refreshTabs = useCallback(async () => {
    if (!tabsReady.current) return;
    try {
      const list = await invoke<TabStatus[]>("get_tabs_status");
      setTabStatus(Object.fromEntries(list.map((t) => [t.account_id, t])));
      window.clearTimeout(tabsTimer.current);
      const left = list.filter((t) => t.working).map((t) => t.working_ms_left);
      if (left.length > 0) {
        tabsTimer.current = window.setTimeout(() => void refreshTabs(), Math.min(...left) + 50);
      }
    } catch (e) {
      console.error("failed to read tab status", e);
    }
  }, []);
  // Keep the Rust side in sync: ensure a webview per account, show the
  // active one (or the active + next one in split view).
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await invoke("sync_accounts", { accounts });
        if (cancelled) return;
        const ids = split && otherId ? [activeId, otherId] : [activeId];
        await invoke("set_visible_accounts", { ids });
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

  // Inject the active account's enabled skills into its webview session
  // storage (see the set_account_skills comment in src-tauri/src/lib.rs).
  useEffect(() => {
    const skills = skillsByAccount[activeId] ?? [];
    invoke("set_account_skills", { id: activeId, skills }).catch((e) =>
      console.error("failed to set skills", e),
    );
  }, [activeId, skillsByAccount]);

  // Localhost bridge (BRIDGE.md): show its status, and follow account
  // switches it makes so the sidebar matches what is on screen.
  const [bridgeStatus, setBridgeStatus] = useState("");
  useEffect(() => {
    invoke<string>("bridge_status").then(setBridgeStatus).catch(() => setBridgeStatus("off"));
    let unlisten: (() => void) | undefined;
    (async () => {
      unlisten = await listen<string[]>("bridge://visible-accounts", (event) => {
        const ids = event.payload;
        if (!Array.isArray(ids) || ids.length === 0) return;
        setShell((prev) =>
          prev.accounts.some((a) => a.id === ids[0]) ? { ...prev, activeId: ids[0] } : prev
        );
        setSplit(ids.length > 1);
      });
    })();
    return () => {
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen("tabs://changed", () => void refreshTabs()).then((u) => {
      if (disposed) u();
      else unlisten = u;
    });
    return () => {
      disposed = true;
      unlisten?.();
      window.clearTimeout(tabsTimer.current);
    };
  }, [refreshTabs]);

  async function setTakeover(id: string, on: boolean) {
    try {
      await invoke(on ? "take_over_tab" : "release_tab", { accountId: id });
      // Show the tab being taken over so the user can work in it.
      const visible = split && otherId ? [activeId, otherId] : [activeId];
      if (on && !visible.includes(id)) setShell((prev) => ({ ...prev, activeId: id }));
    } catch (e) {
      console.error("takeover failed", e);
    }
  }

  async function setAllTakeover(on: boolean) {
    try {
      await invoke("set_all_takeover", { on });
    } catch (e) {
      console.error("takeover failed", e);
    }
  }

  const anyTakeover = Object.values(tabStatus).some((t) => t.takeover);

  // File attach: files dropped anywhere on the window arrive as a
  // tauri://drag-drop event with their real paths.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    (async () => {
      unlisten = await listen<{ paths: string[] }>("tauri://drag-drop", (event) => {
        const paths = event.payload?.paths;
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
    })();
    return () => {
      unlisten?.();
    };
  }, []);

  // Focus the quick-switcher input when it opens.
  useEffect(() => {
    if (quickOpen) quickInputRef.current?.focus();
  }, [quickOpen]);

  // Keyboard shortcuts: Ctrl/Cmd+1..9 switch account, Ctrl/Cmd+K opens the
  // quick switcher, Esc closes it. Ignored while typing, except inside the
  // quick switcher itself (Enter picks, Esc closes).
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      const typing =
        target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;
      const mod = e.ctrlKey || e.metaKey;
      if (quickOpen) {
        if (e.key === "Escape") {
          setQuickOpen(false);
          setQuickQuery("");
        } else if (e.key === "Enter") {
          const q = quickQuery.trim().toLowerCase();
          const match = q
            ? accounts.find((a) => a.label.toLowerCase().includes(q))
            : accounts[0];
          if (match) {
            setShell({ accounts, activeId: match.id });
            setQuickOpen(false);
            setQuickQuery("");
          }
        }
        return;
      }
      if (!mod || typing) return;
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuickQuery("");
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
  }, [quickOpen, quickQuery, accounts, activeId]);

  function addAccount() {
    const n = accounts.length + 1;
    const account: Account = { id: crypto.randomUUID(), label: `Account ${n}` };
    setShell({ accounts: [...accounts, account], activeId: account.id });
  }

  function removeAccount(id: string) {
    if (accounts.length <= 1) return;
    if (!window.confirm("Remove this account? You will need to sign in again if you add it back.")) {
      return;
    }
    const rest = accounts.filter((a) => a.id !== id);
    setShell({
      accounts: rest,
      activeId: activeId === id ? rest[0].id : activeId,
    });
  }

  function renameAccount(id: string, current: string) {
    const label = window.prompt("Rename account", current);
    if (label && label.trim()) {
      setShell({
        accounts: accounts.map((a) =>
          a.id === id ? { ...a, label: label.trim() } : a,
        ),
        activeId,
      });
    }
  }

  function toggleSkill(skill: string) {
    setSkillsByAccount((prev) => {
      const enabled = prev[activeId] ?? [];
      const next = enabled.includes(skill)
        ? enabled.filter((s) => s !== skill)
        : [...enabled, skill];
      return { ...prev, [activeId]: next };
    });
  }

  function addSkill() {
    const name = newSkill.trim();
    if (!name || skillList.includes(name)) return;
    setSkillList((prev) => [...prev, name]);
    setNewSkill("");
  }

  function removeSkill(skill: string) {
    setSkillList((prev) => prev.filter((s) => s !== skill));
    setSkillsByAccount((prev) => {
      const next: Record<string, string[]> = {};
      for (const [k, v] of Object.entries(prev)) {
        next[k] = v.filter((s) => s !== skill);
      }
      return next;
    });
  }

  async function goToUrl() {
    const url = navUrl.trim();
    if (!url) return;
    try {
      await invoke("browser_navigate", { id: activeId, url });
    } catch (e) {
      console.error("navigate failed", e);
    }
  }

  async function navAction(action: "back" | "forward" | "reload") {
    const cmd =
      action === "back"
        ? "browser_back"
        : action === "forward"
          ? "browser_forward"
          : "browser_reload";
    try {
      await invoke(cmd, { id: activeId });
    } catch (e) {
      console.error("nav action failed", e);
    }
  }

  async function runTool() {
    const trimmed = toolCmd.trim();
    if (!trimmed) return;
    // Split on whitespace; no shell quoting (documented limitation).
    const parts = trimmed.split(/\s+/);
    const program = parts[0];
    const args = parts.slice(1);
    setToolOut("Running…");
    try {
      const out = await invoke<string>("run_command", { program, args });
      setToolOut(out || "(no output)");
    } catch (e) {
      setToolOut(String(e));
    }
  }

  async function checkForUpdates() {
    setUpdateStatus("Checking…");
    try {
      const current = await getVersion();
      const res = await fetch(
        `https://api.github.com/repos/${UPDATE_REPO}/releases/latest`,
      );
      if (!res.ok) {
        setUpdateStatus("No releases found yet.");
        return;
      }
      const data = (await res.json()) as { tag_name?: unknown };
      const latest = String(data.tag_name ?? "").replace(/^v/, "");
      if (!latest) {
        setUpdateStatus("No releases found yet.");
        return;
      }
      if (latest === current) setUpdateStatus(`Up to date (v${current}).`);
      else setUpdateStatus(`Update available: v${latest} (you have v${current}).`);
    } catch {
      setUpdateStatus("Could not check (offline?).");
    }
  }

  function removeAttached(path: string) {
    setAttached((prev) => prev.filter((f) => f.path !== path));
  }

  function copyAttachedPath(path: string) {
    navigator.clipboard?.writeText(path).catch(() => {});
  }

  const filteredQuick = quickQuery.trim()
    ? accounts.filter((a) =>
        a.label.toLowerCase().includes(quickQuery.trim().toLowerCase()),
      )
    : accounts;

  return (
    <div className="app">
      <aside className="sidebar" style={{ width: SIDEBAR_WIDTH_PX }}>
        <div className="sidebar-title">Muse</div>
        {bridgeStatus && <div className="section-note">Bridge: {bridgeStatus}</div>}
        <div className="section tabs-section">
          <div className="section-title tabs-head">
            <span>Tabs</span>
            <button
              className="tab-all"
              onClick={() => void setAllTakeover(!anyTakeover)}
              title={anyTakeover ? "Hand every tab back to Muse" : "Stop Muse acting in every tab"}
            >
              {anyTakeover ? "Resume all" : "Take over all"}
            </button>
          </div>
          {accounts.map((a) => {
            const t = tabStatus[a.id];
            const icon = t && !brokenIcons[t.url] ? faviconFor(t.url) : null;
            const state = t?.takeover ? "takeover" : t?.working ? "working" : "idle";
            return (
              <div
                key={a.id}
                className={`tab-row${t?.muse_here ? " muse-here" : ""}${a.id === activeId ? " active" : ""}`}
                onClick={() => setShell({ accounts, activeId: a.id })}
                title={t?.url || a.label}
              >
                <span className="tab-icon">
                  {icon ? (
                    <img
                      src={icon}
                      alt=""
                      onError={() => setBrokenIcons((prev) => ({ ...prev, [t!.url]: true }))}
                    />
                  ) : (
                    a.label.charAt(0).toUpperCase()
                  )}
                </span>
                <span className="tab-text">
                  <span className="tab-line">
                    <span className="tab-account">{a.label}</span>
                    {t?.muse_here && <span className="tab-here">Muse is here</span>}
                  </span>
                  <span className="tab-title">{t?.title || "Untitled"}</span>
                  {t?.url && <span className="tab-url">{shortUrl(t.url)}</span>}
                  <span className={`tab-status ${state}`}>
                    <span className="tab-dot" />
                    {state === "takeover" ? "You're in control" : state === "working" ? "Muse is working" : "Idle"}
                  </span>
                </span>
                {t && (
                  <button
                    className={`tab-take${t.takeover ? " done" : ""}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      void setTakeover(a.id, !t.takeover);
                    }}
                    title={t.takeover ? "Hand this tab back to Muse" : "Stop Muse acting in this tab"}
                  >
                    {t.takeover ? "Done" : "Take over"}
                  </button>
                )}
              </div>
            );
          })}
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

        <div className="section">
          <div className="section-title">
            Skills — {activeAccount?.label ?? "Account"}
          </div>
          {skillList.length === 0 && (
            <div className="section-note">
              No skills yet. Add the skill names this account may use.
            </div>
          )}
          {skillList.map((skill) => (
            <label key={skill} className="skill-row">
              <input
                type="checkbox"
                checked={activeSkills.includes(skill)}
                onChange={() => toggleSkill(skill)}
              />
              <span className="skill-name">{skill}</span>
              <button
                className="skill-remove"
                onClick={(e) => {
                  e.preventDefault();
                  removeSkill(skill);
                }}
                title="Remove skill"
              >
                ×
              </button>
            </label>
          ))}
          <div className="skill-add">
            <input
              className="text-input"
              value={newSkill}
              onChange={(e) => setNewSkill(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") addSkill();
              }}
              placeholder="Add a skill…"
            />
            <button className="mini-button" onClick={addSkill}>
              Add
            </button>
          </div>
        </div>

        <div className="section">
          <div className="section-title">Navigate</div>
          <div className="nav-row">
            <input
              className="text-input"
              value={navUrl}
              onChange={(e) => setNavUrl(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void goToUrl();
              }}
              placeholder="https://…"
            />
            <button className="mini-button" onClick={() => void goToUrl()}>
              Go
            </button>
          </div>
          <div className="nav-buttons">
            <button className="mini-button" onClick={() => void navAction("back")}>
              ← Back
            </button>
            <button className="mini-button" onClick={() => void navAction("forward")}>
              Forward →
            </button>
            <button className="mini-button" onClick={() => void navAction("reload")}>
              Reload
            </button>
          </div>
        </div>

        <div className="section">
          <div className="section-title">Tools — run a command</div>
          <div className="nav-row">
            <input
              className="text-input"
              value={toolCmd}
              onChange={(e) => setToolCmd(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void runTool();
              }}
              placeholder="e.g. ls ~/work"
            />
            <button className="mini-button" onClick={() => void runTool()}>
              Run
            </button>
          </div>
          {toolOut && <pre className="tool-out">{toolOut}</pre>}
        </div>

        <div className="section">
          <div className="section-title">Attached files</div>
          <div className="section-note">Drop files anywhere on the window to attach them.</div>
          {attached.length === 0 && (
            <div className="section-note">Nothing attached yet.</div>
          )}
          {attached.map((f) => (
            <div key={f.path} className="attached-row" title={f.path}>
              <span
                className="attached-name"
                onClick={() => copyAttachedPath(f.path)}
                title="Click to copy the full path"
              >
                {f.name}
              </span>
              <button
                className="skill-remove"
                onClick={() => removeAttached(f.path)}
                title="Remove"
              >
                ×
              </button>
            </div>
          ))}
        </div>

        <div className="section">
          <div className="section-title">Updates</div>
          <button className="mini-button" onClick={() => void checkForUpdates()}>
            Check for updates
          </button>
          {updateStatus && <div className="section-note">{updateStatus}</div>}
        </div>

        <div className="sidebar-hint">
          Sign in inside each account's panel. Ctrl+1..9 switches accounts, Ctrl+K
          jumps to one. Voice input is not included — it needs a heavy
          speech-to-text engine.
        </div>
      </aside>

      <main className="content">
        {accounts.length === 0 && (
          <div className="empty">Add an account to get started.</div>
        )}
      </main>

      {quickOpen && (
        <div className="quick-overlay" onClick={() => setQuickOpen(false)}>
          <div className="quick-box" onClick={(e) => e.stopPropagation()}>
            <input
              ref={quickInputRef}
              className="text-input quick-input"
              value={quickQuery}
              onChange={(e) => setQuickQuery(e.target.value)}
              placeholder="Jump to an account…"
            />
            <div className="quick-list">
              {filteredQuick.map((a) => (
                <div
                  key={a.id}
                  className="quick-item"
                  onClick={() => {
                    setShell({ accounts, activeId: a.id });
                    setQuickOpen(false);
                    setQuickQuery("");
                  }}
                >
                  {a.label}
                </div>
              ))}
              {filteredQuick.length === 0 && (
                <div className="quick-empty">No matching account.</div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
