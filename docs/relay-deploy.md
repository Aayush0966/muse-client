# Deploying the relay

How to put the outbound relay ([outbound-channel.md](outbound-channel.md)) live
for one account, check it, and take it down again. Every value in angle
brackets is a placeholder:

| Placeholder | What it is | Where it comes from |
|---|---|---|
| `<relay-url>` | `https://muse-client-relay.<your-subdomain>.workers.dev` | printed by `wrangler deploy` |
| `<slot>` | 16 hex characters | Settings → Relay, after **Pair** |
| `<app-hash>`, `<caller-hash>` | 64 hex characters each, hashes only | the enroll command in Settings |

No real secret belongs in this file, the repository, a chat, a ticket or a
log. That covers `ADMIN_SECRET`, the app secret and the caller secret.

Commands are for fish, the login shell here. Where bash differs, the bash
form follows in a comment.

## 1. Prerequisites and stop points

You need:

- A Cloudflare account. The Workers Free plan is enough: the relay uses
  SQLite-backed Durable Objects.
- Node.js and npm on this laptop.
- This repository at commit `afbaf48` or later.
- A muse-client build that has the relay. Slices 2 and 3 exist only as local
  commits, so the app installed today does not have it. Making and installing
  that build is its own decision.
- `wl-copy` (installed) and a password manager for `ADMIN_SECRET`.

Each stop point below changes something live. Nothing past a stop point runs
until the owner says go for that stop point.

| Stop | Step | What changes |
|---|---|---|
| S0 | Build and install an app with slices 2 and 3 | the app on this laptop |
| S1 | `npx wrangler deploy` (section 3.2) | a public Worker exists at `<relay-url>` |
| S2 | `npx wrangler secret put ADMIN_SECRET` (section 3.3) | the Worker accepts admin calls |
| S3 | the enroll `PUT` (section 3.5) | a slot exists on the relay |
| S4 | the relay switch in Settings (section 3.6) | the app dials out and writes `.muse-client/relay.headers` and SKILL.md on the Muse computer |
| S5 | the first call from Muse (section 4) | Muse drives the app through the relay; this is the slice 5 live test window |

Rollback (section 5.3) also changes live things, so it gets the same go.

## 2. The admin secret

`ADMIN_SECRET` creates and deletes slots. The app never sees it, and it is
needed again only to recover a slot or to roll back.

Make it straight into the clipboard, so it never shows on screen:

```fish
openssl rand -hex 32 | wl-copy
```

Paste it into a password manager entry named "muse-client relay
ADMIN_SECRET". Then clear the clipboard:

```fish
wl-copy --clear
```

Whenever a step below needs it, load it into an unexported shell variable.
Paste it at the hidden prompt:

```fish
read -s -P 'ADMIN_SECRET: ' ADMIN_SECRET
# bash: read -rs -p 'ADMIN_SECRET: ' ADMIN_SECRET; echo
```

When the step is done, drop the variable:

```fish
set -e ADMIN_SECRET
# bash: unset ADMIN_SECRET
```

Rules:

- Never put it on a command line as text, so it stays out of shell history
  and `ps`. The commands below pass it through stdin, using `printf` (a
  shell builtin) and `curl -H @-`.
- Never `echo` it.
- Never write it to a file in the repo. `relay/.dev.vars` is for a local
  throwaway secret only, and it is gitignored.
- Never paste it into a chat, Muse's included.
- The Worker keeps it as an encrypted Cloudflare secret and never logs it.
  Worker observability is off in `wrangler.toml`.

## 3. Deploy, enroll, pair

### 3.1 Prepare (no live change)

```fish
cd ~/work/tools/muse-client/relay
npm ci
npm test                      # 14 pass, 0 fail
npx wrangler login            # browser sign-in; stores a token under ~/.config/.wrangler
npx wrangler whoami           # check it is the right Cloudflare account
```

### 3.2 Deploy the Worker (stop S1)

```fish
npx wrangler deploy
```

It prints `<relay-url>`. With no secret set yet, the admin endpoints answer
503, so nobody can create a slot.

Check that it answers:

```fish
curl -sS -o /dev/null -w '%{http_code}\n' <relay-url>/v1/status      # 400: no slot header
curl -sS -o /dev/null -w '%{http_code}\n' -X PUT <relay-url>/v1/admin/slots/0000000000000000   # 503: no admin secret yet
```

### 3.3 Set the admin secret (stop S2)

```fish
read -s -P 'ADMIN_SECRET: ' ADMIN_SECRET
printf %s "$ADMIN_SECRET" | npx wrangler secret put ADMIN_SECRET
set -e ADMIN_SECRET
```

Check it took effect: a wrong secret must now get 401, not 503.

