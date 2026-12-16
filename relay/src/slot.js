// One account slot: the app's socket, the slot's secret hashes, and the calls
// waiting for an answer. The socket uses the WebSocket Hibernation API, so an
// idle slot sleeps; "ping" is answered with "pong" without waking it.
import {
  CALL_TIMEOUT_MS, FAILURE_WINDOW_MS, HASH_RE, MOST_FAILURES, MOST_PER_MINUTE, REMEMBERED_IDS,
  Refusal, bearer, json, parseCall, parseResult, sameHash, sha256hex,
} from "./core.js";

export class Slot {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    /** id -> {resolve, timer, ws} of calls waiting for the app. */
    this.pending = new Map();
    // shortcut: the per-minute window lives in memory and resets when the slot sleeps; store it if abuse shows up.
    this.recent = [];
    if (globalThis.WebSocketRequestResponsePair) {
      ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
    }
  }

  async fetch(request) {
    const ip = request.headers.get("CF-Connecting-IP") ?? "local";
    const path = new URL(request.url).pathname;
    try {
      if (await this.locked(ip)) return json(429, { error: "too many failed logins; wait 10 minutes" });
      if (path.startsWith("/v1/admin/")) return await this.admin(request, ip);
      const keys = (await this.ctx.storage.get("keys")) ?? null;
      if (path === "/v1/app") {
        await this.check(ip, keys?.app_hash, request);
        if ((request.headers.get("Upgrade") ?? "").toLowerCase() !== "websocket") return json(426, { error: "expected a WebSocket" });
        return this.accept(request.headers.get("X-Muse-App") ?? "");
      }
      // Two caller secrets: caller_hash = full tools; ask_hash = limited,
      // ask_cosmo only (Discord bot). Ask secret can never reach other tools.
      const secretHash = await sha256hex(bearer(request));
      const full = HASH_RE.test(keys?.caller_hash ?? "") && sameHash(secretHash, keys.caller_hash);
      const limited = !full && HASH_RE.test(keys?.ask_hash ?? "") && sameHash(secretHash, keys.ask_hash);
      if (!full && !limited) {
        await this.failed(ip);
        throw new Refusal(401, "wrong or missing secret");
      }
      if (path === "/v1/status") return json(200, this.status());
      if (request.method !== "POST") return json(405, { error: "use POST" });
      return await this.call(request, limited);
    } catch (error) {
      if (error instanceof Refusal) return json(error.status, { error: error.message });
      throw error;
    }
  }

  /** The request's secret matches `hash`, or a failure is counted. */
  async check(ip, hash, request) {
    if (HASH_RE.test(hash ?? "") && sameHash(await sha256hex(bearer(request)), hash)) return;
    await this.failed(ip);
    throw new Refusal(401, "wrong or missing secret");
  }

  async locked(ip) {
    const fail = await this.ctx.storage.get(`fail:${ip}`);
    return Boolean(fail && fail.until > Date.now());
  }

  async failed(ip) {
    const now = Date.now();
    let fail = (await this.ctx.storage.get(`fail:${ip}`)) ?? { n: 0, since: now, until: 0 };
    if (now - fail.since > FAILURE_WINDOW_MS) fail = { n: 0, since: now, until: 0 };
    fail.n += 1;
    if (fail.n >= MOST_FAILURES) fail.until = now + FAILURE_WINDOW_MS;
    await this.ctx.storage.put(`fail:${ip}`, fail);
  }

  async admin(request, ip) {
    const secret = this.env.ADMIN_SECRET ?? "";
    if (!secret) return json(503, { error: "ADMIN_SECRET is not set on this relay" });
    if (!sameHash(await sha256hex(bearer(request)), await sha256hex(secret))) {
      await this.failed(ip);
      return json(401, { error: "wrong or missing admin secret" });
    }
    if (request.method === "DELETE") {
      this.closeApp(4001, "slot removed");
      await this.ctx.storage.deleteAll();
      return json(200, { removed: true });
    }
    if (request.method !== "PUT") return json(405, { error: "use PUT or DELETE" });
    let body;
    try {
      body = JSON.parse(await request.text());
    } catch {
      return json(400, { error: "body must be JSON" });
    }
    if (!HASH_RE.test(body?.app_hash ?? "") || !HASH_RE.test(body?.caller_hash ?? "")) {
      return json(400, { error: "app_hash and caller_hash must be 64 hex characters" });
    }
    if ((await this.ctx.storage.get("keys")) && body.replace !== true) {
      return json(409, { error: "the slot is already enrolled; send \"replace\": true to replace it" });
    }
    await this.ctx.storage.put("keys", { app_hash: body.app_hash, caller_hash: body.caller_hash, ask_hash: HASH_RE.test(body?.ask_hash ?? "") ? body.ask_hash : null });
    this.closeApp(4002, "slot re-enrolled");
    return json(200, { enrolled: true });
  }

  /** Accept the app's socket; a newer one replaces an older one. */
  accept(app) {
    this.closeApp(4000, "replaced");
    const [client, server] = this.newPair();
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment({ since_ms: Date.now(), app: app.slice(0, 80), tools_hash: "", tools: [] });
    return this.upgraded(client);
  }

  newPair() {
    return Object.values(new WebSocketPair());
  }

  upgraded(client) {
    return new Response(null, { status: 101, webSocket: client });
  }

  socket() {
    return this.ctx.getWebSockets()[0] ?? null;
  }

  closeApp(code, reason) {
    for (const ws of this.ctx.getWebSockets()) {
      try {
        ws.close(code, reason);
      } catch {}
    }
    this.dropPending();
  }

  status() {
    const ws = this.socket();
    const meta = ws?.deserializeAttachment() ?? {};
    return { online: Boolean(ws), since_ms: meta.since_ms ?? null, app: meta.app ?? null, tools_hash: meta.tools_hash ?? null, tools: meta.tools ?? [] };
  }

  async call(request, limited = false) {
    const now = Date.now();
    this.recent = this.recent.filter((at) => now - at < 60_000);
    if (this.recent.length >= MOST_PER_MINUTE) return json(429, { error: `more than ${MOST_PER_MINUTE} calls a minute` });
    const length = Number(request.headers.get("Content-Length") ?? 0);
    if (length > 2 * 1024 * 1024) throw new Refusal(413, "body is too large");
    const { id, tool, params } = parseCall(await request.text());
    if (limited && tool !== "ask_cosmo") return json(403, { error: "this secret may call ask_cosmo only" });
    const seen = (await this.ctx.storage.get("seen")) ?? [];
    if (this.pending.has(id) || seen.includes(id)) return json(409, { error: "this id was already used; send a new id" });
    const ws = this.socket();
    if (!ws) return json(503, { error: "the Muse app is not connected" });
    seen.push(id);
    await this.ctx.storage.put("seen", seen.slice(-REMEMBERED_IDS));
    this.recent.push(now);
    const timeout = Number(this.env.CALL_TIMEOUT_MS ?? CALL_TIMEOUT_MS);
    const answer = await new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        resolve({ status: 504, body: { error: `no answer from the app in ${Math.round(timeout / 1000)} s` } });
      }, timeout);
      this.pending.set(id, { resolve, timer, ws });
      try {
        ws.send(JSON.stringify({ type: "call", id, tool, params, deadline_ms: now + timeout }));
      } catch {
        clearTimeout(timer);
        this.pending.delete(id);
        resolve({ status: 503, body: { error: "the Muse app is not connected" } });
      }
    });
    return json(answer.status, answer.body);
  }

  /** Calls sent on `ws` (or on any socket) end: the app went away. */
  dropPending(ws) {
    for (const [id, waiting] of this.pending) {
      if (ws && waiting.ws !== ws) continue;
      clearTimeout(waiting.timer);
      this.pending.delete(id);
      waiting.resolve({ status: 503, body: { error: "the Muse app disconnected" } });
    }
  }

  async webSocketMessage(ws, message) {
    if (typeof message !== "string") return;
    let data;
    try {
      data = JSON.parse(message);
    } catch {
      return;
    }
    if (data?.type === "hello") {
      const meta = ws.deserializeAttachment() ?? {};
      const tools = Array.isArray(data.tools) ? data.tools.filter((t) => typeof t === "string").slice(0, 64) : [];
      ws.serializeAttachment({ ...meta, tools_hash: String(data.tools_hash ?? "").slice(0, 64), tools });
      return;
    }
    if (data?.type === "ask_enroll") {
      if (!HASH_RE.test(data.ask_hash ?? "")) return;
      const keys = (await this.ctx.storage.get("keys")) ?? {};
      await this.ctx.storage.put("keys", { ...keys, ask_hash: data.ask_hash });
      return;
    }
    if (data?.type === "rotate") {
      if (!HASH_RE.test(data.app_hash ?? "") || !HASH_RE.test(data.caller_hash ?? "")) return;
      const keys = (await this.ctx.storage.get("keys")) ?? {};
      await this.ctx.storage.put("keys", { app_hash: data.app_hash, caller_hash: data.caller_hash, ask_hash: HASH_RE.test(data.ask_hash ?? "") ? data.ask_hash : (keys.ask_hash ?? null) });
      ws.send(JSON.stringify({ type: "ok", for: "rotate" }));
      return;
    }
    if (data?.type === "revoke") {
      const keys = (await this.ctx.storage.get("keys")) ?? {};
      await this.ctx.storage.put("keys", { ...keys, caller_hash: null });
      ws.send(JSON.stringify({ type: "ok", for: "revoke" }));
      return;
    }
    const result = parseResult(data);
    const waiting = result && this.pending.get(result.id);
    // A late or unknown answer is dropped.
    if (!waiting) return;
    clearTimeout(waiting.timer);
    this.pending.delete(result.id);
    waiting.resolve({ status: 200, body: result });
  }

  webSocketClose(ws) {
    this.dropPending(ws);
  }

  webSocketError(ws) {
    this.dropPending(ws);
  }
}
