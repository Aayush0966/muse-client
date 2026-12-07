import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Orb, Page, Switch } from "../components/bits";
import { useCommand } from "../hooks";
import { hueFor, UPDATE_REPO } from "../storage";
import { LightChat } from "./LightChat";
import type { Account, Settings } from "../types";

function AccountRow({
  account,
  hue,
  only,
  onRename,
  onRemove,
}: {
  account: Account;
  hue: string;
  only: boolean;
  onRename: (label: string) => void;
  onRemove: () => void;
}) {
  const [name, setName] = useState(account.label);
  const [sure, setSure] = useState(false);
  const save = () => (name.trim() ? onRename(name.trim()) : setName(account.label));
  return (
    <article className="item">
      <Orb name={account.label} hue={hue} />
      <div className="item-text">
        <input
          className="field bare"
          aria-label="Account name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          onBlur={save}
          onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
        />
        {sure && <em>Removing signs this account out of the app.</em>}
      </div>
      {sure ? (
        <>
          <button className="button danger small" onClick={onRemove}>
            Remove account
          </button>
          <button className="button quiet small" onClick={() => setSure(false)}>
            Keep
          </button>
        </>
      ) : (
        <button className="button quiet small" disabled={only} onClick={() => setSure(true)}>
          Remove
        </button>
      )}
    </article>
  );
}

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

export function SettingsView({
  accounts,
  onAdd,
  onRename,
  onRemove,
}: {
  accounts: Account[];
  onAdd: () => void;
  onRename: (id: string, label: string) => void;
  onRemove: (id: string) => void;
}) {
  const [settings, refresh] = useCommand<Settings>("get_settings");
  const [bridge] = useCommand<string>("bridge_status");
  const [update, setUpdate] = useState("");
  const change = (patch: Partial<Settings>) =>
    settings && void invoke("set_settings", { settings: { ...settings, ...patch } }).then(refresh).catch(console.error);

  async function checkUpdates() {
    setUpdate("Checking…");
    try {
      const current = await getVersion();
      const res = await fetch(`https://api.github.com/repos/${UPDATE_REPO}/releases/latest`);
      const data = res.ok ? ((await res.json()) as { tag_name?: unknown }) : {};
      const latest = String(data.tag_name ?? "").replace(/^v/, "");
      if (!latest) setUpdate("No releases published yet.");
      else if (latest === current) setUpdate(`You're on the latest version, ${current}.`);
      else setUpdate(`Version ${latest} is out. You have ${current}.`);
    } catch {
      setUpdate("Couldn't check. Are you online?");
    }
  }

  return (
    <Page title="Settings" intro="Your accounts, and how Muse reaches you.">
      <section className="group">
        <h2>
          Accounts
          <button className="button quiet small" onClick={onAdd}>
            Add account
          </button>
        </h2>
        <div className="list">
          {accounts.map((a) => (
            <AccountRow
              key={a.id}
              account={a}
              hue={hueFor(accounts, a.id)}
              only={accounts.length <= 1}
              onRename={(label) => onRename(a.id, label)}
              onRemove={() => onRemove(a.id)}
            />
          ))}
        </div>
      </section>
      <LightChat accounts={accounts} />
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
              about="Permission questions in a chat, and tools set to Ask me."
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
      <TabSharing />
      <section className="group">
        <h2>Shortcuts</h2>
        <dl className="shortcuts">
          <dt>Ctrl K</dt>
          <dd>Go to anything</dd>
          <dt>Ctrl 1 to 9</dt>
          <dd>Switch account</dd>
          <dt>Ctrl Tab</dt>
          <dd>New tab</dd>
          <dt>Ctrl Shift M</dt>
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
          <article className="item">
            <div className="item-text">
              <strong>Updates</strong>
              <span>{update || "Check GitHub for a newer release."}</span>
            </div>
            <button className="button small" onClick={() => void checkUpdates()}>
              Check
            </button>
          </article>
        </div>
      </section>
    </Page>
  );
}
