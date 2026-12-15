// The last result of each data source, so a widget that mounts again (a chat
// switched back to, a message redrawn) shows something at once, marked as
// cached until fresh data arrives.
import type { DataResult } from "../core/types";

const results = new Map<string, DataResult>();
const MOST = 80;

export function last(key: string): DataResult | undefined {
  return results.get(key);
}

export function keep(key: string, result: DataResult) {
  if (result.state === "loading") return;
  results.delete(key);
  results.set(key, result);
  if (results.size > MOST) results.delete(results.keys().next().value as string);
}

export function dropAccount(account: string) {
  for (const key of results.keys()) if (key.includes(`|${account}|`)) results.delete(key);
}
