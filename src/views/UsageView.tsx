import { useEffect, type CSSProperties } from "react";
import { Mark } from "../components/bits";
import { refreshUsage, useUsage } from "../usage";
import {
  buildDailyBars,
  formatPercent,
  formatRelativeAge,
  formatTokenBudget,
  formatTokens,
  tokensFromPercent,
} from "../usageFormat";
import { hueFor } from "../storage";
import type { Account, Meter, Usage } from "../types";

function Bar({ meter, detail }: { meter: Meter; detail?: string }) {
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
      {detail && <span className="usage-sub">{detail}</span>}
    </div>
  );
}

const dateLabel = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });
const tokenLabel = (percent: number) => `~${formatTokens(tokensFromPercent(percent))} tokens`;

function History({ history }: { history: NonNullable<Usage["history"]> }) {
  const days = Object.entries(history.daily).sort(([a], [b]) => b.localeCompare(a));
  const todayPercent = history.daily[history.today] ?? 0;
  const bars = buildDailyBars(history.daily, 14);
  return (
    <>
      <div className="usage-periods">
        <div>
          Today
          <strong>{formatPercent(todayPercent)}</strong>
          <span className="usage-sub">{tokenLabel(todayPercent)}</span>
        </div>
        <div>
          This month
          <strong>{formatPercent(history.month)}</strong>
          <span className="usage-sub">{tokenLabel(history.month)}</span>
        </div>
      </div>
      {bars.length > 1 && (
        <div className="usage-chart" role="img" aria-label="Daily usage over recent days">
          {bars.map(bar => {
            const label = `${dateLabel.format(new Date(bar.date + "T12:00:00"))}: ${formatPercent(bar.percent)} (${tokenLabel(bar.percent)})`;
            const isToday = bar.date === history.today;
            return (
              <div key={bar.date} className="usage-bar-col" title={label}>
                <div
                  className={`usage-bar${isToday ? " today" : ""}${bar.percent === 0 ? " empty" : ""}`}
                  style={{ height: bar.percent > 0 ? `${Math.max(8, Math.round(bar.ratio * 100))}%` : "2px" }}
                />
              </div>
            );
          })}
        </div>
      )}
      <details className="usage-days">
        <summary>Daily breakdown · {days.length} {days.length === 1 ? "day" : "days"} tracked</summary>
        {days.map(([date, amount]) => (
          <div key={date} className="meter-line">
            <time dateTime={date}>{dateLabel.format(new Date(date + "T12:00:00"))}</time>
            <span className="usage-day-values">
              <small>{tokenLabel(amount)}</small>
              <span>{formatPercent(amount)}</span>
            </span>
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
  const updated = sample?.at && !sample.loading ? `Updated ${formatRelativeAge(sample.at)}` : null;
  const mainDetail = usage?.main.percent !== null && usage?.main.percent !== undefined
    ? formatTokenBudget(usage.main.percent)
    : undefined;
  return (
    <article className="account" style={{ "--hue": hue } as CSSProperties}>
      <div className="account-head">
        <Mark name={muse || account.label} hue={hue} account={account.id} />
        <div className="account-who">
          <h3>{account.label}</h3>
          <span>{[muse, usage?.plan, updated].filter(Boolean).join(" · ")}</span>
        </div>
        <button className="button small" disabled={sample?.loading} onClick={() => void refreshUsage(account.id)}>
          {sample?.loading ? "Refreshing…" : "Refresh"}
        </button>
      </div>
      <div className="usage-body" aria-live="polite">
        {!usage && sample?.loading && <p className="usage-note">Loading usage…</p>}
        {usage && (
          <>
            <Bar meter={usage.main} detail={mainDetail} />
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
  const refreshAll = () => {
    for (const a of accounts) void refreshUsage(a.id);
  };
  return (
    <section className="group">
      <div className="usage-head-row">
        <h2>Plan usage</h2>
        {accounts.length > 1 && (
          <button className="button small quiet" onClick={refreshAll}>Refresh all</button>
        )}
      </div>
      <p className="usage-note">
        Percentages come from your Muse plan meter. Token counts are estimated from a 500M tokens/week budget.
        Daily and monthly totals count increases from the first reading each local day on this device.
      </p>
      {accounts.map(a => <AccountUsage key={a.id} account={a} hue={hueFor(accounts, a.id)} muse={museNameOf(a.id)} />)}
    </section>
  );
}