```fish
printf 'Authorization: Bearer wrong\n' | curl -sS -o /dev/null -w '%{http_code}\n' -X DELETE -H @- <relay-url>/v1/admin/slots/0000000000000000   # 401
```

Ten wrong tries from one address lock that address out of the slot for
10 minutes, so do not repeat this check in a loop.

### 3.4 Pair the account in the app (no live change)

Settings → Relay:

1. Enter `<relay-url>`.
2. Click **Pair** on the one account to test first.

The app makes `<slot>`, the app secret and the caller secret. It saves them in
`~/.config/muse-client/accounts/<id>/relay.json` with mode 600, and shows an
enroll command that holds only `<app-hash>` and `<caller-hash>`. The switch
stays off.

### 3.5 Enroll the slot (stop S3)

In Settings → Relay, click **Copy command** and paste it into your terminal.
It works the same in fish, bash and zsh. Its shape:

```sh
sh -c 'trap "stty echo" EXIT; trap "exit 130" INT TERM; printf "ADMIN_SECRET: " >&2; stty -echo 2>/dev/null; IFS= read -r s; stty echo 2>/dev/null; printf "\n" >&2; printf "Authorization: Bearer %s\n" "$s" | curl -sS -X PUT -H @- -H "Content-Type: application/json" -d "{\"app_hash\":\"<app-hash>\",\"caller_hash\":\"<caller-hash>\"}" -w "\nHTTP %{http_code}\n" <relay-url>/v1/admin/slots/<slot>'
```

It asks `ADMIN_SECRET:` at a hidden prompt. Paste the secret from the
password manager there. How the secret travels:

- `read` holds it in a variable of that one `sh`. The variable is not
  exported, and it is gone when the command ends.
- `printf` is a shell builtin, so the secret is in no process's arguments.
- `curl -H @-` reads the Authorization header from stdin, not from its
  command line.

So the secret never reaches `ps`, the shell history (which keeps only the
command, with hashes), a file or a chat. Settings only allows URLs made of
letters, digits and `. : / _ -`, so the URL cannot break the command's
quoting.

Expect `{"enrolled":true}` and `HTTP 200`. A 409 means the slot already
exists. Re-enroll with `"replace": true` only if you mean to cut off whatever
app holds it now. Do that by hand, with the same stdin form as section 5.3,
step 2.

### 3.6 Switch the relay on (stop S4)

Turn on the account's switch in Settings → Relay. Within a few seconds:

- Settings shows **Connected**.
- The Debugger report has a line `relay on, connected since …, 0 calls`.
- The app writes `.muse-client/relay.headers` on that account's Muse
  computer, and redeploys SKILL.md with the relay section.

If it shows **Disconnected**, the line says why, for example "the relay
refused the app secret: enroll the slot, or pair again". It never shows the
URL or a header.

## 4. Verification gates (before real use)

Run these in order, in a **Work** chat of the paired account. Ask Muse to run
each command on its own computer and to show only the output. Stop at the
first gate that fails, and do not move on to real use.

Muse must never `cat`, `less`, `grep`, copy or send the headers file. It
holds the caller secret. Every command below reads only its existence, size or
mode, or passes it to curl with `-H @file`.

**G1. The Muse computer reaches workers.dev.**

```sh
curl -sS -o /dev/null -w '%{http_code}\n' --max-time 15 <relay-url>/v1/status
```

Pass: `400`. That is the Worker answering a request with no slot.

Fail: `000`, a timeout, or a proxy or firewall page (403 or 407 with an HTML
body). Muse's network cannot reach Cloudflare, and the relay cannot work from
there.

**G2. The headers file is at exactly `$HOME/.muse-client/relay.headers`.**

```sh
test -f "$HOME/.muse-client/relay.headers" && echo present || echo missing
wc -l < "$HOME/.muse-client/relay.headers"        # 2
```

Pass: `present` and `2`.

Fail: `missing`. The gateway's file root (where `fs.write` put
`/.muse-client/...`) is not Muse's `$HOME`. Find where it went, by path
only:

```sh
find / -path '*/.muse-client/relay.headers' 2>/dev/null
```

Report that path. SKILL.md and the app then need a code change before going
on. Do not copy the file by hand.

**G3. The file mode is 600.**

```sh
stat -c '%a %U' "$HOME/.muse-client/relay.headers"
stat -c '%a' "$HOME/.muse-client"
```

Pass: `600` and Muse's own user for the file, `700` for the folder.

The gateway cannot set or report modes, so a different answer is expected the
first time. If so, fix it and check again:

```sh
chmod 700 "$HOME/.muse-client"
chmod 600 "$HOME/.muse-client/relay.headers"
stat -c '%a' "$HOME/.muse-client/relay.headers"   # 600
```

