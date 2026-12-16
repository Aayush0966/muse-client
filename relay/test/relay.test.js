// Relay unit tests with a mock Durable Object runtime and a mock app socket.
import assert from "node:assert/strict";
import test from "node:test";

import worker, { Slot } from "../src/index.js";
import { sha256hex } from "../src/core.js";

const ADMIN = "a".repeat(64);
const BASE = "https://relay.test";

class FakeSocket {
  constructor() {
    this.sent = [];
    this.closed = null;
    this.meta = null;
  }
  send(text) {
    if (this.closed) throw new Error("closed");
    this.sent.push(JSON.parse(text));
  }
  close(code, reason) {
    this.closed = { code, reason };
  }
  serializeAttachment(value) {
    this.meta = structuredClone(value);
  }
  deserializeAttachment() {
    return this.meta;
  }
}

/** A relay with fake Durable Object storage and sockets. */
function relay(env = {}) {
  const slots = new Map();
  const namespace = {
    idFromName: (name) => name,
    get(name) {
      if (!slots.has(name)) {
        const store = new Map();
        const sockets = [];
        const ctx = {
          storage: {
            get: async (k) => structuredClone(store.get(k)),
            put: async (k, v) => void store.set(k, structuredClone(v)),
            deleteAll: async () => store.clear(),
          },
          acceptWebSocket: (ws) => sockets.push(ws),
          getWebSockets: () => sockets.filter((ws) => !ws.closed),
          setWebSocketAutoResponse() {},
        };
        const slot = new Slot(ctx, fullEnv);
        slot.newPair = () => [null, new FakeSocket()];
        slot.upgraded = () => new Response(null, { status: 200 });
        slot.sockets = sockets;
        slots.set(name, slot);
      }
      return slots.get(name);
    },
  };
  const fullEnv = { ADMIN_SECRET: ADMIN, SLOTS: namespace, ...env };
  const send = (path, init = {}) => worker.fetch(new Request(BASE + path, init), fullEnv);
  return { send, slot: (name) => namespace.get(name) };
}

function headers(secret, slot, more = {}) {
  return { Authorization: `Bearer ${secret}`, "X-Muse-Slot": slot, ...more };
}

/** Enroll a slot; returns its secrets. */
async function enroll(r, slot) {
  const app = `app-${slot}-${"x".repeat(40)}`;
  const caller = `caller-${slot}-${"y".repeat(40)}`;
  const body = JSON.stringify({ app_hash: await sha256hex(app), caller_hash: await sha256hex(caller) });
  const res = await r.send(`/v1/admin/slots/${slot}`, { method: "PUT", headers: { Authorization: `Bearer ${ADMIN}` }, body });
  assert.equal(res.status, 200);
  return { app, caller };
}

/** Connect the mock app; returns its socket. */
async function connect(r, slot, app) {
  const res = await r.send("/v1/app", { headers: headers(app, slot, { Upgrade: "websocket", "X-Muse-App": "0.2.4+abc" }) });
  assert.equal(res.status, 200);
  return r.slot(slot).sockets.at(-1);
}

function call(r, slot, secret, body) {
  return r.send("/v1/call", { method: "POST", headers: headers(secret, slot, { "Content-Type": "application/json" }), body: JSON.stringify(body) });
}

/** Wait until the relay has sent `count` messages down `ws`. */
async function sentAt(ws, count) {
  for (let i = 0; i < 1000 && ws.sent.length < count; i++) await new Promise((done) => setImmediate(done));
  assert.ok(ws.sent.length >= count, "the call never reached the app");
}

/** The mock app answers the oldest call on `ws` it has not answered. */
async function answer(r, slot, ws, reply) {
  ws.answered ??= new Set();
  const open = () => ws.sent.find((m) => m.type === "call" && !ws.answered.has(m.id));
  for (let i = 0; i < 1000 && !open(); i++) await new Promise((done) => setImmediate(done));
  const sent = open();
  assert.ok(sent, "the call never reached the app");
  ws.answered.add(sent.id);
  await r.slot(slot).webSocketMessage(ws, JSON.stringify({ type: "result", id: sent.id, ...reply }));
  return sent;
}

const A = "0123456789abcdef";
const B = "fedcba9876543210";

