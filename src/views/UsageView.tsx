import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Mark, Page } from "../components/bits";
import { useTauriEvent } from "../hooks";
import { hueFor } from "../storage";
import type { Account, Meter, Usage } from "../types";

function Bar({ meter }: { meter: Meter }) {
  const percent = meter.percent === null ? null : Math.round(meter.percent);
  return (
    <div className="meter">
      <div className="meter-line">
        <span>{meter.label}</span>
        <span>{meter.value || (percent === null ? "" : `${percent}% used`)}</span>
      </div>
      {percent !== null && (
        <div
          className={`meter-track${percent >= 90 ? " high" : ""}`}
          role="meter"
          aria-label={meter.label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          {/* A sliver stays visible so "a little" never looks like "none". */}
          <div style={{ width: percent > 0 ? `max(6px, ${percent}%)` : 0 }} />
        </div>
      )}
    </div>
  );
}

function AccountUsage({ account, hue, muse, turn }: { account: Account; hue: string; muse: string | null | undefined; turn: number }) {
  const [usage, setUsage] = useState<Usage | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const load = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      setUsage(await invoke<Usage>("muse_usage", { account: account.id }));
    } catch (e) {
      setError(String(e));
    }
    setLoading(false);
  }, [account.id]);
  useEffect(() => void load(), [load, turn]);

  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} account={account.id} />
        <div className="account-who">
          <h3>{account.label}</h3>
          <span>{[muse, usage?.plan].filter(Boolean).join(", ")}</span>
        </div>
      </div>
      <div className="usage-body">
        {usage && (
          <>
            <Bar meter={usage.main} />
            {usage.note && <p className="usage-note">{usage.note}</p>}
            {usage.extra && <Bar meter={usage.extra} />}
          </>
        )}
        {!usage && loading && <p className="usage-note">Asking muse.ai…</p>}
        {error && (
          <p className="error">
            {error}{" "}
            <button className="button small" onClick={() => void load()}>
              Try again
            </button>
          </p>
        )}
      </div>
    </article>
  );
}

export function UsageView({ accounts, museNameOf }: { accounts: Account[]; museNameOf: (id: string) => string | null | undefined }) {
  const [turn, setTurn] = useState(0);
  useTauriEvent("login://changed", () => setTurn((n) => n + 1));
  return (
    <Page
      title="Usage"
      intro="What each account has used of its plan, and of anything added on top."
      actions={
        <button className="button" onClick={() => setTurn((n) => n + 1)}>
          Refresh
        </button>
      }
    >
      <section className="group">
        {accounts.map((a) => (
          <AccountUsage key={a.id} account={a} hue={hueFor(accounts, a.id)} muse={museNameOf(a.id)} turn={turn} />
        ))}
      </section>
    </Page>
  );
}
