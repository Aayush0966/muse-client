import test from "node:test";
import assert from "node:assert/strict";
import { actionOf, browserFocus, orderedPages, locationOf, tabLabel } from "../src/chat/browserActivity.ts";

const page = (n, opts = {}) => ({
  tab_id: "page-" + n, url: "https://www.example.com/report?token=private#section",
  browser_steps: [[n, "Clicked “Continue”"]], muses: [{ action: "Clicking" }], working: true, ...opts,
});

test("a running action outranks lingering activity, then the newest tab wins", () => {
  const active = page(3, { acting: true });
  const recent = page(4);
  const tabs = orderedPages([active, recent, page(1)]);
  assert.equal(browserFocus(tabs), active);
  assert.equal(actionOf(active), "Clicking");
  active.acting = false;
  assert.equal(browserFocus(tabs), recent);
  assert.equal(actionOf(recent), "Clicked “Continue”");
});

test("an intervening takeover keeps a stale action from winning", () => {
  const taken = page(5, { takeover: true, shown: true });
  const waiting = page(2, { attention: "Sign in" });
  assert.equal(browserFocus(orderedPages([taken, waiting])), waiting);
  assert.equal(actionOf(taken), "You have control");
  assert.equal(browserFocus([taken]), taken);
  assert.equal(browserFocus([]), undefined);
});

test("same-site tabs keep distinct names, URL parameters stay out of the strip", () => {
  assert.equal(locationOf(page(1)), "example.com/report");
  assert.equal(tabLabel(page(1)), "Tab 1");
  assert.equal(tabLabel(page(2)), "Tab 2");
  const blank = page(3, { url: "", by_muse: true, muses: [], working: false });
  assert.equal(orderedPages([blank]).length, 1);
  assert.equal(locationOf(blank), "New tab");
  assert.equal(browserFocus([blank]), undefined);
});
