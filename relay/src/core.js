// Checks shared by the Worker and the slot: names, secrets, call bodies.
// No secret is ever logged; secrets are compared as SHA-256 hashes.

export const SLOT_RE = /^[0-9a-f]{16}$/;
export const HASH_RE = /^[0-9a-f]{64}$/;
export const ID_RE = /^[A-Za-z0-9_-]{8,64}$/;
export const TOOL_RE = /^[a-z_]{1,40}$/;

export const MOST_BODY = 2 * 1024 * 1024;
export const CALL_TIMEOUT_MS = 120_000;
export const MOST_PER_MINUTE = 60;
export const REMEMBERED_IDS = 1024;
export const MOST_FAILURES = 10;
export const FAILURE_WINDOW_MS = 10 * 60_000;

export async function sha256hex(text) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Constant-time comparison of two hex hashes. */
export function sameHash(a, b) {
  if (typeof a !== "string" || typeof b !== "string" || a.length !== b.length || a.length === 0) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

/** The Bearer secret of a request, or "". */
export function bearer(request) {
  const value = request.headers.get("Authorization") ?? "";
  return value.startsWith("Bearer ") ? value.slice(7).trim() : "";
}

export function json(status, body) {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

export class Refusal extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

/** A call body: {id, tool, params}. Throws a Refusal. */
export function parseCall(text) {
  if (text.length > MOST_BODY) throw new Refusal(413, `body is over ${MOST_BODY} bytes`);
  let body;
  try {
    body = JSON.parse(text);
  } catch {
    throw new Refusal(400, "body must be JSON");
  }
  if (body === null || typeof body !== "object" || Array.isArray(body)) throw new Refusal(400, "body must be a JSON object");
  const { id, tool } = body;
  const params = body.params ?? {};
  if (typeof id !== "string" || !ID_RE.test(id)) throw new Refusal(400, "id must be 8 to 64 characters of A-Z a-z 0-9 _ -");
  if (typeof tool !== "string" || !TOOL_RE.test(tool)) throw new Refusal(400, "tool must be a tool name");
  if (params === null || typeof params !== "object" || Array.isArray(params)) throw new Refusal(400, "params must be a JSON object");
  return { id, tool, params };
}

/** A result message from the app, or null if it is not one. */
export function parseResult(message) {
  if (message === null || typeof message !== "object" || message.type !== "result" || typeof message.id !== "string") return null;
  if (message.ok === true && message.result && typeof message.result === "object") {
    return { id: message.id, ok: true, result: message.result };
  }
  const error = message.error;
  if (message.ok === false && error && typeof error.code === "string" && typeof error.message === "string") {
    return { id: message.id, ok: false, error: { code: error.code, message: error.message } };
  }
  return null;
}
