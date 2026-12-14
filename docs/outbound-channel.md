# Outbound tool channel (design, draft)

Status: draft for review. Slice B is on hold until the open questions
under [Not verified](#not-verified-blocking-slice-b) are answered.

## Goal

Muse (the agent on its cloud computer) reaches the app's browser, shared notes
and computer tools without an inbound SSH tunnel to the laptop. The app dials
out and keeps the connection open. Muse sends tool calls down it, and the app
answers on the same connection.

Today there are two paths:

| Path | Direction | Latency | Notes |
|---|---|---|---|
| Bridge (`bridge.rs`, `127.0.0.1:8899`) | inbound, over an SSH tunnel to the laptop | per call | Token auth, SSH toggle, Work mode gate. |
| Pull mode (`gateway/apptools.rs`) | outbound: the app reads ```` ```muse-app ```` blocks from chat history over its gateway connection | one chat turn per batch of calls | Already outbound and already authenticated, but every call costs a chat turn and history space. |

The outbound channel replaces the bridge as the primary path. The bridge stays
for local and debug use, still behind the SSH toggle. Pull mode is unchanged.

## What exists to build on

- **Gateway connection** (`gateway/conn.rs`): one WebSocket per signed-in
  account to `wss://hatch.metaaivm.com/v1/noise`, Noise_XX over TLS, carrying
  HTTP-like requests to services on the Muse computer. It already pings every
  25 s, declares the link dead after 80 s and is rebuilt by the account
  watcher in `gateway/service.rs`. It supports subscription streams
  (`chat.subscribe` is used today).
- **One tool runner** (`gateway/apptools.rs::run`): checks the app-tools
  switch and pause, routes computer tools to `computer::run` and browser and
  note tools to `bridge::app_call`, applies result caps (4 000 chars by
  default, 12 000 at most) and lifts screenshots out as images. The channel
  calls this function and nothing else, so no tool logic is duplicated.
- **Permissions**: `computer.rs` (folder allowlist, secret files refused,
  `sudo` and friends never run, destructive commands ask first, 10 MiB read
  and 1 MiB write caps), `approvals.rs` (120 s prompt timeout, 8 pending at
  most).
- **Debugger** (`debug.rs`): in-memory action and error logs, every line
  redacted.

## Transport

Decision (2026-12-14): the existing per-account gateway connection (T1). No
relay.

### Verified from the official Muse web client

Read from the web client's own JavaScript in the app's WebKit cache (read
only, nothing copied). The repo's `routes.json` already maps each method to
an HTTP-over-Noise path.

- **Register client commands:** `client.register_capabilities`, body
  `{client_id, platform, display_name, version, capabilities:
  {data_sources: {}, device_commands: {}, hatch_app_commands: {<id>: spec},
  rendering: {...}}}`. A command spec is `{description, required, optional,
  permissions: [], datatype, timeout_ms}`. The reply carries
  `accepted_hatch_app_commands` (a count), `rejected_ids` and
  `capabilities`. The web client registers on every new connection and
  retries once.
- **Invoke, server to client:** an event named `client.invoke` with payload
  `{invoke_id, command_id, params_json}`; `params_json` is a JSON string.
  The web client routes it by `command_id` to the handler registered for it
  and ignores an invoke without `invoke_id`.
- **Result, client to server:** `client.invoke.result` with
  `{invoke_id, ok: true, payload_json}` or
  `{invoke_id, ok: false, error: {code, message}}`.
- **Register as a device:** `node.register` with
  `{node_id, display_name, platform, commands_v2: {<name>: {description}}}`.
  The web client registers itself with one command, `ping`, and shows nodes
  under Settings, Devices.

### Not verified (blocking slice B)

1. **Delivery on our connection.** The web client receives `client.invoke`
   as a JSON `{type: "event", event, payload}` frame on its main gateway
   channel. `conn.rs` speaks the request/response frame form
   (`ServiceFrame`) and silently drops anything else. Whether the server
   pushes events to a connection like ours, and in which frame form, is
   unknown.
2. **Custom command ids.** Every command id the web client registers is a
   Muse UI command (navigate, voice, pin reminder). `rejected_ids` suggests
   the server checks ids against its own catalog. Whether it accepts ids
   like `muse_client.read_tab`, and whether Muse's agent can then call them
   as tools, is unknown.
3. **Node commands.** `node.register` takes free-form command names, which
   fits our tools better. How node invokes reach the device
   (`nodes.invoke_ack`, `nodes.invoke_result`) is not used anywhere in the
   web client, so their bodies and delivery are unknown.

Only a live probe on a real account can settle these. See
[Probe](#probe-needs-approval).

## Protocol

Only the gateway's own messages, in the shapes the web client uses. The code
is `src-tauri/src/gateway/channel.rs`.

Registration, app to server, on every new connection:
`client.register_capabilities` with one `hatch_app_commands` entry per tool,
id `muse_client.<tool>`, spec `{description, required: {}, optional: {},
permissions: [], datatype: "void", timeout_ms: 130000}`. `version` is
`"<app version>+<tool list hash>"`, so a change in the tool list shows.
The reply's `rejected_ids` (or `accepted_hatch_app_commands` = 0) says which
tools the server would not take.

Call, server to app: the `client.invoke` event,
`{invoke_id, command_id, params_json}`. `params_json` must be empty or a
JSON object, at most 2 MiB. The keys `tool`, `account_id`, `agent` and
`pages_only` are dropped from it: the connection decides the account.

Answer, app to server: `client.invoke.result`,
`{invoke_id, ok: true, payload_json: "{\"text\": ..., \"image\": ...}"}` or
`{invoke_id, ok: false, error: {code, message}}`.

Error codes: `bad_request`, `unknown_method`, `refused` (a gate said no),
`busy` (queue full or rate limit), `duplicate`, `timeout`, `cancelled`,
`failed` (the tool ran and failed, including a user denial).

There is no hello, cancel or ping message of our own: registration is the
handshake, the gateway's ping is the heartbeat, and cancel is local only.

### Methods

Only these, mapped one to one onto `apptools::run` requests
(`{"tool": method, ...params}`):

- Browser: `open`, `read_tab`, `click`, `type`, `inspect`, `screenshot`
- Notes: `note_get`, `note_append`
- Computer: `read_file`, `list_dir`, `write_file`, `edit_file`,
  `run_command`, `git_status`, `git_diff`
- `attention`

Any other command id, including saved plugins, `note_set`, `handoff` and
`ask`, gets `unknown_method`. Adding one is a code change and changes the
tool list hash.

## Gates, per call, in order

1. The channel switch is on (Settings, off by default).
2. `invoke_id` is 1 to 256 printable characters.
3. `invoke_id` is not running and not among the last 256 answered
   (`duplicate`).
4. `command_id` is `muse_client.` plus a listed tool (`unknown_method`).
5. The account's open chat is in Work mode, checked at call time
   (`refused`). Each account has its own connection, so the account is the
   connection's; params cannot change it.
6. Computer tools only: the SSH access switch is on (`refused`, the
   bridge's `SSH_OFF` text).
7. At most 2 running and 16 waiting per account, and 60 a minute (`busy`).
8. Then `apptools::run(app, account, request, ApprovalMode::Ask, true)`,
   which applies the app-tools switch, pause, folder allowlist, secret files,
   `sudo` refusal, approvals and result caps exactly as pull mode and the
   bridge do today.

## Timeouts and cancellation

- Call timeout: 130 s, registered as each command's `timeout_ms` (the
  approval prompt alone may wait 120 s). On timeout the app answers
  `timeout`.
- `apptools::run` blocks and cannot be stopped midway. There is no verified
  cancel message from the server. When the app gives up on a call (timeout,
  sign-out, channel switched off), a waiting call is dropped and a running
  one is answered at once; its late result is discarded. `run_command` keeps
  its own timeout, so nothing runs forever.
- An open approval prompt for a given-up call is closed as denied.

## Reconnect

- Backoff 1, 2, 4 … 60 s with ±20 % jitter. Reset after 60 s connected.
- Heartbeat: ping every 25 s, dead after 80 s with no traffic (the values in
  `conn.rs`).
- Sleep and wake: if wall time jumps past 2 ping intervals between ticks,
  the link is treated as dead and redialled at once.
- Sign-out or account removal closes the link and does not redial.
- Calls in flight when the link drops are dropped. The server must retry
  with a new `invoke_id`; the app never replays results.
- Every new connection registers again, as the web client does.

## Status and logging

- Per account: `off | connecting | connected | disconnected`, since when,
  last error (redacted, never the URL, which may carry a token), calls
  served.
- The sidebar and Settings show the state. The Debugger report adds one line
  per account.
- Every call is logged with `debug::action`:
  `channel <method> <ok|code> <ms>ms`. Params and results are not logged.
- Each step in the chat shows the path that ran it: channel, bridge or chat.

## Auth

- The gateway login per account (`gateway/auth.rs`) is the only credential.
  It is never logged, never in the Debugger and never in errors (`conn.rs`
  already hides socket errors because the URL holds the token).
- The server proves itself by TLS to `hatch.metaaivm.com`. The Noise static
  key of the server is not pinned today.
- Account identity comes from the connection: each account has its own
  connection, so an invoke on it is for that account. Gate 5 still checks
  any `account` field the server sends.

## Security review

What a compromised server or Muse account could do through this
channel:

- Everything Muse can do today in a Work chat: read and act in the app's
  page tabs (which are signed in to the user's sites), read and append the
  shared notes, read files and run allowed commands inside the allowed
  folders. This is the same reach as the bridge with SSH on.
- It could not: act in a chat tab, reach other accounts, run `sudo`, read
  secret files, read or write outside the allowed folders, skip an approval
  for writes or destructive commands, or call tools not on the list.
- It could flood calls. Limits: 2 running, 16 waiting, 60 a minute,
  8 pending approvals (existing), 2 MiB of params, results capped at
  12 000 chars (screenshots excepted).
- It could spam approval prompts. Prompts already cap at 8 and time out at
  120 s; a "deny all from channel" button is a later option.
- It could replay calls. Duplicate ids are refused; a replay with a new id
  is a new call and still goes through every gate and prompt.
- Turning the feature flag off closes the link at once. The SSH toggle off
  stops computer tools at once. Pausing Muse stops everything.
- No new shell: `run_command` keeps its argv-only, allowlist and approval
  rules.

## Probe (needs approval)

One test against the user's real account, from a throwaway build, to settle
the three open points:

1. Register one custom command, `muse_client.ping`, through
   `client.register_capabilities`, and read `rejected_ids`.
2. Log every frame `conn.rs` drops today, by kind and size only, for
   10 minutes, and ask Muse in a Work chat to call the command.
3. If the command is rejected, register a node with one `ping` command,
   read `node.list`, ask Muse to call it, then `node.unpair` it.

The probe leaves no files and logs no payloads. It does show a device under
Settings, Devices while step 3 runs.
