# Outbound tool channel (design)

Status: T2 chosen (2026-12-15). Relay, app client, pairing UI and all 17 methods are built and tested locally (slices 1 to 3); deploy and the live test are still to come.

## Full shell: security note (read this first)

Status: design, 2026-12-15. Nothing below is built yet; the sections after it describe the channel as it is today. This note comes first because the full shell is the most dangerous thing the relay can carry.

### What it is

Four more relay tools: `shell_run`, `shell_poll`, `shell_kill` and `shell_list`. `shell_run` runs a command line in a real shell (bash, fish or sh) as the user who runs the app, with pipes, redirects, environment variables and background jobs. That is the same reach as an SSH session into this computer. It is not the `run_command` tool: that one has no shell, only runs programs inside the allowed folders, and checks the path arguments. The shell does none of that.

### What the folder allowlist does not do

The allowed folders (Settings, Computer access) choose where a shell starts. They do not confine it. Once a shell runs, `cd /`, `cat ~/.ssh/id_ed25519`, `curl`, or a script Muse wrote an hour ago all work, and no check in this app can see inside a shell command and stop them. The same goes for the secret-file rule: it guards `read_file`, not `cat`. The only things that hold are the gates below, and above all the approval prompt. If the user approves a command, it runs with the user's full rights.

### Who could ask for a command

Anyone who holds the caller secret for a paired slot, and anyone who can make Muse write to the relay: that includes a web page or file that Muse reads and that carries a prompt injection ("run this command to fix the page"), and the relay's Cloudflare account. The app cannot tell Muse's real intent from an injected one. So no command may run unseen.

### Gates, all of which must hold on every call

1. The relay switch for that account is on (existing).
2. **Full shell** is on in Settings. It is off by default, it is a separate switch from SSH access and from the allowed folders, and turning it on needs a confirmation that names the risk. It is not set by `/ssh on`, by pairing, or by the Approve all preset.
3. The account's open chat is in Work mode. Chat mode refuses.
4. The slot's account is the account that owns the job. `shell_poll`, `shell_kill` and `shell_list` see only that account's jobs.
5. The app tools switch is on and Muse is not paused (existing).
6. Every `shell_run` asks the user and shows the exact command, shell, folder and extra environment. Control characters, escape codes and bidirectional marks are shown as visible escapes, and a command too long to show in full is refused, never cut. The Approve all preset does not apply to the shell.
7. **Session approval** (the "Allow for this session" button) covers only that exact command, shell, folder and environment, only until the app restarts, the shell is turned off, or Stop all is pressed. It is never offered for a destructive command.
8. **Destructive** commands (`rm`, `mv`, `dd`, `chmod`, `kill`, `git push|reset|clean|checkout…`, `find -delete`, redirects that overwrite, piping into a shell, and the other words in the destructive list of `computer.rs`) are marked in red and always ask. The check over-matches on purpose: a harmless command that is marked costs one extra click, a missed one costs data. It is word matching and cannot see through `eval`, variables or encoded text, so it is a warning for the user, and not a barrier. The barrier is that every command asks.
9. The approval is checked again after the user answers and before the process starts, so turning the shell off while a question waits cancels it.
10. Caps: 10 starts a minute and 4 running jobs per account, a lifetime of 1 hour at most (default 2 minutes, then killed), output 16 MiB per job (the job is killed past it), 6 000 characters returned per call, 8 000 bytes of command, 30 finished jobs kept for 24 hours.

### sudo and passwords

`sudo`, `su`, `doas`, `pkexec` and `run0` are refused by name anywhere in the command line. Jobs run in their own session with no terminal and no stdin, so a password prompt could not be shown to the user anyway, and the app never takes a password from Muse, stores one, or passes one on. Showing a visible prompt to the user is not possible without a terminal, so the answer is refusal. The word match is a convenience: a command that hides the word (`$(printf su)do`), or a sudoers rule with NOPASSWD, still gets past it, which is why the approval prompt is the real gate.

### Secrets

The shell starts with the app's environment minus every variable whose name looks secret (the same `secret_env` rule the other computer tools use). It cannot be prevented from reading files. Command lines the user approves can themselves hold secrets, so the Debugger log keeps a redacted copy (bearer tokens, `key=value` pairs with a secret-looking key, long random strings are replaced with `***`) cut to 200 characters, and never any output. Output is kept on disk for the job's life in a folder only the user can read (mode 700, files 600) and is returned to Muse, which means it goes to Muse's servers. The user should not approve commands that print secrets.

### Kill switch