test("enrolling needs the admin secret and does not overwrite", async () => {
  const r = relay();
  const body = JSON.stringify({ app_hash: "1".repeat(64), caller_hash: "2".repeat(64) });
  assert.equal((await r.send(`/v1/admin/slots/${A}`, { method: "PUT", body })).status, 401);
  assert.equal((await r.send(`/v1/admin/slots/${A}`, { method: "PUT", headers: { Authorization: "Bearer nope" }, body })).status, 401);
  await enroll(r, A);
  const again = await r.send(`/v1/admin/slots/${A}`, { method: "PUT", headers: { Authorization: `Bearer ${ADMIN}` }, body });
  assert.equal(again.status, 409);
  const replaced = await r.send(`/v1/admin/slots/${A}`, {
    method: "PUT", headers: { Authorization: `Bearer ${ADMIN}` }, body: JSON.stringify({ ...JSON.parse(body), replace: true }),
  });
  assert.equal(replaced.status, 200);
  assert.equal((await relay({ ADMIN_SECRET: "" }).send(`/v1/admin/slots/${A}`, { method: "PUT", body })).status, 503);
});

test("the app and the caller each need their own secret", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const up = { Upgrade: "websocket" };
  assert.equal((await r.send("/v1/app", { headers: headers(caller, A, up) })).status, 401, "a caller cannot pose as the app");
  assert.equal((await r.send("/v1/app", { headers: headers(app, A) })).status, 426);
  await connect(r, A, app);
  assert.equal((await call(r, A, app, { id: "call-0001", tool: "ping" })).status, 401, "the app secret cannot call");
  assert.equal((await r.send("/v1/status", { headers: headers("", A) })).status, 401);
});

test("ping round trip: call in, result back by id", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  await r.slot(A).webSocketMessage(ws, JSON.stringify({ type: "hello", app: "0.2.4", tools_hash: "abc", tools: ["ping", "read_tab"] }));
  const pending = call(r, A, caller, { id: "call-0001", tool: "ping", params: {} });
  const sent = await answer(r, A, ws, { ok: true, result: { text: "pong" } });
  assert.deepEqual([sent.type, sent.id, sent.tool, sent.params], ["call", "call-0001", "ping", {}]);
  const res = await pending;
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { id: "call-0001", ok: true, result: { text: "pong" } });
  const status = await (await r.send("/v1/status", { headers: headers(caller, A) })).json();
  assert.deepEqual([status.online, status.app, status.tools_hash, status.tools], [true, "0.2.4+abc", "abc", ["ping", "read_tab"]]);
});

test("tool errors come back as ok: false", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const pending = call(r, A, caller, { id: "call-0002", tool: "read_file" });
  await answer(r, A, ws, { ok: false, error: { code: "refused", message: "SSH access is off" } });
  assert.deepEqual(await (await pending).json(), { id: "call-0002", ok: false, error: { code: "refused", message: "SSH access is off" } });
});

test("app offline fails fast with 503 and queues nothing", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  assert.equal((await call(r, A, caller, { id: "call-0003", tool: "ping" })).status, 503);
  const ws = await connect(r, A, app);
  await new Promise((done) => setImmediate(done));
  assert.equal(ws.sent.length, 0, "the offline call was not queued");
  assert.equal((await (await r.send("/v1/status", { headers: headers(caller, A) })).json()).online, true);
});

test("no answer in time gives 504, and a late answer is dropped", async () => {
  const r = relay({ CALL_TIMEOUT_MS: 30 });
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const res = await call(r, A, caller, { id: "call-0004", tool: "ping" });
  assert.equal(res.status, 504);
  await r.slot(A).webSocketMessage(ws, JSON.stringify({ type: "result", id: "call-0004", ok: true, result: { text: "late" } }));
  assert.equal(r.slot(A).pending.size, 0);
});

test("the app disconnecting ends its waiting calls with 503", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const pending = call(r, A, caller, { id: "call-0005", tool: "ping" });
  await sentAt(ws, 1);
  ws.close(1006, "gone");
  r.slot(A).webSocketClose(ws);
  assert.equal((await pending).status, 503);
});

test("a new app socket replaces the old one", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const old = await connect(r, A, app);
  const fresh = await connect(r, A, app);
  assert.equal(old.closed.code, 4000);
  const pending = call(r, A, caller, { id: "call-0006", tool: "ping" });
  // The old socket's close event must not end calls on the new one.
  r.slot(A).webSocketClose(old);
  await answer(r, A, fresh, { ok: true, result: { text: "pong" } });
  assert.equal((await pending).status, 200);
});

