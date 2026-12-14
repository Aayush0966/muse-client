import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Page, Switch } from "../components/bits";
import { useCommand } from "../hooks";
import { Accounts } from "./Accounts";
import type { Account, Settings, UpdateState } from "../types";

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

/** Only in the Linux tab-session mode (gadget/README.md). */
function TabSharing() {
  const [state, setState] = useState<{ available: boolean; running: boolean; origin?: string }>({ available: false, running: false });
  const [error, setError] = useState("");
  async function share(action: "start" | "stop" | "status") {
    try {
      setState(await invoke("gadget_session", { action }));
      if (action !== "status") setError("");
    } catch (e) {
      if (action !== "status") setError(String(e));
    }
  }
  useEffect(() => {
    void share("status");
    const timer = setInterval(() => void share("status"), 5000);
    return () => clearInterval(timer);
  }, []);
  if (!state.available) return null;
  return (
    <section className="group">
      <h2>Tab sharing</h2>
      <div className="list">
        <article className="item">
          <div className="item-text">
            <strong>{state.running ? `Sharing ${state.origin}` : "Share the current tab with Muse"}</strong>
            <span>{error || "One HTTPS site, up to 10 minutes. Clicks and typing need your approval."}</span>
          </div>
          <button className="button small" onClick={() => void share(state.running ? "stop" : "start")}>
            {state.running ? "Stop sharing" : "Share tab"}
          </button>
        </article>
      </div>
    </section>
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

/** Folders Muse's computer tools may use. The Rust side checks each new one
 * is a real folder (not /) and stores its full path. */
function ComputerAccess({ folders, save }: { folders: string[]; save: (folders: string[]) => Promise<void> }) {
  const [path, setPath] = useState("");
  const [error, setError] = useState("");
  const apply = (next: string[]) =>
    save(next).then(
      () => setError(""),
      (e) => setError(String(e)),
    );
  return (
    <section className="group">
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

export function SettingsView({
  accounts,
  museNameOf,
  onAdd,
  onRename,
  onRemove,
}: {
  accounts: Account[];
  museNameOf: (id: string) => string | null | undefined;
  onAdd: () => void;
  onRename: (id: string, label: string) => void;
  onRemove: (id: string) => void;
}) {
  const [settings, refresh] = useCommand<Settings>("get_settings", {}, "settings://changed");
  const [bridge] = useCommand<string>("bridge_status");
  const [reset, setReset] = useState("");
  const save = (patch: Partial<Settings>) =>
    settings ? invoke("set_settings", { settings: { ...settings, ...patch } }).then(refresh) : Promise.resolve();
  const change = (patch: Partial<Settings>) => void save(patch).catch(console.error);

  return (
    <Page title="Settings" intro="Your accounts, and how Muse reaches you.">
      <Accounts accounts={accounts} museNameOf={museNameOf} onAdd={onAdd} onRename={onRename} onRemove={onRemove} />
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
        <section className="group">
          <h2>Muse in this app</h2>
          <div className="list">
            <Option
              title="Let Muse use this app"
              about="Muse can open sites in tabs here, read and click in them, and use tools. The chat shows each one."
              on={settings.app_tools}
              onChange={(on) => change({ app_tools: on })}
            />
            <Option
              title="SSH access"
              about={`Agents reaching this computer over SSH may drive the app through the bridge, only for a Muse whose open chat is in Work mode. Off refuses them with a clear message. Also /ssh on and /ssh off in a chat. Bridge: ${bridge ?? "off"}.`}
              on={settings.ssh_access}
              onChange={(on) => change({ ssh_access: on })}
            />
            <article className="item">
              <div className="item-text">
                <strong>Tools you always allow</strong>
                <span>{reset || "Basic checks like disk space run freely; other programs on this computer ask first. This forgets your “Always allow” answers."}</span>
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
      {settings && <ComputerAccess folders={settings.allowed_folders} save={(allowed_folders) => save({ allowed_folders })} />}
      <TabSharing />
      <section className="group">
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
        </dl>
      </section>
      <section className="group">
        <h2>About</h2>
        <div className="list">
          <article className="item">
            <div className="item-text">
              <strong>Agent bridge</strong>
              <span>{bridge === "off" ? "Off. Start Muse with a bridge token to let agents drive it (BRIDGE.md)." : bridge}</span>
            </div>
          </article>
          <Updates />
        </div>
      </section>
    </Page>
  );
}
