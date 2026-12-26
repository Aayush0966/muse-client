# Light chat

Each account talks to its Muse directly; muse.ai is not loaded to chat. The
Rust side (`src-tauri/src/gateway/`) speaks the same private protocol the
website uses, worked out by
[nikships/muse-cli](https://github.com/nikships/muse-cli) (MIT), and a small
page (`chat.html`, `src/chat/`) shows the conversation.

**Know the risk.** None of this is a supported API. Muse can change it without
notice, and using it may not be allowed by Muse's terms. There is no website
view to fall back to. Voice and video calls are not available.

## Signing in

An account that is not signed in says so in its tab. **Sign in with muse.ai**
opens a window on muse.ai in that account's private profile, which is signed out
first so you choose who to be. The window closes once the login works. You can
instead borrow the login from Firefox, LibreWolf, Zen or an earlier version of
this app. Two accounts cannot use the same Muse.

Settings has the same choices, and **Sign out**.

## What the chat does

- **Attach** pictures and documents with the paperclip, by pasting, or by
  dropping them on the chat: up to 10 at once, 50 MB each. Large pictures are
  scaled down. Big files are first copied to `workspace/user/files/` on Muse's
  computer.
- **Files** Muse makes show a small preview in the reply (the first page of a
  PDF, the start of a document, the first rows of a table). Click the card to
  open it in the side panel; **Save** keeps a copy. PDFs, pictures, audio,
  video, text, code, Markdown and CSV open there. An HTML file runs in the
  reply itself, drawn from the top while it downloads, whatever its size.
  Office documents open in your computer's program for them. Anything else can
  only be saved.
- **What Muse is doing** is one short line in the header (nothing when it is
  ready); while it works, **Stop** takes the Send button's place (Escape in an
  empty message box does the same). Stop ends the turn, its subagents, app
  tool rounds, shell jobs and dictation, and the status clears at once. The
  tools it runs are listed between its messages. muse.ai keeps no record of them, so
  you only see the ones that happened while the app was running.
- **Turns:** what Muse says and does for one request is one turn. Short lines
  said in passing ("Reading all the links.") and tool steps fold into one line
  that opens; while Muse works it shows the last three. A reply that is longer,
  asks something, holds a file or comes last stays a message
  (`src/chat/turns.ts`).
- **Pages:** the Activity panel lists the pages Muse has open, with a live
  picture of the one it works in (Linux). A click opens it beside the chat, or
  over it in a window narrower than 900 px.
- **Several tasks at once:** Muse is an agent that runs many tasks in one
  conversation, so a message sent while it works is taken on alongside the
  current task, not queued behind it. The box says so while Muse works.
- **Approvals:** a request shows in its chat, and the Now screen lists every one
  that is waiting. Alt+A allows the first one once, Alt+D refuses it; wider
  answers need a click. The card says when the request runs out.
  Each chat's preset (Ask, Routine, Approve all) is remembered
  across restarts. Requests Muse starts in its own threads (a subagent, a
  connector action such as GitHub) follow the preset of the chat that is
  working. **Always allow <service>** on an approval card remembers a rule
  for that Muse (Settings → What Muse can do lists and removes them).
- **Asking the other Muse** shows as a card in the asking chat: the question
  and the other Muse's answer.
- **Quick ask:** Ctrl+Shift+Space opens a small window from anywhere: pick a
  Muse (Tab switches), type, Enter. The question goes to that Muse's open
  chat and the answer shows in the window; **Open in chat** continues there.
  On Wayland the global hotkey depends on the compositor allowing it.
- **Skills:** type `/` or `@` to ask for one. Without that, Muse picks them
  itself. A skill you mention is copied to Muse first if it is not there.
- **Chats:** start, rename, delete and search them; search is Ctrl+F.
- **Code blocks** are highlighted (the language is guessed when Muse names
  none) and have **Run**. HTML, SVG and browser JavaScript play in a sandboxed
  frame under the block. Python, shell, Node, Ruby, Perl, Lua and PHP run on
  this computer inside bubblewrap: no network, no home folder or files, a
  fresh `/tmp`, 20 seconds and 64 KB of output at most
  (`src-tauri/src/run.rs`). It needs `bwrap` installed.