test("ids are single use, even after the call finished", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const first = call(r, A, caller, { id: "call-0007", tool: "write_file" });
  assert.equal((await call(r, A, caller, { id: "call-0007", tool: "write_file" })).status, 409, "in flight");
  await answer(r, A, ws, { ok: true, result: { text: "written" } });
  assert.equal((await first).status, 200);
  assert.equal((await call(r, A, caller, { id: "call-0007", tool: "write_file" })).status, 409, "after it finished");
  assert.equal(ws.sent.length, 1, "the write went down once");
});

test("one account's caller secret cannot call another slot", async () => {
  const r = relay();
  const a = await enroll(r, A);
  const b = await enroll(r, B);
  await connect(r, B, b.app);
  assert.equal((await call(r, B, a.caller, { id: "call-0008", tool: "ping" })).status, 401);
  assert.equal((await r.send("/v1/app", { headers: headers(a.app, B, { Upgrade: "websocket" }) })).status, 401);
  assert.equal(r.slot(B).sockets.at(-1).sent.length, 0);
});

test("repeated failed logins lock that address out, not others", async () => {
  const r = relay();
  const { caller } = await enroll(r, A);
  const from = (ip, secret) => r.send("/v1/status", { headers: headers(secret, A, { "CF-Connecting-IP": ip }) });
  for (let i = 0; i < 10; i++) assert.equal((await from("203.0.113.9", "guess")).status, 401);
  assert.equal((await from("203.0.113.9", caller)).status, 429, "locked even with the right secret");
  assert.equal((await from("198.51.100.4", caller)).status, 200, "another address is not locked");
});

test("rotate and revoke over the app's socket", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const fresh = "new-caller-" + "z".repeat(40);
  await r.slot(A).webSocketMessage(ws, JSON.stringify({ type: "rotate", app_hash: await sha256hex(app), caller_hash: await sha256hex(fresh) }));
  assert.deepEqual(ws.sent.at(-1), { type: "ok", for: "rotate" });
  assert.equal((await r.send("/v1/status", { headers: headers(caller, A) })).status, 401, "old caller secret");
  assert.equal((await r.send("/v1/status", { headers: headers(fresh, A) })).status, 200, "new caller secret");
  await r.slot(A).webSocketMessage(ws, JSON.stringify({ type: "revoke" }));
  assert.deepEqual(ws.sent.at(-1), { type: "ok", for: "revoke" });
  assert.equal((await r.send("/v1/status", { headers: headers(fresh, A) })).status, 401, "revoked");
});

test("bad calls are refused before they reach the app", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  for (const body of [{ id: "short", tool: "ping" }, { id: "call-0009", tool: "Read Tab" }, { id: "call-0009", tool: "ping", params: [1] }]) {
    assert.equal((await call(r, A, caller, body)).status, 400, JSON.stringify(body));
  }
  const big = await call(r, A, caller, { id: "call-0010", tool: "write_file", params: { text: "x".repeat(2 * 1024 * 1024) } });
  assert.equal(big.status, 413);
  assert.equal(ws.sent.length, 0);
});

test("the Worker routes by slot and nothing else", async () => {
  const r = relay();
  assert.equal((await r.send("/v1/call", { method: "POST", headers: { "X-Muse-Slot": "../other" } })).status, 400);
  assert.equal((await r.send("/v1/call", { method: "POST" })).status, 400);
  assert.equal((await r.send("/v1/admin/slots/NOTHEX")).status, 400);
  assert.equal((await r.send("/")).status, 404);
  assert.equal((await r.send("/v1/call?secret=x")).status, 400);
});

test("limited ask secret reaches ask_cosmo only", async () => {
  const r = relay();
  const { app, caller } = await enroll(r, A);
  const ws = await connect(r, A, app);
  const ask = `ask-${"z".repeat(40)}`;
  await r.slot(A).webSocketMessage(ws, JSON.stringify({ type: "ask_enroll", ask_hash: await sha256hex(ask) }));
  // Other tools refused before reaching the app.
  const refused = await call(r, A, ask, { id: "ask-test-001", tool: "shell_run", params: { command: "id" } });
  assert.equal(refused.status, 403);
  assert.equal(ws.sent.filter((m) => m.type === "call").length, 0);
  // ask_cosmo goes through.
  const pending = call(r, A, ask, { id: "ask-test-002", tool: "ask_cosmo", params: { text: "hey" } });
  const sent = await answer(r, A, ws, { ok: true, result: { text: "hey boss" } });
  assert.equal(sent.tool, "ask_cosmo");
  const res = await pending;
  assert.equal(res.status, 200);
  assert.equal((await res.json()).result.text, "hey boss");
  // Full caller still works for everything.
  assert.equal((await r.send("/v1/status", { headers: headers(caller, A) })).status, 200);
});
