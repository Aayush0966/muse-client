// Local end-to-end check against `wrangler dev`: enroll a throwaway slot, connect a
// mock app, call ping through the relay, check status, heartbeat and offline 503,
// then remove the slot. Usage: RELAY=http://127.0.0.1:8787 ADMIN_SECRET=... node scripts/e2e.mjs
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { sha256hex } from "../src/core.js";

const relay = process.env.RELAY ?? "http://127.0.0.1:8787";
const admin = process.env.ADMIN_SECRET ?? "";
assert.ok(admin, "set ADMIN_SECRET");
const hex = (n) => randomBytes(n).toString("hex");
const slot = hex(8);
const app = hex(32);
const caller = hex(32);
const as = (secret) => ({ Authorization: `Bearer ${secret}`, "X-Muse-Slot": slot });

const enrolled = await fetch(`${relay}/v1/admin/slots/${slot}`, {
  method: "PUT",
  headers: { Authorization: `Bearer ${admin}` },
  body: JSON.stringify({ app_hash: await sha256hex(app), caller_hash: await sha256hex(caller) }),
});
assert.equal(enrolled.status, 200, "enroll");

const ws = new WebSocket(relay.replace(/^http/, "ws") + "/v1/app", { headers: { ...as(app), "X-Muse-App": "e2e+mock" } });
const texts = [];
ws.onmessage = ({ data }) => {
  if (data === "pong") return texts.push(data);
  const call = JSON.parse(data);
  if (call.type === "call") {
    ws.send(JSON.stringify({ type: "result", id: call.id, ok: true, result: { text: call.tool === "ping" ? "pong" : "unexpected" } }));
  }
};
await new Promise((ok, fail) => { ws.onopen = ok; ws.onerror = () => fail(new Error("app socket refused")); });
ws.send(JSON.stringify({ type: "hello", app: "e2e", tools_hash: "mock", tools: ["ping"] }));

const started = performance.now();
const res = await fetch(`${relay}/v1/call`, {
  method: "POST",
  headers: { ...as(caller), "Content-Type": "application/json" },
  body: JSON.stringify({ id: `e2e-${hex(6)}`, tool: "ping", params: {} }),
});
const ms = Math.round(performance.now() - started);
const body = await res.json();
assert.equal(res.status, 200, "call");
assert.equal(body.result.text, "pong");
console.log(`ping through relay: ${res.status} in ${ms} ms`);

const status = await (await fetch(`${relay}/v1/status`, { headers: as(caller) })).json();
assert.equal(status.online, true);
assert.deepEqual(status.tools, ["ping"]);
console.log("status: online, tools listed");

ws.send("ping");
for (let i = 0; i < 50 && !texts.length; i++) await new Promise((r) => setTimeout(r, 20));
assert.deepEqual(texts, ["pong"], "heartbeat auto-response");
console.log("heartbeat: pong");

ws.close();
await new Promise((r) => setTimeout(r, 300));
const offline = await fetch(`${relay}/v1/call`, {
  method: "POST",
  headers: { ...as(caller), "Content-Type": "application/json" },
  body: JSON.stringify({ id: `e2e-${hex(6)}`, tool: "ping" }),
});
assert.equal(offline.status, 503, "offline");
console.log("offline: 503");

const removed = await fetch(`${relay}/v1/admin/slots/${slot}`, { method: "DELETE", headers: { Authorization: `Bearer ${admin}` } });
assert.equal(removed.status, 200, "remove slot");
console.log("e2e ok");