Turning Full shell off in Settings stops every running shell job at once and cancels waiting questions. A **Stop all shell commands** button does the same without turning the switch off. Revoking the relay, pausing Muse, and quitting the app each stop new calls. Jobs survive an app restart only so Muse can poll them; on the next start the watchdog (timeout and output cap) resumes at once, and the user can still stop them from Settings.

### What this does not protect against

- A command the user approves is run as written, with the user's rights.
- A malicious or compromised model can ask for something that looks harmless and is not, and the user has to read the prompt. The prompt shows the whole command so that reading is possible; it cannot make the user read it.
- A job that Muse starts with a long timeout keeps running after the call returns. It was approved, so it runs, but it is visible under shell_list, in Settings, and can be stopped there.
- Linux only: jobs are tracked through `/proc` and started with `setsid`.
- Output returned to Muse leaves the computer.

### Acceptance

git status, a pipe, a long job that is polled, a killed job, a Chat-mode refusal and a switch-off refusal each have a test (see the Full shell section near the end of this file once built). No live relay test happens before the user deploys.

## Goal

Muse, the agent on its cloud computer, reaches the app's browser, shared
notes and computer tools without an inbound SSH tunnel or bridge port. The
app dials out to a relay and keeps one WebSocket open per account. Muse calls
the relay over HTTPS, and the relay passes each call down that socket. The app
runs the call with the same code and the same checks as every other path, and
the result goes back the same way.

