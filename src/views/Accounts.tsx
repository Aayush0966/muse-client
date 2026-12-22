import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Mark } from "../components/bits";
import { useTauriEvent } from "../hooks";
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
  const chosen = sources.find((s) => s.id === source) ?? sources[0];
  const signedIn = !!status?.signed_in;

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

  const about = !status ? "" : signedIn ? `Chatting with ${muse ?? "your Muse"}` : "Not signed in";

  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} account={account.id} />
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
          This shows the same Muse as {status.same_as}. Sign in again as a different one.
        </p>
      )}

      {status && (
        <div className="account-body">
          <button
            className={`button small${signedIn ? "" : " primary"}`}
            onClick={() => void run("", "sign_in_web", {})}
          >
            {signedIn ? "Sign in as someone else" : "Sign in with muse.ai"}
          </button>
          {signedIn && (
            <button className="button quiet small" onClick={() => void run("Signing out…", "light_sign_out", {})}>
              Sign out
            </button>
          )}
          <span className="label">{busy}</span>
          {!busy && chosen && (
            <>
              <select className="field" aria-label={`A login already on this computer, for ${account.label}`} value={chosen.id} onChange={(e) => setSource(e.target.value)}>
                {sources.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.label}
                  </option>
                ))}
              </select>
              <button className="button quiet small" onClick={() => void run("Checking that login…", "light_sign_in", { source: chosen.id })}>
                Use this login
              </button>
            </>
          )}
        </div>
      )}
      {error && <p className="error">{error}</p>}
    </article>
  );
}

/** Each account: its name and its login. */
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
  useTauriEvent("login://changed", () => void refresh());

  return (
    <section id="accounts" className="group">
      <h2>
        Accounts
        <button className="button small" onClick={onAdd}>
          Add account
        </button>
      </h2>
      <p className="group-note">
        Chats connect straight to your Muse, without loading muse.ai. That relies on Muse's private protocol, which can
        change without notice.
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
