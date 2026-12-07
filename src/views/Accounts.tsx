import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Mark } from "../components/bits";
import { hueFor } from "../storage";
import type { Account, LightStatus } from "../types";

function AccountCard({
  account,
  hue,
  muse,
  status,
  only,
  refresh,
  onRename,
  onRemove,
}: {
  account: Account;
  hue: string;
  muse: string | null | undefined;
  status: LightStatus | undefined;
  only: boolean;
  refresh: () => Promise<void>;
  onRename: (label: string) => void;
  onRemove: () => void;
}) {
  const [name, setName] = useState(account.label);
  const [sure, setSure] = useState(false);
  const [source, setSource] = useState("");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const save = () => (name.trim() ? onRename(name.trim()) : setName(account.label));
  const sources = status?.sources ?? [];
  const chosen = sources.find((s) => s.id === source) ?? sources.find((s) => s.label === status?.source) ?? sources[0];
  const light = !!status?.light;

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

  const about = light
    ? `Light chat with ${muse ?? "your Muse"}`
    : muse
      ? `Website view of ${muse}`
      : "Website view";

  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} />
        <div className="account-who">
          <input
            className="field bare"
            aria-label="Account name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={save}
            onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
          />
          <span>{sure ? "Removing signs this account out of the app." : about}</span>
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
      </div>

      {status?.same_as && (
        <p className="account-warn" role="alert">
          This shows the same Muse as {status.same_as}. Pick this account's website login below and press Change login.
        </p>
      )}

      {status && (
        <div className="account-body">
          <span className="label">
            {busy || (chosen ? "Chat login" : "To use the light chat, sign in to muse.ai in this account's tab first.")}
          </span>
          {!busy && (
            <>
              {chosen && (
                <>
                  <select className="field" aria-label={`Login for ${account.label}`} value={chosen.id} onChange={(e) => setSource(e.target.value)}>
                    {sources.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.label}
                      </option>
                    ))}
                  </select>
                  <button className={`button small${light ? "" : " primary"}`} onClick={() => void run("Connecting…", "light_sign_in", { source: chosen.id })}>
                    {light ? "Change login" : "Use light chat"}
                  </button>
                </>
              )}
              {light && (
                <button className="button quiet small" onClick={() => void run("Switching…", "light_use_website", { website: true })}>
                  Use website
                </button>
              )}
              {!light && status.signed_in && (
                <button className="button small" onClick={() => void run("Switching…", "light_use_website", { website: false })}>
                  Use saved login
                </button>
              )}
              {status.signed_in && (
                <button className="button quiet small" onClick={() => void run("Signing out…", "light_sign_out", {})}>
                  Sign out
                </button>
              )}
            </>
          )}
        </div>
      )}
      {error && <p className="error">{error}</p>}
    </article>
  );
}

/** Each account: its name, and whether its chat is the light one or muse.ai. */
export function Accounts({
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
      <h2>
        Accounts
        <button className="button small" onClick={onAdd}>
          Add account
        </button>
      </h2>
      <p className="group-note">
        The light chat talks to your Muse without loading muse.ai, using far less memory. It copies a muse.ai login from
        this computer and relies on Muse's private protocol, which can change without notice. Restart the app after
        switching to get the full memory saving.
      </p>
      {accounts.map((a) => (
        <AccountCard
          key={a.id}
          account={a}
          hue={hueFor(accounts, a.id)}
          muse={museNameOf(a.id)}
          status={list.find((s) => s.id === a.id)}
          only={accounts.length <= 1}
          refresh={refresh}
          onRename={(label) => onRename(a.id, label)}
          onRemove={() => onRemove(a.id)}
        />
      ))}
    </section>
  );
}