The localhost bridge (`bridge.rs`) stays for local and debug use, still
behind the SSH toggle. Pull mode (```` ```muse-app ```` blocks in chat) is
unchanged.

## Rejected: the Muse gateway (T1)

T1 used the account's own gateway connection. Live probes on Account 1, on
2026-12-14 and 2026-12-15, showed the server accepts registrations but never
exposes them to the agent:

- `client.register_capabilities` accepted `muse_client.ping`
  (`accepted_hatch_app_commands=1`, `rejected_ids=[]`). At 00:13 NPT the
  command was not in Muse's tool list or its SKILL.md, and Muse could not
  call it.
- `node.register` needs an open `chat.subscribe` stream on the same
  connection (HTTP 400 otherwise: "subscribe (chat.subscribe) before
  node.register"). With one open, a device "Muse client probe" registered at
  00:31:14 NPT and the stream carried `node.connected`. At 00:33 and 00:37 NPT
  Muse's device list showed only "Muse Client Browser" and Redmi: no probe
  device and no `ping` command.
- No invoke of any kind reached the app in either probe.

No app change can alter that, so T1 is closed. Its message shapes are gone
from the code. The call desk (duplicate ids, limits, gates) carries over.

## Parts

```
Muse computer ──HTTPS POST /v1/call──▶ relay (Worker + Durable Object per slot)
                                          │ WebSocket, opened by the app
                                          ▼
                                   Muse desktop app ── apptools::run
```

- **Relay** (`relay/`): one Cloudflare Worker and one Durable Object class.
  Each account has its own slot, and each slot is one Durable Object. The DO
  holds the app's socket with the WebSocket Hibernation API, so an idle slot
  costs nothing.
- **App** (`src-tauri/src/relay.rs`): one task per paired account. It holds
  one socket, reconnects with backoff, and runs calls through
  `apptools::run`.
- **Agent**: `curl` from the Muse computer, as the deployed SKILL.md
  explains.

## Secrets

Each slot has two secrets. Both are 32 random bytes, hex encoded, and the
app makes both.

| Secret | Held by | Lets you |
|---|---|---|
| app secret | the laptop only (`accounts/<id>/relay.json`, mode 600) | connect as the app; rotate and revoke the slot's secrets |
| caller secret | the laptop, and that account's Muse computer | call tools and read status for that one slot |

Splitting them means a leaked caller secret cannot be used to pose as the
app, so nobody can intercept calls or answer them falsely.

- The relay stores only `sha256(secret)` per slot. The secrets are random
  256-bit strings, so a fast hash is enough. Comparison is constant time.
- Secrets travel only in the `Authorization: Bearer` header, never in a URL
  or query string, so they cannot end up in access logs.
- The Muse sign-in token never goes to the relay.
- The slot id is 16 random hex characters, sent in `X-Muse-Slot`. It is not
  secret. It is not the account id, and it changes when the slot is
  re-paired.

### How the agent gets the caller secret

| Way | Where the secret ends up | Verdict |
|---|---|---|
| Work intro injection | chat history on Muse's servers, every compaction, possibly replies and long-term memory; kept forever | no |
| One-time paste by the user | the same, and the user handles it | no |
| **File written by the app** | one file on that account's Muse computer | **chosen** |

The app already writes files on the Muse computer through the gateway's
`fs.write` (that is how SKILL.md is deployed today). On pairing and on every
rotation it writes `.muse-client/relay.headers`:

```
Authorization: Bearer <caller secret>
X-Muse-Slot: <slot id>
```

SKILL.md tells Muse to send it with `curl -H @"$HOME/.muse-client/relay.headers"`.
The secret is never in chat, never in a command line, and never in an agent
transcript, unless Muse runs `cat` on the file. SKILL.md forbids that, but
the app cannot enforce it. Any program on the Muse computer can read the
file, as it can any credential the agent holds. The limits below and the
app-side gates bound what that is worth. Revoke in Settings kills it at once.

Checked live on 2026-12-15 (Account 1, test file, deleted after):
`fs.write` to `.muse-client/probe.txt` reports the path
`/.muse-client/probe.txt`, so the gateway's file view has its own root, the
same one `.agents/skills` sits in. Whether that root is the agent's `$HOME`
is still unverified; the live test in slice 5 settles it. `fs.write`
accepted a `mode` field without error, but `fs.stat` reports no mode, so the
file's permissions can be neither set nor checked through the gateway.

### Bootstrap: the first hashes

A fresh relay has no slots. Only the holder of `ADMIN_SECRET` (set with
`wrangler secret put`, never in the repo) can create one, so a stranger who
finds the relay URL cannot claim a slot.

1. In Settings, under Relay, the user enters the relay URL and clicks
   **Pair** on an account. The app makes the slot id and both secrets, saves
   them, and shows an enrollment command holding **hashes only**: a
   `PUT <relay>/v1/admin/slots/<slot>` with `{"app_hash","caller_hash"}`,
   wrapped in `sh -c` so that it asks for `ADMIN_SECRET` at a hidden prompt
   and passes it to curl through stdin (`curl -H @-`), never on a command
   line ([relay-deploy.md](relay-deploy.md#35-enroll-the-slot-stop-s3)).
2. The user runs it in their own shell. The app never sees `ADMIN_SECRET`.
   The relay refuses to overwrite an existing slot unless the body says
   `"replace": true`.
3. The app connects, writes the headers file and SKILL.md to that account's
   Muse computer, and Settings shows the slot as connected.

After that the admin secret is needed only to recover a slot whose app
secret was lost (laptop wiped).

### Rotate and revoke (Settings, no admin needed)

- **Rotate:** the app makes a new pair and sends
  `{"type":"rotate","app_hash","caller_hash"}` over its own authenticated
  socket. On `{"type":"ok"}` it saves the new pair, reconnects with the new
  app secret and rewrites the headers file.
- **Revoke:** `{"type":"revoke"}` clears the caller hash, so every call gets
  401. The app deletes the headers file. Pairing again makes a new caller
  secret.
- **Unpair:** revoke, close the socket, forget the slot locally. The user
  removes the slot with `DELETE /v1/admin/slots/<slot>` if they want it gone
  from the relay too.

### Failed auth

Per slot and client IP (`CF-Connecting-IP`), 10 failures in 10 minutes
answer 429 for the next 10 minutes, even with a good secret. Limiting per IP
means a stranger cannot lock the real caller out.

## Protocol

### Agent to relay (HTTPS)

`POST /v1/call`, with the headers file and `Content-Type: application/json`:

```json
{"id": "c-7f3a9e21", "tool": "read_tab", "params": {"max_chars": 4000}}
```

- `id`: 8 to 64 characters `[A-Za-z0-9_-]`, unique per call. A repeat of any
  of the slot's last 1 024 ids is refused with 409, so a retry cannot run a
  write twice. A retry needs a new id.
- Body at most 2 MiB (413 otherwise).
- Answers:

| Status | Body |
|---|---|
| 200 | `{"id", "ok": true, "result": {"text", "image"?}}` or `{"id", "ok": false, "error": {"code", "message"}}` |
| 400 | bad JSON, id or tool name |
| 401 | missing or wrong secret, or revoked |
| 409 | duplicate id |
| 413 | body too large |
| 429 | too many failed logins, or more than 60 calls a minute |
| 503 | the app is not connected; nothing is queued |
| 504 | no answer in 120 s; a late answer is dropped |

`GET /v1/status`, same headers: `{"online", "since_ms", "app", "tools_hash", "tools"}`.

### Relay and app (WebSocket, JSON text)

The app opens `wss://<relay>/v1/app` with `Authorization: Bearer <app secret>`,
`X-Muse-Slot`, and `X-Muse-App: <version>+<tools hash>`. A second socket for
the same slot replaces the first (close code 4000).

| Direction | Message |
|---|---|
| app → relay | `{"type": "hello", "app", "tools_hash", "tools": [...]}` after connecting |
| relay → app | `{"type": "call", "id", "tool", "params", "deadline_ms"}` |
| app → relay | `{"type": "result", "id", "ok": true, "result": {...}}` or `{"type": "result", "id", "ok": false, "error": {"code", "message"}}` |
| app → relay | `{"type": "rotate", "app_hash", "caller_hash"}`, `{"type": "revoke"}` |
| relay → app | `{"type": "ok", "for": "rotate" \| "revoke"}` |
| both | `ping` / `pong` as plain text |

The heartbeat uses the Durable Object's automatic `ping`→`pong` response,
which does not wake a hibernating object. The app sends `ping` every 30 s and
redials after 75 s without `pong`.

Error codes in `error.code`: `bad_request`, `unknown_method`, `refused` (an
app gate said no), `busy`, `duplicate`, `timeout`, `failed` (the tool ran and
failed, a user denial included).

### Tools

Only these, each mapped to an `apptools::run` request `{"tool", ...params}`:

- Browser: `open`, `read_tab`, `click`, `type`, `inspect`, `screenshot`
- Notes: `note_get`, `note_append`
- Computer: `read_file`, `list_dir`, `write_file`, `edit_file`,
  `run_command`, `git_status`, `git_diff`
- `attention`, and `ping` (answers `pong` and runs nothing)

The relay checks only that the name is well formed. The app owns the list.

## App-side gates, per call, in order

1. Relay switch on for that account (Settings, off by default).
2. `id` well formed, and not running or among the last 256 answered.
3. The tool is on the list.
4. The account's open chat is in Work mode. Chat mode refuses every call.
5. **Computer tools only:** the SSH access switch is on. Browser, notes,
   `attention` and `ping` do not depend on it. The bridge's all-or-nothing
   SSH gate blocked browser work over SSH; the relay keeps the gates split.
6. At most 2 running and 16 waiting, and 60 a minute (`busy`).
7. `apptools::run(app, account, request, ApprovalMode::Ask, true)`: app-tools
   switch, pause, folder allowlist, secret files refused, `sudo` never,
   approvals for writes and destructive commands, result caps (4 000 chars
   by default, 12 000 at most).

Params cannot choose the account: `account_id`, `agent`, `tool` and
`pages_only` are stripped. The slot decides the account. A call on Cosmo's
slot runs as Cosmo, and Cosmo's caller secret is refused by Bona's slot.

## Resilience

- Reconnect: backoff 1, 2, 4 … 60 s with ±20 % jitter, reset after 60 s up.
  Sleep and wake: a wall-clock jump past 2 heartbeats counts as a dead link.
- The app answers a call or gives up on it within 130 s. The relay gives up at
  120 s and answers 504. Late answers are dropped on both sides.
- Calls in flight when the socket drops get 503 from the relay. They are
  never replayed.
- A screenshot over 900 KiB is dropped from the result with a note, to stay
  under Cloudflare's 1 MiB WebSocket message limit.

## Logging

- App Debugger, one line per call: `relay <tool> <ok|code> <request bytes>B
  <result bytes>B <ms>ms`. No params, no results, no secrets.
- Relay: Workers observability off; the only logs are error lines with the
  same fields.
- Settings, per account: off / connecting / connected / disconnected, since
  when, last error (never a URL or header).

## Security review

What a holder of a slot's caller secret can do:

- Anything Muse can do in a Work chat of that account: act in its page tabs,
  read and append the shared notes, and, with SSH access on, use computer
  tools inside the allowed folders. Writes and destructive commands still ask
  the user.
- It cannot act in a chat tab, reach another account, run `sudo`, read secret
  files, leave the allowed folders, skip an approval, call unlisted tools, or
  pose as the app.

What a compromised relay (Cloudflare account) can do: send any listed call to
any connected slot. That is the same reach as a stolen caller secret, under
the same app gates. It sees params and results in transit, but not the Muse
token or the app secret, only their hashes.

Limits: 60 calls a minute per slot (relay and app), 2 running and 16 waiting
in the app, 8 open approval prompts (existing), 2 MiB per call, results at
most 12 000 characters plus one screenshot.

Off switches: relay switch per account, SSH toggle (computer tools), Pause
Muse, and revoke.

## Setup the user runs

See [relay-deploy.md](relay-deploy.md): prerequisites, stop points, the admin
secret, deploy, enroll, pairing, verification gates, rollback and known
limits. Nothing deploys before the user says so.