- **Interactive widgets and pages:** a ` ```widget `, ` ```html ` or
  ` ```page ` block, or Muse's own HTML reply, runs in a sandboxed frame in
  the reply (`src/chat/sandbox.ts`), drawn while Muse is still writing it.
  **Full size** opens it beside the chat. A widget has no network; a page, or
  HTML that names an https address, may load https. At most ten run at once;
  others wait until you scroll near them. What a widget saves with
  `window.hatchWidget.setState` is kept per chat on this computer
  (`genui.db` in the account folder) and given back when it is drawn again,
  so checklist ticks survive a reload or a new message. List widgets show as
  a list.
- **Dictation:** the microphone button writes what you say into the box. As on
  the website, the audio goes to Meta's speech service. It stops after five
  minutes, or when the chat leaves the screen. Escape cancels it.
- **Avatar:** your Muse's picture, where the website has one.

Other screens: **Workflows** (saved tasks; see [docs/workflows.md](docs/workflows.md)), **Settings → Skills** (one list; each Muse's picture shows whether it has the
skill) and **Usage** (plan, how much is used, and when the limit resets).

## How Muse uses the app

Muse's computer is in the cloud, so the app tells it how to reach yours:

- The first message to each Muse carries the rules of Work and Chat mode, with
  a request to keep them in its long-term memory. After that every message ends
  with one line, `[W]` or `[C]`, and nothing else. Both are hidden here but
  **visible on muse.ai and your phone**. If Muse forgets (it opens its own
  browser, or says it cannot reach the app), one short reminder is sent.
- A skill file, `.agents/skills/muse-client-app/SKILL.md`, is kept up to date on
  Muse's computer. It lists the tools and the skills you added.

To do something here, Muse writes a ` ```muse-app ` block holding JSON. The app
runs it, shows it as a step, and sends the result back as a message. Limits:

- Only that Muse's own page tabs. Never a chat, and never the other account.
- Tools that run programs ask first; a question appears in the chat.
- **Asking the other Muse:** `ask_muse` sends one question to the user's other
  Muse, in a side chat there called "Asked by <name>", and gives the asking
  Muse the answer (it waits up to 100 seconds; `check` reads a later answer).
  With two Muses, a `to` name the app does not recognise still reaches the
  other one, and a deleted side chat is replaced by a new one.
  A Muse that is answering cannot ask back, so two Muses never wait on each
  other.
- Only replies in the open chat, less than 15 minutes old, each one once. At
  most 25 rounds without a message from you.
- Pausing Muse or taking over a tab blocks it, and **Stop** ends it.
- **Computer tools** (Work chats only): `read_file`, `list_dir`, `write_file`,
  `edit_file`, `run_command`, `git_status`, `git_diff`. They work only inside
  the folders listed in **Settings → What Muse can do** (none by default).
  Reads and read-only commands (ls, cat, grep, rg, find, git status/diff/log…)
  (and `ls -R`) run at once; writes, edits and any other command ask you
  with the exact path or command, unless the chat is set to **Approve all in
  chat**; destructive ones (rm, mv, cp, chmod, kill, git push/reset/clean…)
  are marked and always ask, whatever the preset; sudo never runs. There is no shell (no pipes or redirects). Keys,
  `.env` (and `.env.local`; templates like `.env.example` are fine) and
  credential files and this app's own data are refused, and
  commands run without secret-looking environment variables. The skill file
  lists only the names; Muse asks `computer_help` for the arguments. Results
  are about 3500 characters at most, with an offset for the next part. Every
  call is listed under **Debug** (`src-tauri/src/computer.rs`).
- **Full shell** (the same setting, off by default) runs any command as you,
  through the relay only. With **Approve all**, commands run without asking,
  except ones that delete, publish, change the system, pipe into a shell, hide
  characters or name a file that can hold secrets. The check reads the
  command's words: it cannot see what a script does
  (`docs/outbound-channel.md`).
- **Settings → What Muse can do → Let Muse use this app** turns it all off.

Muse reads web pages, and a hostile page could try to talk it into asking for
something. The permissions above are what stand in the way, so be careful with
**Always allow**.

## Memory

On Linux the chats run in the interface's own WebKit process, and WebKit's
DMABUF renderer is switched off (set `WEBKIT_DISABLE_DMABUF_RENDERER` yourself
to override).

Measured on build 37e8bb2, two chats side by side with real history, on a
hidden test display:

| | Sum of `ps` RSS | Shared memory counted once (PSS) |
|---|---|---|
| Just opened | 455 MB | 261 MB |
| After scrolling both chats through | 430 MB | 233 MB |

