// The muse-client relay (docs/outbound-channel.md). The Worker only routes:
// every request goes to the Durable Object of its slot, which checks the
// secret, so one slot's secrets can never reach another slot.
import { SLOT_RE, json } from "./core.js";

export { Slot } from "./slot.js";

const ROUTES = new Set(["/v1/app", "/v1/call", "/v1/status"]);

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    const admin = path.match(/^\/v1\/admin\/slots\/([^/]+)$/);
    if (!admin && !ROUTES.has(path)) return json(404, { error: "not found" });
    const slot = admin ? admin[1] : request.headers.get("X-Muse-Slot") ?? "";
    if (!SLOT_RE.test(slot)) return json(400, { error: "the slot must be 16 hex characters" });
    return env.SLOTS.get(env.SLOTS.idFromName(slot)).fetch(request);
  },
};
