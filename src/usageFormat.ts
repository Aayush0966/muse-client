export const WEEKLY_TOKENS_ESTIMATE = 500_000_000;

const percentNumber = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });
const tokenNumber = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
const billionNumber = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });

/** Format a usage percentage without "pp". */
export function formatPercent(n: number): string {
  const safe = Number.isFinite(n) ? Math.max(0, n) : 0;
  if (safe > 0 && safe < 0.01) return "<0.01%";
  return `${percentNumber.format(safe)}%`;
}

/** Estimate tokens from a percentage of the weekly token allowance. */
export function tokensFromPercent(percent: number, weeklyTokens = WEEKLY_TOKENS_ESTIMATE): number {
  const safe = Number.isFinite(percent) ? Math.max(0, percent) : 0;
  return (safe / 100) * weeklyTokens;
}

/** Compact human-readable token count (e.g. 500M, 42.5M, 1.25B). */
export function formatTokens(tokens: number): string {
  const safe = Number.isFinite(tokens) ? Math.max(0, tokens) : 0;
  if (safe >= 1_000_000_000) return `${billionNumber.format(safe / 1_000_000_000)}B`;
  if (safe >= 1_000_000) return `${tokenNumber.format(safe / 1_000_000)}M`;
  if (safe >= 1_000) return `${tokenNumber.format(safe / 1_000)}K`;
  return String(Math.round(safe));
}

export function formatTokenBudget(percent: number, weeklyTokens = WEEKLY_TOKENS_ESTIMATE): string {
  const used = formatTokens(tokensFromPercent(percent, weeklyTokens));
  const total = formatTokens(weeklyTokens);
  const left = formatTokens(tokensFromPercent(Math.max(0, 100 - percent), weeklyTokens));
  return `~${used} / ${total} tokens · ~${left} left`;
}

export function formatRelativeAge(at: number, now = Date.now()): string {
  const seconds = Math.max(0, Math.floor((now - at) / 1000));
  if (seconds < 45) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ago`;
}

export type DailyBar = {
  date: string;
  percent: number;
  ratio: number;
};

/** Returns up to `maxBars` most recent days in chronological order for a mini chart. */
export function buildDailyBars(daily: Record<string, number>, maxBars = 14): DailyBar[] {
  const entries = Object.entries(daily)
    .sort(([a], [b]) => a.localeCompare(b))
    .slice(-maxBars);
  const max = Math.max(0, ...entries.map(([, value]) => value));
  return entries.map(([date, value]) => ({
    date,
    percent: Math.max(0, value),
    ratio: max > 0 ? Math.max(0, value) / max : 0,
  }));
}
