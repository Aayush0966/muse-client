import { UsageSection } from "./UsageView";
import { invoke } from "@tauri-apps/api/core";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Page, Segmented, Switch } from "../components/bits";
import { useCommand, useTauriEvent } from "../hooks";
import { Accounts } from "./Accounts";
import { PillSettings } from "./PillSettings";
import type { Account, AccountMemoryStatus, RelayView, Settings, UpdateState } from "../types";
import { memoryAction, memoryBadge, memoryInlineError, memorySubtitle } from "../memoryStatus";
import {
  applyCustomWallpaperFile,
  KEY_WALLPAPER,
  loadWallpaperTheme,
  syncWallpaperTheme,
  themeOf,
  SCENES, sceneOf, THEMES,
  type WallpaperTheme,
} from "../theme";
import { KEYS } from "../approval";

/** Every section below, in order; the names are what the docs call them. */
function Option({ title, about, on, onChange }: { title: string; about?: string; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <article className="item">
      <div className="item-text">
        <strong>{title}</strong>
        {about && <span>{about}</span>}
      </div>
      <Switch on={on} onChange={onChange} label={title} />
    </article>
  );
}

/** Download the latest prebuilt release from GitHub and install it. */
function Updates() {
  const [state] = useCommand<UpdateState>("update_state", {}, "update://changed");
  const [error, setError] = useState("");
  if (!state) return null;
  const busy = state.phase === "checking" || state.phase === "downloading";
  const call = (command: string, args?: Record<string, unknown>) => {
    setError("");
    void invoke(command, args).catch((e) => setError(String(e)));
  };
  return (
    <article className="item">
      <div className="item-text">
        <strong>Updates</strong>
        <span className="wrap">
          {state.message || "Downloads the latest prebuilt release from GitHub and installs it."}
        </span>
        {state.phase !== "current" && state.changes.length > 0 && (
          <ul className="changes">
            {state.changes.map((change, i) => (
              <li key={i}>{change}</li>
            ))}
          </ul>
        )}
        {busy && state.detail && <code className="build-line">{state.detail}</code>}
        {error && <em className="error">{error}</em>}
        <em>You have {state.version}</em>
      </div>
      {state.phase === "installed" ? (
        <button className="button primary small" onClick={() => call("update_restart")}>
          Restart now
        </button>
      ) : (
        <button className="button small" disabled={busy} onClick={() => call("update_run", { confirmed: state.phase === "confirm" })}>
          {busy ? "Updating…" : state.phase === "confirm" ? "Update anyway" : "Check for updates"}
        </button>
      )}
    </article>
  );
}

type Rule = { id: string; account: string; target: string; added_ms: number };

/** "Always allow" answers given on approvals: per Muse, kept across restarts.
    Nothing is shown until there is one. Removing it makes Muse ask again. */
function AlwaysAllowed({ accounts, museNameOf }: { accounts: Account[]; museNameOf: (id: string) => string | null | undefined }) {
  const [rules, refresh] = useCommand<Rule[]>("approval_rules");
  const [error, setError] = useState("");
  const nameOf = (id: string) => museNameOf(id) || accounts.find((a) => a.id === id)?.label || id;
  const remove = (id: string) => {
    setError("");
    void invoke("approval_rule_remove", { id }).then(() => refresh(), (e) => setError(String(e)));
  };
  return (
    <>
      {rules?.map((rule) => (
        <article key={rule.id} className="item">
          <div className="item-text">
            <strong>{rule.target}</strong>
            <span>Always allowed for {nameOf(rule.account)}</span>
          </div>
          <button className="button small" onClick={() => remove(rule.id)}>
            Ask again
          </button>
        </article>
      ))}
      {error && <em className="error">{error}</em>}
    </>
  );
}

