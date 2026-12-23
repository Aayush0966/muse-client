import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Mark, Page } from "../components/bits";
import { useTauriEvent } from "../hooks";
import { hueFor } from "../storage";
import type { Account, Meter, Usage } from "../types";

function Bar({ meter, delta }: { meter: Meter; delta?: number | null }) {
  const percent = meter.percent === null ? null : Math.round(meter.percent);
  const value = meter.value || (percent === null ? "" : `${percent}% used`);
  const suffix = delta && delta > 0 ? ` · +${delta}% today` : "";
  return (
    <div className="meter">
      <div className="meter-line">
        <span>{meter.label}</span>
        <span>{value}{suffix}</span>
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

function AccountUsage({
  account,
  hue,
  muse,
  turn,
  best,
  onLoaded,
  onOpen,
}: {
  account: Account;
  hue: string;
  muse: string | null | undefined;
  turn: number;
  best: boolean;
  onLoaded: (id: string, usage: Usage | null) => void;
  onOpen: () => void;
}) {
  const [usage, setUsage] = useState<Usage | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const load = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const next = await invoke<Usage>("muse_usage", { account: account.id });
      setUsage(next);
      onLoaded(account.id, next);
    } catch (e) {
      setError(String(e));
      onLoaded(account.id, null);
    }
    setLoading(false);
  }, [account.id, onLoaded]);
  useEffect(() => void load(), [load, turn]);

  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} account={account.id} />
        <div className="account-who">
          <h3>{account.label}</h3>
          <span>{[muse, usage?.plan, best ? "Most room left" : null].filter(Boolean).join(" · ")}</span>
        </div>
        {best && (
          <button className="button small primary" onClick={onOpen}>
            Open chat
          </button>
        )}
      </div>
      <div className="usage-body">
        {usage && (
          <>
            <Bar meter={usage.main} delta={usage.delta_today} />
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

export function UsageView({
  accounts,
  museNameOf,
  onShow,
}: {
  accounts: Account[];
  museNameOf: (id: string) => string | null | undefined;
  onShow: (account: string) => void;
}) {
  const [turn, setTurn] = useState(0);
  const [byId, setById] = useState<Record<string, Usage>>({});
  useTauriEvent("login://changed", () => setTurn((n) => n + 1));
  const onLoaded = useCallback((id: string, usage: Usage | null) => {
    setById((prev) => {
      if (!usage) {
        if (!(id in prev)) return prev;
        const next = { ...prev };
        delete next[id];
        return next;
      }
      return { ...prev, [id]: usage };
    });
  }, []);
  const measured = accounts
    .map((a) => ({ id: a.id, percent: byId[a.id]?.main.percent ?? null }))
    .filter((entry): entry is { id: string; percent: number } => entry.percent !== null);
  const bestId =
    measured.length >= 2
      ? measured.reduce((best, cur) => (cur.percent < best.percent ? cur : best)).id
      : null;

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
          <AccountUsage
            key={a.id}
            account={a}
            hue={hueFor(accounts, a.id)}
            muse={museNameOf(a.id)}
            turn={turn}
            best={bestId === a.id}
            onLoaded={onLoaded}
            onOpen={() => onShow(a.id)}
          />
        ))}
      </section>
    </Page>
  );
}