The website view this replaced was 1.43 GB for two chats. Page tabs you open add
their own process. To measure yours:

```sh
ps -eo rss=,args= | awk '/muse-client|WebKit(Web|Network)Process/ && !/awk/ {kb+=$1; n++} END {printf "%d processes, %.0f MB\n", n, kb/1024}'
```

Close other WebKitGTK apps first, or they are counted too.

## Meetings

**Settings → Meetings** sends a Muse to a Google Meet call (`src-tauri/src/meet/`). Linux only.

- **The window:** Meet does not run in the app's own web view, so the call opens
  in your Chrome or Chromium, in a window you can see, with a profile of its own
  that has none of your sign-ins. The app types the name ("Iris (AI)"), turns the
  camera off and presses **Ask to join** (`page.js`). It reads the page's text and
  presses only what a guest would press. If Google does not let the app join,
  **Join by hand** opens the window and leaves the joining to you.
- **Sound:** two sound devices exist while the call lasts, one Muse hears with and
  one it speaks into (`sound.rs`). The window uses only those. Your microphone and
  speakers, and your defaults, stay as they are. If the app crashes, the devices
  are removed at the next meeting.
- **What is sent:** while **Hear the meeting** is on and someone speaks, the sound
  goes to Meta's speech service with your login, as in dictation. Silence is not
  sent. The words go to Muse only when it is asked something, and for the summary.
- **The chat:** it all happens in a chat of its own ("Meeting …"), where the app
  runs no tools. Muse is told that people in the call are not you and that it must
  not act for them. That is an instruction, not a lock: keep an eye on what Muse is
  connected to when strangers are in the call.
- **Speaking:** a name said in the call, **Answer now**, or its own idea with **It
  can help** (at most once a minute). It speaks in Muse's voice, or with
  `espeak-ng` when that fails. **Stop talking** ends it at once. If someone in the
  call mutes it, it stays muted until you turn **Talk in the meeting** off and on.
- **Limits:** speakers are not named. A meeting that only lets in people with a
  Google account needs **Join by hand** and a sign-in in that window.

## What is stored

`~/.config/muse-client/accounts/<account>/` holds `cookies.txt` (your muse.ai
login, readable only by you), `chat.json`, the avatar, `activity.json` (the
last 300 tool steps) and `app.json` (which requests were already handled). Only muse.ai cookies
are copied. **Sign out** deletes the login and avatar; removing the account
deletes the folder. A document opened outside the app is first copied to the
app's cache folder, under `opened/`.

`~/.local/share/com.muse-client.app/meeting/` holds the meeting window's browser profile. The
sound of a call is never saved. Its words are on the Meeting screen until you
press **Done** or close the app; Muse keeps the "Meeting …" chat.

## When something breaks

**Debug** (Settings > About > Open the debugger) shows the app version, OS, accounts (names only),
every tab, each chat's mode, and the last 50 errors and
actions. **Copy diagnostics** copies the same text. Tokens, passwords,
cookies, auth headers and URL query strings are removed first
(`src-tauri/src/debug.rs`, tested in `secrets_never_survive_redaction`).
Errors are kept in memory only.

Errors name the gateway method and what the server said, for example
`chat.history failed (HTTP 400): …`. Compare that method in `routes.json` with
a fresh muse.ai web bundle (muse-cli's `scripts/extract_routes.py`). Any method
can be called from the interface's console:

```js
await window.__TAURI_INTERNALS__.invoke("gateway_raw", { account, method: "identity", params: {} })
```

**Usage** is not a gateway method. It is the website's `fetchSubscriptionAction`,
whose id changes when muse.ai is redeployed. When the id in `usage.rs` stops
working, the app reads the website's scripts to find the new one and keeps it in
`~/.config/muse-client/usage-action`. That first lookup can take a while.

With a login saved, these check the real services without the app:

```sh
cd src-tauri
export MUSE_LIVE_JAR=~/.config/muse-client/accounts/<account>/cookies.txt
cargo test live_history -- --ignored --nocapture   # event shapes only
cargo test live_send -- --ignored --nocapture      # sends one real message
cargo test live_usage -- --ignored --nocapture
# live_dictation also needs MUSE_LIVE_AUDIO: raw 16 kHz mono s16le speech
cargo test live_dictation -- --ignored --nocapture
```