/** Per-account curated memory sync: saves app modes, tools and inline UI rules once. */
function MuseMemory({
  accounts,
  museNameOf,
}: {
  accounts: Account[];
  museNameOf: (id: string) => string | null | undefined;
}) {
  const accountKey = accounts.map((a) => a.id).join(",");
  const args = useMemo(
    () => ({ accounts: accountKey ? accountKey.split(",") : [] }),
    [accountKey],
  );
  const [statuses, refresh] = useCommand<AccountMemoryStatus[]>(
    "muse_memory_status",
    args,
    "memory://changed",
  );
  useTauriEvent("login://changed", () => void refresh());
  const [busy, setBusy] = useState<Record<string, "sync" | "reset">>({});
  const [errors, setErrors] = useState<Record<string, { kind: "sync" | "reset"; message: string }>>({});

  useEffect(() => {
    if (!statuses) return;
    setErrors((prev) => {
      let changed = false;
      const next = { ...prev };
      for (const s of statuses) {
        const entry = next[s.account];
        if (!entry) continue;
        if (s.syncing || !s.signed_in || (entry.kind === "sync" && s.state === "synced" && !s.last_error)) {
          delete next[s.account];
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [statuses]);

  const run = async (accountId: string, kind: "sync" | "reset") => {
    if (busy[accountId]) return;
    setBusy((prev) => ({ ...prev, [accountId]: kind }));
    setErrors((prev) => {
      if (!(accountId in prev)) return prev;
      const next = { ...prev };
      delete next[accountId];
      return next;
    });
    try {
      if (kind === "sync") {
        await invoke<AccountMemoryStatus>("muse_memory_sync", { account: accountId, force: true });
      } else {
        await invoke<AccountMemoryStatus>("muse_memory_reset", { account: accountId });
      }
      await refresh();
    } catch (e) {
      setErrors((prev) => ({ ...prev, [accountId]: { kind, message: String(e) } }));
      void refresh();
    } finally {
      setBusy((prev) => {
        const next = { ...prev };
        delete next[accountId];
        return next;
      });
    }
  };

  return (
    <section className="group">
      <h2>Muse memory</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>App instructions in Muse's memory</strong>
            <span>
              Teaches each Muse how this app's Work/Chat modes, tools, and live widgets work once, so chats stay short and fast.
            </span>
          </div>
        </article>
        {accounts.length === 0 ? (
          <article className="item">
            <div className="item-text">
              <strong>No Muse accounts yet</strong>
              <span>Add an account in Settings → Accounts to sync app memory.</span>
            </div>
          </article>
        ) : (
          accounts.map((account) => {
            const raw = statuses?.find((s) => s.account === account.id);
            const activeOp = busy[account.id];
            const effectiveStatus: AccountMemoryStatus = raw
              ? {
                  ...raw,
                  syncing: raw.syncing || activeOp === "sync",
                  state: activeOp === "sync" ? "syncing" : raw.state,
                }
              : {
                  account: account.id,
                  signed_in: false,
                  state: "not_synced",
                  updated: false,
                  outdated: false,
                  syncing: false,
                  spec_version: 0,
                  current_spec_version: 1,
                  updated_at_ms: null,
                  last_error: null,
                };
            const loading = statuses === null;
            const badge = loading ? { tone: "neutral" as const, label: "Checking…" } : memoryBadge(effectiveStatus.state);
            const subtitle = loading ? "Checking memory status…" : memorySubtitle(effectiveStatus);
            const action = memoryAction(effectiveStatus);
            const inlineError = memoryInlineError(effectiveStatus, errors[account.id]?.message, loading);
            const name = museNameOf(account.id) || account.label;

            return (
              <article key={account.id} className="item">
                <div className="item-text">
                  <strong>{name}</strong>
                  <span>{subtitle}</span>
                  {inlineError && <em className="error">{inlineError}</em>}
                </div>
                <div className="pill-actions">
                  <span className={`pill-badge${badge.tone !== "neutral" ? ` ${badge.tone}` : ""}`}>
                    {badge.label}
                  </span>
                  {!loading && action.showReset && (
                    <button
                      type="button"
                      className="button quiet small"
                      disabled={!!activeOp}
                      title="Clear local synced state so Muse re-syncs on your next message"
                      onClick={() => void run(account.id, "reset")}
                    >
                      {activeOp === "reset" ? "Resetting…" : "Reset"}
                    </button>
                  )}
                  <button
                    type="button"
                    className={`button small${action.primary ? "" : " quiet"}`}
                    disabled={loading || action.disabled || !!activeOp}
                    onClick={() => void run(account.id, "sync")}
                  >
                    {action.label}
                  </button>
                </div>
              </article>
            );
          })
        )}
      </div>
    </section>
  );
}

/** Everything Muse may touch on this computer. Two reaches: the folders below
    (computer.rs), or a full shell that only starts in them (shell.rs); the
    second is confirmed before it turns on. The Rust side checks that each new
    folder is a real one (not /) and stores its full path. */
function ComputerAccess({ settings, save }: { settings: Settings; save: (patch: Partial<Settings>) => Promise<unknown> }) {
  const [path, setPath] = useState("");
  const [note, setNote] = useState("");
  const [confirming, setConfirming] = useState(false);
  const full = settings.shell_access;
  const folders = settings.allowed_folders;
  const apply = (patch: Partial<Settings>) =>
    save(patch).then(
      () => {
        setNote("");
        return true;
      },
      (e) => {
        setNote(String(e));
        return false;
      },
    );
  const told = (command: string, say: (result: unknown) => string) => void invoke(command).then((r) => setNote(say(r)), (e) => setNote(String(e)));
  return (
    <section className="group">
      <h2>Computer access</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>{full ? "Any command, like SSH" : "Files in your folders"}</strong>
            <span>
              {full
                ? "Commands start in the folders below and can reach anything you can. Each one asks first, unless the chat is set to Approve all."
                : folders.length
                  ? "Muse reads freely in the folders below. Changes and commands ask first, unless the chat is set to Approve all."
                  : "Add a folder below to let Muse work in it. Until then it can touch nothing here."}{" "}
              Deleting, publishing and secret files always ask, and sudo never runs. Work chats only.
            </span>
          </div>
          <Segmented
            label="How far Muse can reach"
            value={full || confirming ? "shell" : "folders"}
            options={[
              { value: "folders", label: "Folders" },
              { value: "shell", label: "Full shell" },
            ]}
            onChange={(reach) => {
              if (reach === "shell") setConfirming(!full);
              else {
                setConfirming(false);
                if (full) void apply({ shell_access: false });
              }
            }}
          />
        </article>
        {confirming && !full && (
          <article className="item">
            <div className="item-text">
              <strong>Turn on the full shell?</strong>
              <span>A command runs with your full rights: your files, keys and logins. What it prints goes to Muse. Works through the relay only.</span>
            </div>
            <div className="need-actions">
              <button className="button primary small" onClick={() => void apply({ shell_access: true }).then(() => setConfirming(false))}>
                Turn on
              </button>
              <button className="button quiet small" onClick={() => setConfirming(false)}>
                Cancel
              </button>
            </div>
          </article>
        )}
        {full && (
          <article className="item">
            <div className="item-text">
              <strong>Running commands</strong>
              <span>Ends every one now, and forgets what you allowed for this session.</span>
            </div>
            <button className="button small" onClick={() => told("shell_stop_all", (n) => (n ? `Stopped ${String(n)}.` : "Nothing was running."))}>
              Stop all
            </button>
          </article>
        )}
        {folders.map((folder) => (
          <article className="item" key={folder}>
            <div className="item-text">
              <span className="folder-path">{folder}</span>
            </div>
            <button className="button small" onClick={() => void apply({ allowed_folders: folders.filter((f) => f !== folder) })}>
              Remove
            </button>
          </article>
        ))}
        <form
          className="item folder-add"
          onSubmit={(event) => {
            event.preventDefault();
            if (!path.trim()) return;
            void apply({ allowed_folders: [...folders, path.trim()] }).then((ok) => ok && setPath(""));
          }}
        >
          <input className="field" value={path} onChange={(event) => setPath(event.target.value)} placeholder="~/work/project" aria-label="Folder to allow" />
          <button className="button small" type="submit" disabled={!path.trim()}>
            Add folder
          </button>
        </form>
        <Option
          title="See and use the screen"
          about="For apps with no web page. Muse takes screenshots, clicks and types; each action asks first. Clicking needs ydotool."
          on={settings.desktop_access}
          onChange={(on) => void apply({ desktop_access: on })}
        />
        {settings.desktop_access && (
          <article className="item">
            <div className="item-text">
              <strong>Screen actions you always allow</strong>
              <span>Forget those answers, so each one asks again.</span>
            </div>
            <button className="button small" onClick={() => told("reset_permissions", () => "They all ask again.")}>
              Ask again
            </button>
          </article>
        )}
      </div>
      {note && <p className="group-note" role="status">{note}</p>}
    </section>
  );
}

const RELAY_STATE: Record<RelayView["status"]["state"], string> = {
  off: "Off",
  connecting: "Connecting…",
  connected: "Connected",
  disconnected: "Disconnected, retrying",
};

/** One account's relay slot: pair, enroll, switch on, rotate, revoke. */
function RelayAccount({ account, url }: { account: Account; url: string }) {
  const [view] = useCommand<RelayView>("relay_status", { account: account.id }, "relay://changed");
  const [error, setError] = useState("");
  const [sure, setSure] = useState(false);
  const [copied, setCopied] = useState(false);
  if (!view) return null;
  const call = (command: string, args: Record<string, unknown> = {}) => {
    setError("");
    void invoke(command, { account: account.id, ...args }).catch((e) => setError(String(e)));
  };
  const connected = view.status.state === "connected";
  const detail = !view.paired
    ? "Not paired."
    : view.revoked
      ? "Caller secret revoked: Muse cannot call. Rotate to make a new one."
      : `${RELAY_STATE[view.status.state]}${view.status.calls ? `, ${view.status.calls} calls` : ""}${view.status.error ? `. ${view.status.error}` : ""}`;
  return (
    <article className="item">
      <div className="item-text">
        <strong>{account.label}</strong>
        <span>{detail}</span>
        {view.paired && !connected && (
          <>
            <span>Enroll this slot once: paste this in your own terminal. It asks for your ADMIN_SECRET at a hidden prompt and holds only hashes itself.</span>
            <code className="enroll">{view.enroll}</code>
          </>
        )}
        {error && <em className="error">{error}</em>}
      </div>
      <div className="relay-actions">
        {!view.paired && (
          <button className="button small" disabled={!url.trim()} onClick={() => call("relay_pair", { url })}>
            Pair
          </button>
        )}
        {view.paired && !connected && (
          <button
            className="button small"
            onClick={() => void navigator.clipboard.writeText(view.enroll).then(() => setCopied(true), (e) => setError(String(e)))}
          >
            {copied ? "Copied" : "Copy command"}
          </button>
        )}
        {view.paired && connected && (
          <>
            <button className="button small" onClick={() => call("relay_rotate")} title="New secrets for the app and for Muse">
              Rotate
            </button>
            {!view.revoked && (
              <button className="button small" onClick={() => call("relay_revoke")} title="Muse's secret stops working at once">
                Revoke
              </button>
            )}
          </>
        )}
        {view.paired && (
          <button className={`button small${sure ? " warn" : ""}`} onClick={() => (sure ? call("relay_unpair") : setSure(true))}>
            {sure ? "Really unpair" : "Unpair"}
          </button>
        )}
        {view.paired && <Switch on={view.enabled} onChange={(on) => call("relay_enable", { on })} label={`Relay for ${account.label}`} />}
      </div>
    </article>
  );
}

/** The outbound relay (docs/outbound-channel.md): Muse calls the app through
 * a relay the app dials out to, no SSH tunnel needed. Off by default. */
function Relay({ accounts }: { accounts: Account[] }) {
  const [url, setUrl] = useState("");
  return (
    <section className="group">
      <h2>Relay</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>Let Muse reach this app through your relay</strong>
            <span>
              This app dials out to it, so Muse needs no tunnel. Each account has its own slot and secrets. Work chats only.
            </span>
          </div>
        </article>
        <form className="item folder-add" onSubmit={(event) => event.preventDefault()}>
          <input
            className="field"
            value={url}
            onChange={(event) => setUrl(event.target.value)}
            placeholder="https://muse-client-relay.<you>.workers.dev"
            aria-label="Relay URL"
          />
        </form>
        {accounts.map((account) => (
          <RelayAccount key={account.id} account={account} url={url} />
        ))}
      </div>
    </section>
  );
}

// Preview the same artwork at card size. Only the selected wallpaper needs
// a full-resolution decode. Chat status changes should not rebuild this grid.
const ThemeChoices = memo(function ThemeChoices({ theme, pick }: { theme: string; pick: (theme: string) => void }) {
  return (
    <>
      <div className="scenery" role="radiogroup" aria-label="Scenery">
        {SCENES.map(name => {
          const id = name.toLowerCase() + (theme.endsWith("-dark") ? "-dark" : "");
          const picked = themeOf(theme) === id;
          return (
            <button key={name} role="radio" aria-checked={picked} data-theme={id} data-scene=""
              onClick={() => pick(id)}>
              <span className="landscape" style={name === "Linen" || name === "Slate" ? undefined : {
                backgroundImage: `url("/previews/${name.toLowerCase()}.webp")`,
              }} />
              <span>{name}{picked && <b>✓</b>}</span>
            </button>
          );
        })}
      </div>
      <h2>Classic themes</h2>
      <div className="themes" role="radiogroup" aria-label="Theme">
        {THEMES.map((t) => {
          const picked = themeOf(theme) === t.id;
          return (
            <button key={t.id} type="button" role="radio" aria-checked={picked} data-theme={t.id} className="theme-card" onClick={() => pick(t.id)}>
              <span className="theme-art" aria-hidden="true" style={{
                backgroundImage: `url("/previews/${t.id === "wallpaper" ? "monochrome" : t.id}.webp")`,
              }}>
                <i className="mark" style={{ "--gem": "var(--gem-1)" } as CSSProperties} />
                <i className="mark" style={{ "--gem": "var(--gem-2)" } as CSSProperties} />
              </span>
              <span className="theme-text">
                <strong>{t.label}</strong>
                <span>{t.about}</span>
              </span>
              <span className="theme-picked">{picked ? "In use" : "Use"}</span>
            </button>
          );
        })}
      </div>
    </>
  );
});

export function SettingsView({
  accounts,
  museNameOf,
  onAdd,
  onRename,
  onRemove,
  onDebug,
  section,
  onSection,
  skills,
  meetings,
}: {
  accounts: Account[];
  section: string;
  onSection: (id: string) => void;
  skills: ReactNode;
  meetings: ReactNode;
  museNameOf: (id: string) => string | null | undefined;
  onAdd: () => void;
  onRename: (id: string, label: string) => void;
  onRemove: (id: string) => void;
  onDebug: () => void;
}) {
  const [settings] = useCommand<Settings>("get_settings", {}, "settings://changed");
  const [wallpaper, setWallpaper] = useState<WallpaperTheme | null>(() => loadWallpaperTheme());
  const [syncingWallpaper, setSyncingWallpaper] = useState(false);
  const fileRef = useRef<HTMLInputElement | null>(null);
  useTauriEvent<WallpaperTheme>("theme://wallpaper", (palette) => setWallpaper(palette));
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === KEY_WALLPAPER) setWallpaper(loadWallpaperTheme());
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);
  const save = useCallback((patch: Partial<Settings>) =>
    settings ? invoke("set_settings", { settings: { ...settings, ...patch } }) : Promise.resolve(), [settings]);
  const pickTheme = useCallback((theme: string) => void save({ theme }).catch(console.error), [save]);
  const change = (patch: Partial<Settings>) => void save(patch).catch(console.error);
  const baseName = (path: string | null) => (path ? path.split(/[\\/]/).pop() || path : "");
  const wallpaperLabel = !wallpaper
    ? "Default adaptive palette"
    : wallpaper.source === "matugen"
      ? `Matched via matugen${wallpaper.wallpaper ? ` · ${baseName(wallpaper.wallpaper)}` : ""}`
      : wallpaper.source === "pywal"
        ? `Matched from pywal colors${wallpaper.wallpaper ? ` · ${baseName(wallpaper.wallpaper)}` : ""}`
        : wallpaper.source === "image"
          ? `Matched from wallpaper${wallpaper.wallpaper ? ` · ${baseName(wallpaper.wallpaper)}` : ""}`
          : wallpaper.source === "custom"
            ? `Matched from picked image${wallpaper.wallpaper ? ` · ${wallpaper.wallpaper}` : ""}`
            : "Default adaptive palette";
  const onSyncWallpaper = () => {
    if (syncingWallpaper) return;
    setSyncingWallpaper(true);
    void syncWallpaperTheme()
      .then((next) => {
        if (next) setWallpaper(next);
      })
      .finally(() => setSyncingWallpaper(false));
  };
  const onPickWallpaper = (file: File | undefined) => {
    if (!file) return;
    setSyncingWallpaper(true);
    void applyCustomWallpaperFile(file)
      .then((next) => setWallpaper(next))
      .catch(console.error)
      .finally(() => {
        setSyncingWallpaper(false);
        if (fileRef.current) fileRef.current.value = "";
      });
  };

  return (
    <Page
      title="Settings"
      section={section}
      onSection={onSection}
      sections={[
        {
          id: "look",
          name: "Appearance",
          content: section === "look" && (
            <>
            {settings && (
              <section className="group">
                <h2>Scenery
                  <Segmented
                    label="Scene lighting"
                    value={settings.theme.endsWith("-dark") ? "dark" : "light"}
                    options={[{ value: "light", label: "Light" }, { value: "dark", label: "Dark" }]}
                    onChange={mode => change({ theme: (sceneOf(settings.theme) ?? "Riviera").toLowerCase() + (mode === "dark" ? "-dark" : "") })}
                  />
                </h2>
                <ThemeChoices theme={settings.theme} pick={pickTheme} />
                {themeOf(settings.theme) === "wallpaper" && (
                  <div className="wallpaper-bar">
                    <div className="wallpaper-swatches" aria-hidden="true">
                      {[
                        wallpaper?.canvas ?? "#0d1015",
                        wallpaper?.primary ?? "#8eb8ff",
                        wallpaper?.secondary ?? "#9ce0d0",
                        wallpaper?.tertiary ?? "#c5d9ff",
                        wallpaper?.text ?? "#eef2f8",
                      ].map((hex, i) => (
                        <span key={i} className="wallpaper-swatch" style={{ background: hex }} />
                      ))}
                    </div>
                    <span className="wallpaper-meta">{wallpaperLabel}</span>
                    <div className="wallpaper-actions">
                      <button type="button" className="button quiet" disabled={syncingWallpaper} onClick={onSyncWallpaper}>
                        {syncingWallpaper ? "Syncing…" : "Sync wallpaper"}
                      </button>
                      <button type="button" className="button quiet" disabled={syncingWallpaper} onClick={() => fileRef.current?.click()}>
                        Pick image…
                      </button>
                      <input
                        ref={fileRef}
                        type="file"
                        accept="image/*"
                        hidden
                        onChange={(e) => onPickWallpaper(e.target.files?.[0])}
                      />
                    </div>
                  </div>
                )}
              </section>
            )}
            {settings && (
              <section className="group">
                <h2>Text and layout</h2>
                <div className="list">
                  <article className="item">
                    <div className="item-text">
                      <strong>Text size</strong>
                        </div>
                    <Segmented
                      label="Text size"
                      value={String(settings.text_size ?? 100)}
                      options={[
                        { value: "90", label: "Small" },
                        { value: "100", label: "Normal" },
                        { value: "110", label: "Large" },
                        { value: "125", label: "Larger" },
                      ]}
                      onChange={(size) => change({ text_size: Number(size) })}
                    />
                  </article>
                  <Option
                    title="Compact layout"
                    about="Less space, so more fits."
                    on={!!settings.compact}
                    onChange={(on) => change({ compact: on })}
                  />
                </div>
              </section>
            )}
            </>
          ),
        },
        {
          id: "accounts",
          name: "Accounts",
          content: (
            <>
            <Accounts accounts={accounts} museNameOf={museNameOf} onAdd={onAdd} onRename={onRename} onRemove={onRemove} />
            </>
          ),
        },
        {
          id: "usage",
          name: "Usage",
          content: section === "usage" && <UsageSection accounts={accounts} museNameOf={museNameOf} />,
        },
        { id: "skills", name: "Skills", content: skills },
        { id: "meetings", name: "Meetings", content: meetings },
        {
          id: "notifications",
          name: "Notifications",
          content: (
            <>
            {settings && (
              <section className="group">
                <h2>
                  Notifications
                  <button className="button quiet small" onClick={() => void invoke("test_notification")}>
                    Send a test
                  </button>
                </h2>
                <div className="list">
                  <Option
                    title="When Muse needs your OK"
                    about="Only while neither the app nor the pill is on screen. Answer right from the notification."
                    on={settings.notify_approvals}
                    onChange={(on) => change({ notify_approvals: on })}
                  />
                  <Option
                    title="When Muse finishes"
                    about="Only longer tasks, while you can't see the app."
                    on={settings.notify_finished}
                    onChange={(on) => change({ notify_finished: on })}
                  />
                  <Option
                    title="Keep running when the window is closed"
                    about="In the tray, so notifications keep arriving."
                    on={settings.keep_running}
                    onChange={(on) => change({ keep_running: on })}
                  />
                </div>
              </section>
            )}
            </>
          ),
        },
        {
          id: "pill",
          name: "Top pill & Voice",
          content: (
            <>
              <PillSettings />
            </>
          ),
        },
        {
          id: "access",
          name: "What Muse can do",
          content: (
            <>
            {settings && (
              <section className="group">
                <h2>Muse in this app</h2>
                <div className="list">
                  <Option
                    title="Let Muse use this app"
                    about="It opens pages, reads and clicks in them, and uses tools. You see each step in Activity."
                    on={settings.app_tools}
                    onChange={(on) => change({ app_tools: on })}
                  />
                  <AlwaysAllowed accounts={accounts} museNameOf={museNameOf} />
                </div>
              </section>
            )}
            <MuseMemory accounts={accounts} museNameOf={museNameOf} />
            {settings && <ComputerAccess settings={settings} save={save} />}
            </>
          ),
        },
        {
          id: "relay",
          name: "Relay",
          content: (
            <>
            <Relay accounts={accounts} />
            </>
          ),
        },
        {
          id: "about",
          name: "About",
          content: (
            <>
            <section className="group">
              <h2>About</h2>
              <div className="list">
                <Updates />
                <article className="item">
                  <div className="item-text">
                    <strong>When something goes wrong</strong>
                    <span>What the app knows about itself, with secrets removed.</span>
                  </div>
                  <button className="button small" onClick={onDebug}>
                    Open the debugger
                  </button>
                </article>
                <details className="item-fold">
                  <summary>Keyboard shortcuts</summary>
                  <dl className="shortcuts">
                    <dt>
                      <kbd>Ctrl K</kbd>
                    </dt>
                    <dd>Go to anything</dd>
                    <dt>
                      <kbd>Ctrl 1 to 9</kbd>
                    </dt>
                    <dd>Switch account</dd>
                    <dt>
                      <kbd>Alt 1 to 9</kbd>
                    </dt>
                    <dd>Switch open chat tab</dd>
                    <dt>
                      <kbd>Ctrl Tab</kbd>
                    </dt>
                    <dd>New page beside the chat</dd>
                    <dt>
                      <kbd>Ctrl W</kbd>
                    </dt>
                    <dd>Close the open page tab</dd>
                    <dt>
                      <kbd>Ctrl M</kbd>
                    </dt>
                    <dd>Start or stop dictation in chat</dd>
                    <dt>
                      <kbd>Ctrl Shift M</kbd>
                    </dt>
                    <dd>Show or hide Muse from anywhere</dd>
                    <dt>
                      <kbd>Ctrl Shift Space</kbd>
                    </dt>
                    <dd>Quick ask: a question to either Muse from anywhere</dd>
                    <dt>
                      <kbd>{KEYS.allow}</kbd> <kbd>{KEYS.deny}</kbd>
                    </dt>
                    <dd>Allow once, or don't allow, the first request waiting</dd>
                  </dl>
                </details>
              </div>
            </section>
            </>
          ),
        },
      ]}
    />
  );
}
