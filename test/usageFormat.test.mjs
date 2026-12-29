import assert from "node:assert/strict";
import test from "node:test";
import {
  WEEKLY_TOKENS_ESTIMATE,
  buildDailyBars,
  formatPercent,
  formatRelativeAge,
  formatTokenBudget,
  formatTokens,
  tokensFromPercent,
} from "../src/usageFormat.ts";

test("formatPercent never uses pp and formats small values cleanly", () => {
  assert.equal(formatPercent(0), "0%");
  assert.equal(formatPercent(-3), "0%");
  assert.equal(formatPercent(0.004), "<0.01%");
  assert.equal(formatPercent(8.5), "8.5%");
  assert.equal(formatPercent(12.345), "12.35%");
  assert.equal(formatPercent(140), "140%");
  assert.ok(!formatPercent(5).includes("pp"));
});

test("token estimates use 500M/week budget by default", () => {
  assert.equal(WEEKLY_TOKENS_ESTIMATE, 500_000_000);
  assert.equal(tokensFromPercent(12), 60_000_000);
  assert.equal(formatTokens(60_000_000), "60M");
  assert.equal(formatTokens(42_500_000), "42.5M");
  assert.equal(formatTokens(500_000_000), "500M");
  assert.equal(formatTokens(1_250_000_000), "1.25B");
  assert.equal(formatTokens(500_000), "500K");
  assert.equal(formatTokens(42), "42");
  assert.equal(formatTokenBudget(12), "~60M / 500M tokens · ~440M left");
});

test("formatRelativeAge formats elapsed times", () => {
  const now = 1_000_000;
  assert.equal(formatRelativeAge(now - 5_000, now), "just now");
  assert.equal(formatRelativeAge(now - 2 * 60_000, now), "2m ago");
  assert.equal(formatRelativeAge(now - 3 * 3600_000, now), "3h ago");
  assert.equal(formatRelativeAge(now - 2 * 86_400_000, now), "2d ago");
});

test("buildDailyBars returns chronological recent bars with ratios", () => {
  const bars = buildDailyBars(
    {
      "2026-12-03": 10,
      "2026-12-01": 2,
      "2026-12-02": 5,
    },
    2,
  );
  assert.deepEqual(bars, [
    { date: "2026-12-02", percent: 5, ratio: 0.5 },
    { date: "2026-12-03", percent: 10, ratio: 1 },
  ]);
});
