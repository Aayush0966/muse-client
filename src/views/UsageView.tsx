import { useEffect, type CSSProperties } from "react";
import { Mark } from "../components/bits";
import { refreshUsage, useUsage } from "../usage";
import { hueFor } from "../storage";
import type { Account, Meter, Usage } from "../types";

function Bar({ meter }: { meter: Meter }) {
  const percent = meter.percent === null ? null : Math.round(meter.percent);
  const value = meter.value || (percent === null ? "" : `${percent}% used`);
  return (
    <div className="meter">
      <div className="meter-line">
        <span>{meter.label}</span>
        <span>{value}</span>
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

const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });
const points = (n: number) => (n > 0 && n < 0.01 ? "<0.01" : number.format(n)) + " pp";
const dateLabel = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });

function History({ history }: { history: NonNullable<Usage["history"]> }) {
  const days = Object.entries(history.daily).sort(([a], [b]) => b.localeCompare(a));
  return (
    <>
      <div className="usage-periods">
        <div>Today<strong>{points(history.daily[history.today])}</strong></div>
        <div>This month<strong>{points(history.month)}</strong></div>
      </div>
      <details className="usage-days">
        <summary>Daily breakdown · {days.length} {days.length === 1 ? "day" : "days"} tracked</summary>
        {days.map(([date, amount]) => (
          <div key={date} className="meter-line">
            <time dateTime={date}>{dateLabel.format(new Date(date + "T12:00:00"))}</time>
            <span>{points(amount)}</span>
          </div>
        ))}
      </details>
    </>
  );
}

function AccountUsage({ account, hue, muse }: { account: Account; hue: string; muse?: string | null }) {
  const sample = useUsage(account.id);
  const usage = sample?.usage;
  useEffect(() => { void refreshUsage(account.id, 15_000); }, [account.id]);
  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} account={account.id} />
        <div className="account-who">
          <h3>{account.label}</h3>
          <span>{[muse, usage?.plan].filter(Boolean).join(" · ")}</span>
        </div>
        <button className="button small" disabled={sample?.loading} onClick={() => void refreshUsage(account.id)}>
          {sample?.loading ? "Refreshing…" : "Refresh"}
        </button>
      </div>
      <div className="usage-body" aria-live="polite">
        {usage && (
          <>
            <Bar meter={usage.main} />
            {usage.note && <p className="usage-note">{usage.note}</p>}
            {usage.extra && <Bar meter={usage.extra} />}
            {usage.history ? <History history={usage.history} /> : <p className="usage-note">Daily tracking unavailable.</p>}
          </>
        )}
        {sample?.error && <p className="error">{sample.error}</p>}
      </div>
    </article>
  );
}

export function UsageSection({ accounts, museNameOf }: {
  accounts: Account[];
  museNameOf: (id: string) => string | null | undefined;
}) {
  return (
    <section className="group">
      <h2>Plan usage</h2>
      <p className="usage-note">
        Daily and monthly totals count increases in your plan meter in percentage points (pp).
        Tracking starts with the first reading each local day on this device. Gaps and resets can miss usage.
      </p>
      {accounts.map(a => <AccountUsage key={a.id} account={a} hue={hueFor(accounts, a.id)} muse={museNameOf(a.id)} />)}
    </section>
  );
}
