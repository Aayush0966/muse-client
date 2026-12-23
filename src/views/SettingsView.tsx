import { invoke } from "@tauri-apps/api/core";
import { useState, type CSSProperties } from "react";
import { Page, Segmented, Switch } from "../components/bits";
import { useCommand } from "../hooks";
import { Accounts } from "./Accounts";
import type { Account, RelayView, Settings, UpdateState } from "../types";
import { themeOf, THEMES } from "../theme";
import { KEYS } from "../approval";

/** Every section below, in order; the names are what the docs call them. */
const SECTIONS = [
  { id: "themes", name: "Themes" },
  { id: "accounts", name: "Accounts" },
  { id: "layout", name: "Text and layout" },
  { id: "notifications", name: "Notifications" },
  { id: "in-app", name: "Muse in this app" },
  { id: "always-allowed", name: "Always allowed" },
  { id: "computer-access", name: "Computer access" },
  { id: "full-shell", name: "Full shell" },
  { id: "relay", name: "Relay" },
  { id: "shortcuts", name: "Shortcuts" },
  { id: "about", name: "About" },
];

function Option({ title, about, on, onChange }: { title: string; about: string; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <article className="item">
      <div className="item-text">
        <strong>{title}</strong>
        <span>{about}</span>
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

/** "Always allow" rules made from approval cards: per Muse, kept across
    restarts. Removing one makes those requests ask again. */
function AlwaysAllowed({ accounts, museNameOf }: { accounts: Account[]; museNameOf: (id: string) => string | null | undefined }) {
  const [rules, refresh] = useCommand<Rule[]>("approval_rules");
  const [error, setError] = useState("");
  const nameOf = (id: string) => museNameOf(id) || accounts.find((a) => a.id === id)?.label || id;
  const remove = (id: string) => {
    setError("");
    void invoke("approval_rule_remove", { id }).then(() => refresh(), (e) => setError(String(e)));
  };
  return (
    <section id="always-allowed" className="group">
      <h2>Always allowed</h2>
      <p className="group-note">
        Requests Muse makes that you told to stop asking about, from the “Always allow” button on an approval. Each one
        covers one Muse. “Approve all” in a chat is separate and is set per chat.
      </p>
      <div className="list">
        {!rules?.length && (
          <article className="item">
            <div className="item-text">
              <span>Nothing yet. Every request asks, unless its chat is set to approve them.</span>
            </div>
          </article>
        )}
        {rules?.map((rule) => (
          <article key={rule.id} className="item">
            <div className="item-text">
              <strong>{rule.target}</strong>
              <em>
                {nameOf(rule.account)} · since {new Date(rule.added_ms).toLocaleDateString()}
              </em>
            </div>
            <button className="button small" onClick={() => remove(rule.id)}>
              Remove
            </button>
          </article>
        ))}
      </div>
      {error && <em className="error">{error}</em>}
    </section>
  );
}

/** Folders Muse's computer tools may use. The Rust side checks each new one
 * is a real folder (not /) and stores its full path. */
/** The full shell (shell.rs): off by default, its own switch, confirmed before it turns on. */
function FullShell({ settings, change }: { settings: Settings; change: (patch: Partial<Settings>) => void }) {
  const [confirming, setConfirming] = useState(false);
  const [note, setNote] = useState("");
  const stop = () =>
    void invoke<number>("shell_stop_all").then(
      (n) => setNote(n ? `Stopped ${n} running command${n === 1 ? "" : "s"}.` : "Nothing was running."),
      (e) => setNote(String(e)),
    );
  return (
    <section id="full-shell" className="group">
      <h2>Full shell</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>Let Muse run shell commands, like SSH</strong>
            <span>
              Off by default, and separate from the folders above. Through the relay only, in Work chats only.
              Every command asks you first and shows exactly what will run; “this session” covers only that exact command.
              The folders only choose where a command starts: once it runs it can do anything you can, and what it prints goes
              to Muse. sudo is never run. Turning this off stops every running command. Each command is listed under Debug,
              without its output.
            </span>
            {note && <em>{note}</em>}
          </div>
          {settings.shell_access || !confirming ? (
            <Switch
              on={settings.shell_access}
              onChange={(on) => {
                if (on) setConfirming(true);
                else change({ shell_access: false });
              }}
              label="Full shell"
            />
          ) : (
            <div className="need-actions">
              <button
                className="button small"
                onClick={() => {
                  setConfirming(false);
                  change({ shell_access: true });
                }}
              >
                Yes, allow commands that I approve
              </button>
              <button className="button quiet small" onClick={() => setConfirming(false)}>
                Cancel
              </button>
            </div>
          )}
        </article>
        {settings.shell_access && (
          <article className="item">
            <div className="item-text">
              <strong>Stop all shell commands</strong>
              <span>Ends every command Muse has running, now, and forgets “this session” approvals. The switch stays on.</span>
            </div>
            <button className="button small" onClick={stop}>
              Stop all
            </button>
          </article>
        )}
      </div>
    </section>
  );
}

function ComputerAccess({ folders, save }: { folders: string[]; save: (folders: string[]) => Promise<void> }) {
  const [path, setPath] = useState("");
  const [error, setError] = useState("");
  const apply = (next: string[]) =>
    save(next).then(
      () => setError(""),
      (e) => setError(String(e)),
    );
  return (
    <section id="computer-access" className="group">
      <h2>Computer access</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>Folders Muse may use</strong>
            <span>
              In Work chats only. Muse reads files and runs read-only commands (ls, cat, grep, git status and diff…) in these
              folders without asking. Writing, editing and any other command ask you first, showing exactly what will run,
              unless that chat is set to Approve all; destructive ones (rm, mv, chmod, kill, git push…) are marked and always
              ask. sudo never runs. Keys, .env and credential files
              stay off limits. Every action is listed under Debug.
            </span>
            {error && <em className="error">{error}</em>}
          </div>
        </article>
        {folders.length === 0 && (
          <article className="item">
            <div className="item-text">
              <span>None yet, so Muse cannot touch files or run commands here.</span>
            </div>
          </article>
        )}
        {folders.map((folder) => (
          <article className="item" key={folder}>
            <div className="item-text">
              <span className="folder-path">{folder}</span>
            </div>
            <button className="button small" onClick={() => void apply(folders.filter((f) => f !== folder))}>
              Remove
            </button>
          </article>
        ))}
        <form
          className="item folder-add"
          onSubmit={(event) => {
            event.preventDefault();
            if (!path.trim()) return;
            void apply([...folders, path.trim()]).then(() => setPath(""));
          }}
        >
          <input
            className="field"
            value={path}
            onChange={(event) => setPath(event.target.value)}
            placeholder="~/work/project"
            aria-label="Folder to allow"
          />
          <button className="button small" type="submit" disabled={!path.trim()}>
            Allow folder
          </button>
        </form>
      </div>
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
    <section id="relay" className="group">
      <h2>Relay</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>Let Muse reach this app through your relay</strong>
            <span>
              The app dials out to your relay, so Muse needs no tunnel. Work chats only. Computer tools only reach your
              allowed folders and ask before writes. Each account has its own slot and secrets. Off until you switch it on.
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

export function SettingsView({
  accounts,
  museNameOf,
  onAdd,
  onRename,
  onRemove,
  onDebug,
}: {
  accounts: Account[];
  museNameOf: (id: string) => string | null | undefined;
  onAdd: () => void;
  onRename: (id: string, label: string) => void;
  onRemove: (id: string) => void;
  onDebug: () => void;
}) {
  const [settings, refresh] = useCommand<Settings>("get_settings", {}, "settings://changed");
  const [reset, setReset] = useState("");
  const save = (patch: Partial<Settings>) =>
    settings ? invoke("set_settings", { settings: { ...settings, ...patch } }).then(refresh) : Promise.resolve();
  const change = (patch: Partial<Settings>) => void save(patch).catch(console.error);

  return (
    <Page title="Settings" intro="Your accounts, and how Muse reaches you." sections={SECTIONS}>
      {settings && (
        <section id="themes" className="group">
          <h2>Themes</h2>
          <div className="themes" role="radiogroup" aria-label="Theme">
            {THEMES.map((t) => {
              const picked = themeOf(settings.theme) === t.id;
              return (
                <button key={t.id} type="button" role="radio" aria-checked={picked} data-theme={t.id} className="theme-card" onClick={() => change({ theme: t.id })}>
                  <span className="theme-art" aria-hidden="true">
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
        </section>
      )}
      <Accounts accounts={accounts} museNameOf={museNameOf} onAdd={onAdd} onRename={onRename} onRemove={onRemove} />
      {settings && (
        <section id="layout" className="group">
          <h2>Text and layout</h2>
          <div className="list">
            <article className="item">
              <div className="item-text">
                <strong>Text size</strong>
                <span>For this app and your chats. Websites keep their own.</span>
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
              about="Less space between messages, tabs and rows, so more fits."
              on={!!settings.compact}
              onChange={(on) => change({ compact: on })}
            />
          </div>
        </section>
      )}
      {settings && (
        <section id="notifications" className="group">
          <h2>
            Notifications
            <button className="button quiet small" onClick={() => void invoke("test_notification")}>
              Send a test
            </button>
          </h2>
          <div className="list">
            <Option
              title="When Muse needs your OK"
              about="Permission questions, from Muse or from a tool on this computer."
              on={settings.notify_approvals}
              onChange={(on) => change({ notify_approvals: on })}
            />
            <Option
              title="When Muse finishes"
              about="Only for longer tasks you aren't watching."
              on={settings.notify_finished}
              onChange={(on) => change({ notify_finished: on })}
            />
            <Option
              title="Keep running when the window is closed"
              about="Stays in the tray so notifications keep arriving. Quit from the tray menu."
              on={settings.keep_running}
              onChange={(on) => change({ keep_running: on })}
            />
          </div>
        </section>
      )}
      {settings && (
        <section id="in-app" className="group">
          <h2>Muse in this app</h2>
          <div className="list">
            <Option
              title="Let Muse use this app"
              about="Muse can open sites in tabs here, read and click in them, and use tools. The chat shows each one."
              on={settings.app_tools}
              onChange={(on) => change({ app_tools: on })}
            />
            <Option
              title="Desktop access"
              about="In Work chats, Muse may see and drive your real desktop: screenshot, list and focus windows, click, type, press keys. For native apps (Discord/Vesktop, Signal), file pickers and dialogs the app browser cannot reach. Every action asks you first, showing exactly what will happen; you can Always allow a tool per account. Mouse clicks need ydotool installed with its daemon running. Off by default."
              on={settings.desktop_access}
              onChange={(on) => change({ desktop_access: on })}
            />
            <article className="item">
              <div className="item-text">
                <strong>Tools you always allow</strong>
                <span>{reset || "Desktop tools you told to stop asking. This forgets your “Always allow” answers, so they ask again."}</span>
              </div>
              <button
                className="button small"
                onClick={() =>
                  void invoke("reset_permissions").then(
                    () => setReset("Done. They will all ask again."),
                    (e) => setReset(String(e)),
                  )
                }
              >
                Ask again
              </button>
            </article>
          </div>
        </section>
      )}
      <AlwaysAllowed accounts={accounts} museNameOf={museNameOf} />
      {settings && <ComputerAccess folders={settings.allowed_folders} save={(allowed_folders) => save({ allowed_folders })} />}
      {settings && <FullShell settings={settings} change={change} />}
      <Relay accounts={accounts} />
      <section id="shortcuts" className="group">
        <h2>Shortcuts</h2>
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
            <kbd>Ctrl Tab</kbd>
          </dt>
          <dd>New tab</dd>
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
      </section>
      <section id="about" className="group">
        <h2>About</h2>
        <div className="list">
          <Updates />
          <article className="item">
            <div className="item-text">
              <strong>When something goes wrong</strong>
              <span>What the app knows about itself, with secrets removed, to copy or save for whoever is helping you.</span>
            </div>
            <button className="button small" onClick={onDebug}>
              Open the debugger
            </button>
          </article>
        </div>
      </section>
    </Page>
  );
}