The app rewrites the file on every reconnect. Switch the relay off and on
once, then re-run the first `stat`. If the mode went back to the old value,
every reconnect loosens it again. Note that for the slice 5 report.

**G4. Ping.**

```sh
curl -sS -H @"$HOME/.muse-client/relay.headers" <relay-url>/v1/status
curl -sS -H @"$HOME/.muse-client/relay.headers" -H 'Content-Type: application/json' \
  -d '{"id":"gate-ping-0001","tool":"ping","params":{}}' <relay-url>/v1/call
```

Pass: the status shows `"online":true`, and the call answers
`{"id":"gate-ping-0001","ok":true,"result":{"text":"pong"}}`. The Debugger
shows `relay ping ok …B …B …ms`.

Also check that Chat mode refuses. Switch the chat to Chat mode, send the same
call with a new id (`gate-ping-0002`), and expect `"ok":false` with code
`refused`. Switch back to Work mode.

**G5. One read-only tool in Work mode.**

Open a harmless page, for example `https://example.com`, in a tab of that
account in the app. Then:

```sh
curl -sS -H @"$HOME/.muse-client/relay.headers" -H 'Content-Type: application/json' \
  -d '{"id":"gate-read-0001","tool":"read_tab","params":{}}' <relay-url>/v1/call
```

Pass: `"ok":true` with that page's text, at most 4000 characters. The
Debugger shows `relay read_tab ok …`. No approval prompt appears, because
read_tab only reads.

Only after G1 to G5 pass is the relay ready for real work. Computer tools
also need SSH access on and an allowed folder; leave them for after G5.

## 5. Warnings and rollback

### 5.1 Revoke before you unpair

**Unpair** only forgets the pairing on this laptop and deletes the headers
file on the Muse computer, if it can. The slot on the relay keeps the old
hashes, so a copy of the old caller secret still works there.

- If the app is connected, click **Revoke** first. The relay forgets the
  caller secret at once. Then unpair.
- If the app cannot connect, or a secret may have leaked, delete the slot
  with the admin secret (section 5.3, step 2).

### 5.2 A rotate or a dropped socket loses calls in flight

**Rotate** reconnects the app with new secrets. A dropped connection (sleep,
network change, relay restart) reconnects too. In both cases, a call that is
running at that moment loses its result:

- the relay answers 503 or 504, or the app's answer is dropped;
- the tool itself may still have finished on this laptop.

Retrying a read is harmless. Before retrying a `write_file`, `edit_file` or
`run_command`, check whether the first one already happened.

Rotate when no call is running. After a rotate, the old headers file is
replaced on the next connection, so Muse needs no action.

### 5.3 Rollback

Each step is a live change and needs the same go as a stop point. In order:

1. **App.** In Settings → Relay, click **Revoke** if connected. Then turn the
   switch off and click **Unpair**. The SKILL.md relay section goes away on
   the next redeploy. On the Muse computer, confirm the file is gone:

   ```sh
   test -f "$HOME/.muse-client/relay.headers" && echo present || echo gone
   ```

   If it says `present`, ask Muse to delete it with `rm` and never read it
   first.
2. **Slot.** Delete it on the relay:

   ```fish
   read -s -P 'ADMIN_SECRET: ' ADMIN_SECRET
   printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" | curl -sS -X DELETE -H @- <relay-url>/v1/admin/slots/<slot>
   set -e ADMIN_SECRET
   ```

   Expect `{"removed":true}`. Repeat for each paired account.
3. **Worker.**

   ```fish
   cd ~/work/tools/muse-client/relay
   npx wrangler delete
   ```

   Then check the Cloudflare dashboard, under Workers & Pages and under
   Durable Objects, that nothing named `muse-client-relay` or `Slot` is left.
4. **Secrets.** Delete the `ADMIN_SECRET` entry from the password manager.
   Optionally run `npx wrangler logout`.

## 6. Known limits

- **Untested live.** Slices 2 and 3 are tested by unit tests and by a local
  `wrangler dev` run of ping only. Real tools through the relay, the approval
  prompts, and the Settings → Relay screen have not run in the app yet. They
  are covered first in the slice 5 live test, through gates G1 to G5 above.
- **Rate limit in memory only.** The relay's 60-calls-a-minute window lives
  in memory, so it resets whenever the slot's Durable Object sleeps or
  restarts. Call ids are not affected: the relay keeps the last 1024 in
  storage and refuses any of them again. The app's own list of the last 256
  ids lasts while the relay switch stays on.
- **`$HOME` and file mode.** Whether the gateway's file root is `$HOME`, and
  whether the file stays at 600 after a reconnect, are known only after G2
  and G3.
