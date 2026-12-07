import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Orb } from "../components/bits";
import { hueFor } from "../storage";
import type { Account, LightStatus } from "../types";

function Row({ account, hue, status, refresh }: { account: Account; hue: string; status: LightStatus; refresh: () => Promise<void> }) {
  const [source, setSource] = useState("");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const chosen = status.sources.find((s) => s.id === source) ?? status.sources[0];

  async function run(label: string, command: string, args: Record<string, unknown>) {
    setBusy(label);
    setError("");
    try {
      await invoke(command, { account: account.id, ...args });
    } catch (e) {
      setError(String(e));
    }
    await refresh();
    setBusy("");
  }

  const about = status.light
    ? `Light chat, signed in from ${status.source}`
    : status.signed_in
      ? `Website view. A login from ${status.source} is saved.`
      : chosen
        ? "Website view"
        : "Website view. Sign in to muse.ai in this Muse's tab, Firefox or LibreWolf first.";

  return (
    <article className="item">
      <Orb name={account.label} hue={hue} />
      <div className="item-text">
        <strong>{account.label}</strong>
        <span>{about}</span>
        {error && <em className="bad">{error}</em>}
      </div>
      {busy ? (
        <span className="busy">{busy}</span>
      ) : status.light ? (
        <>
          <button className="button small" onClick={() => void run("Switching…", "light_use_website", { website: true })}>
            Use website
          </button>
          <button className="button quiet small" onClick={() => void run("Signing out…", "light_sign_out", {})}>
            Sign out
          </button>
        </>
      ) : (
        <>
          {status.signed_in && (
            <button className="button small" onClick={() => void run("Switching…", "light_use_website", { website: false })}>
              Use light chat
            </button>
          )}
          {chosen && (
            <>
              <select className="field" aria-label={`Login for ${account.label}`} value={chosen.id} onChange={(e) => setSource(e.target.value)}>
                {status.sources.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.label}
                  </option>
                ))}
              </select>
              <button className="button small" onClick={() => void run("Connecting…", "light_sign_in", { source: chosen.id })}>
                {status.signed_in ? "Sign in again" : "Use light chat"}
              </button>
            </>
          )}
        </>
      )}
    </article>
  );
}

/** Which accounts talk to Muse directly instead of loading muse.ai. */
export function LightChat({ accounts }: { accounts: Account[] }) {
  const [list, setList] = useState<LightStatus[]>([]);
  const ids = accounts.map((a) => a.id).join(",");
  const refresh = useCallback(async () => {
    try {
      setList(await invoke<LightStatus[]>("light_status", { accounts: ids.split(",") }));
    } catch (e) {
      console.error("light_status failed", e);
    }
  }, [ids]);
  useEffect(() => void refresh(), [refresh]);

  return (
    <section className="group">
      <h2>Light chat</h2>
      <p className="group-note">
        Talks to your Muse without loading the muse.ai website, using far less memory. It copies a muse.ai login from
        this computer into ~/.config/muse-client. It relies on Muse's private protocol, which can change without
        notice; the website view is always one click away. On Linux, restart the app after switching to get the full
        memory saving.
      </p>
      <div className="list">
        {accounts.map((a) => {
          const status = list.find((s) => s.id === a.id);
          return status && <Row key={a.id} account={a} hue={hueFor(accounts, a.id)} status={status} refresh={refresh} />;
        })}
      </div>
    </section>
  );
}
