# Muse client local bridge

A small HTTP server inside the Tauri app that exposes the app's browser actions as JSON, so an agent with SSH access to the laptop
can drive the Muse webviews with `curl`.

- **Address:** `http://127.0.0.1:8899`. The bridge binds to 127.0.0.1 only. Set MUSE_CLIENT_BRIDGE_PORT to choose another port (1024–65535), and use that port in the examples.
- **Reach it:** only from the laptop itself, so in practice over SSH
  (`ssh laptop 'curl ...'`, or `ssh -L 8899:127.0.0.1:8899 laptop`). If you
  forward the bridge through a tunnel, pass `--http-host-header localhost:8899`
  (or set `MUSE_CLIENT_BRIDGE_HOSTS=my-tunnel.example.com` as a comma-separated
  allowlist), and in Python set an explicit `User-Agent` header so Cloudflare
  does not return Error 1010 on `Python-urllib/*`.
- **Auth and lifecycle:** start Muse with a randomly generated 64-character
  hexadecimal MUSE_CLIENT_BRIDGE_TOKEN. The bridge is off without it.
  Requests must send the same token as a Bearer credential.
  The bridge stops when Muse quits. Check the sidebar for listening status.
  Treat the token as access to your Muse webviews, including signed-in pages.
  Keep it private and do not publish or forward the port.
- **SSH access switch:** even with a token, the bridge refuses every request
  (403, "SSH access is off in the Muse app…") until the user turns on
  **Settings → SSH access** or types `/ssh on` in a Work chat. It is off by
  default. With it on, a request is still refused (403) when the account it
  targets (`account_id`, else `tab_id`'s account, else the active one) has its
  open chat in Chat mode. `/ssh` shows the state; `/ssh off` turns it off. An
  amber **SSH on** mark shows in Work chats while it is on.
- **Scope:** there is no free-form shell or file endpoint. Programs run only
  through plugin files, under the permissions below.
- **Cost:** one thread blocked in `accept()`, so no CPU when idle. Each
  request runs on its own short-lived thread (at most 16 at once; more get
  503), so one agent's long `/wait` doesn't hold up the other.

## Request rules

Every request must send an Authorization: Bearer header containing the bridge token, and must:

- be `POST` (the one exception is `GET /events`, see [Event stream](#event-stream)),
- send `Content-Type: application/json` when sending a JSON body (empty POST bodies also work without it),
- send `Host: 127.0.0.1:8899` / `localhost:8899` (or `127.0.0.1` / `localhost` / a host in `MUSE_CLIENT_BRIDGE_HOSTS`),
- **not** send `Origin` or any `Sec-Fetch-*` header.
- Chunked request bodies (`Transfer-Encoding: chunked`) and `Expect: 100-continue` are supported.

The browser-header checks are defense in depth, not authentication.
Use the bridge only locally or from an authenticated SSH session.

The body is a JSON object (an empty body counts as `{}`), up to 4 MiB.

Responses are JSON:

```json
{"ok": true,  "result": { ... }}
{"ok": false, "error": "message"}
```

HTTP status codes:

| Code | Meaning |
|------|---------|
| 200 | Success |
| 400 | Bad input, or the action failed |
| 403 | Rejected by the rules above, or SSH access is off (or the target chat is in Chat mode) |
| 404 | Unknown endpoint, unknown account, or no active account |
| 405 | Method other than POST |
| 409 | The tab is in user takeover (see [User takeover](#user-takeover)), or claimed by the other agent |
| 413 | Body too large |
| 503 | Too many requests or event streams at once; retry |

## Tabs

Every account has a **chat tab** (the app's own chat page, see
[LIGHT-CHAT.md](LIGHT-CHAT.md); its `tab_id` is the account id) and any number of **page tabs** (`tab_id` like `page-3`). Page
tabs share the account's profile, so they are signed in wherever the account
is.

**Muse never navigates a chat tab.** `/navigate` (without `in_place`) and
`/open_tab` always create a **new page tab** in the account, placed **directly
below the tab the account's pane was showing** (usually the chat). The new tab
opens **in the background** (marked *new*): the user's view does not move.
Pass `"show": true` (or `"focus": true`) only when the user must see or act on
the page now; `/attention` also brings its tab to the front. The tab it came
from keeps its URL, scroll and state, and stays right above the new one, so
the user can click to it. To reuse an existing **page** tab in place instead
of creating more tabs, pass `"in_place": true` to `/navigate` (refused on
chat tabs). Each account has its own tab order: a tab is only ever created in
the account asked for. A tab the user has taken over is never displaced.

In the chat tab, Muse also cannot leave the page: `/back`, `/forward` and
`/reload` are refused there, and `/click` on a link to another page opens
that link in a new tab below the chat instead of following it. Links that a
page opens in a new window (`target=_blank`) also become page tabs under the
same account.

## Targeting

Browser endpoints act on one tab:

1. `"tab_id": "<id>"` if given (from `/navigate`, `/open_tab` or `/list_tabs`);
2. otherwise the tab of the account that the bridge used most recently, so
   after `/navigate` opens a page tab, `/read_tab`, `/click` and so on act in
   it with no `tab_id`;
3. otherwise the account's chat tab.

The account is `"account_id": "<id>"` if given, else the **active** account
(the one the sidebar has selected, or the left pane in split view). If that
account has no webview, the bridge returns 404 with `account <id> has no
webview`. Every tab response includes `tab_id` and `account_id`. Prefer
passing `tab_id` explicitly once you have it.

## Endpoints

In the table below, "Request" lists the JSON body fields; `?` marks an optional
field. Every response is wrapped as `{"ok":true,"result":...}`.

| Path | Request | `result` |
|------|---------|----------|
| `/navigate` | `{"url": "example.com", "account_id"?, "tab_id"?, "in_place"?: false, "show"?: false, "wait"?: false, "wait_selector"?, "wait_text"?, "wait_idle_ms"?}`: opens a new page tab unless `"in_place": true` on an existing page tab (chat tabs are never navigated). | `{"tab_id", "account_id", "url", "opened"\|"in_place": true, ...}` |
| `/open_tab` | same as `/navigate` (always opens a new tab) | same as `/navigate` |
| `/list_tabs` | `{}` | `{"tabs": [{"tab_id", "kind": "chat"\|"page", "account_id", "url", "title", "working", "takeover", "muse_here", "muse_by", "muse_name", "shown", "by_muse", "unseen", "attention"}]}` |
| `/close_tab` | `{"tab_id"?}` (page tabs only; omits `tab_id` to close the current page tab) | `{"tab_id", "closed": true}` |
| `/call_muse` | `{"tab_id"?, "account_id"?, "agent"?, "message"?, "deliver"?: true}`: moves `muse_here` to the tab, releases takeover, logs handoff + `tab_called` event, and sends prompt to the Muse chat. | `{"tab_id", "account_id", "handoff_id", "delivered_to_chat", "chat_error"?}` |
| `/wait` | `{"tab_id"?, "selector"?, "text"?, "gone_selector"?, "gone_text"?, "not_url"?, "idle_ms"?: 0, "timeout_ms"?: 10000}` (max 30000) | `{"tab_id", "url", "title", "ready", "satisfied", "waited_ms"}` |
| `/attention` | `{"message", "tab_id"?, "account_id"?}` | `{"tab_id", "account_id"}` |
| `/read_tab` | `{"tab_id"?, "account_id"?, "max_chars"?: 4000, "selector"?, "links"?: false, "controls"?: false, "forms"?: false, "structure"?: false, "html"?: false}` (max 200000) | `{"tab_id", "account_id", "url", "title", "text", "truncated", "links"?, "controls"?, "fields"?, "html"?}` |
| `/inspect` | `{"tab_id"?, "account_id"?, "selector"?, "max_chars"?: 3000, "html"?: false}` | Same as `/read_tab` with `structure: true` (`links`, `controls` with `selector` + `context`, and `fields` with `name`/`id`/`label`/`selector`/`options`). |
| `/get_active_tab` | `{}` | `{"account_id", "shown_tab_id", "url", "title", "visible_ids": [...], "account_ids": [...], "takeover_ids": [...]}` (`url`/`title` are the chat's) |
| `/click` | `{"selector"?: "css", "text"?: "Add to Cart", "within"?, "near_text"?, "index"?: 0, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "clicked": {"tag", "text"}, "selector", "matches"}`; in a chat tab, a link to another page returns `/navigate` |
| `/type` | `{"text": "...", "selector"?, "label"?, "placeholder"?, "name"?, "within"?, "near_text"?, "index"?: 0, "append"?: false, "submit"?: false, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "typed": {"tag", "text"}, "selector", "submitted"}` |
| `/select` | `{"selector"?, "label"?, "name"?, "within"?, "near_text"?, "index"?: 0, "value"?, "option"?, "option_index"?, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "selected": {"tag", "name", "value", "text"}, "selector"}` |
| `/press_key` | `{"key": "Tab"\|"Enter"\|"Escape"\|..., "shift"?, "ctrl"?, "alt"?, "meta"?, "selector"?, "text"?, "within"?, "near_text"?, "index"?, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "pressed", "target", "focused"?}` |
| `/scroll` | `{"direction"?: "down"\|"up"\|"top"\|"bottom", "pixels"?: 600, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "scroll_y", "scroll_height"}` |
| `/back`, `/forward`, `/reload` | `{"tab_id"?, "account_id"?}`; page tabs only (400 on a chat tab) | `{"tab_id", "account_id"}` |
| `/set_visible_accounts` | `{"ids": ["<id>"]}` for single view, or `{"ids": ["<id>", "<id>"]}` for split view | `{"visible_ids": [...]}` |
| `/screenshot` | `{"tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "format": "png", "bytes", "base64"}`: the tab's visible area. Linux only for now. |

Every tab endpoint **requires** `"agent": "<your account id>"` and only ever
touches that account's tabs: naming the other account or its tab is refused
with 403. See [Two agents](#two-agents).

### Endpoint details

- **click:** `selector` matches all **visible** elements matching the CSS
  selector (`querySelectorAll`). `text` matches visible links, buttons, tabs,
  menu items, options, switches and labels (exact match wins first, then
  substring). Use `"near_text": "example.com"` to pick the match inside
  the tightest container with that text, `"within": "<css>"` to scope inside a
  modal/section, or `"index": 1` (0-based) for the Nth match.
- **type:** targets `selector`, `label` / `placeholder` / `name` / `field`, or
  the focused element, with the same `within` / `near_text` / `index` options.
  Works on `<input>` (text, email, search, url, tel, number, password, etc.),
  `<textarea>` and `contenteditable` elements (also unwraps `<label>`).
  Replaces the value unless `append` is true; `submit: true` presses Enter and
  submits the form.
- **select:** picks an option on a `<select>` element by `"value"`, `"option"`
  text, or `"option_index"`, dispatching `input` and `change` events.
- **press_key:** sends `keydown` / `keypress` / `keyup` (`Tab`, `Enter`,
  `Escape`, `Space`, `ArrowDown`, `ArrowUp`, `Backspace`, etc.) with optional
  `shift`/`ctrl`/`alt`/`meta`. `Tab`/`Shift+Tab` moves focus to the next/prev
  visible tabbable control and returns it; `Enter` submits forms or activates
  buttons.
- **wait:** polls every 250 ms until the page has finished loading and all
  requested conditions pass (`selector`, `text`, `gone_selector`, `gone_text`,
  `not_url`, and `idle_ms` for async search results to settle).
- **read_tab / inspect:** `links: true` returns visible links; `controls: true`
  returns visible buttons/actions with `selector` and surrounding `context`;
  `forms: true` returns visible form fields (`name`, `id`, `label`, `placeholder`,
  `selector`, redacted password state, `<select>` options); `structure: true`
  enables all three; `html: true` returns HTML; `selector` scopes to a
  container. `/inspect` enables `structure: true` by default.
- **call_muse:** brings a Muse agent to a tab (releases takeover, sets
  `muse_here` and `last_used`, records a handoff, emits `tab_called`, and
  submits the prompt in that Muse's chat). Also available in the UI via
  **Ask Muse** in the toolbar.
- **attention:** "Muse needs you". Brings the tab to the front, lists it under **Needs you** in the
  sidebar with the message (up to 300 characters) and sends a desktop
  notification. It clears when the user opens the tab or takes it over. Use
  it when you need the user to sign in, solve a CAPTCHA, or decide something,
  and then wait for them.
- **close_tab:** the chat tab cannot be closed. It returns 409 if the user has
  taken the tab over.
- **Page actions:** `read_tab`, `click`, `type`, `scroll` and the title in
  `get_active_tab` work by calling one fixed, bundled helper
  (`src-tauri/src/bridge.js`) with JSON arguments. No endpoint runs
  caller-supplied JavaScript. A page that is still loading may time out after
  5 seconds; retry.
- **set_visible_accounts:** the sidebar follows the change (active account and
  split toggle). In split view the shell always places the next account in the
  list beside the active one. If you ask for a different second account, the
  shell may replace it.
## Memory: loading and sleeping

- An account's chat webview is created the first time it is shown or the
  bridge acts in it. `/accounts` says which are `loaded`.
- A page tab that is hidden and unused for 10 minutes **sleeps**: its webview
  is closed and only its URL is kept (`"asleep": true` in `/list_tabs`). Any
  action on it, or showing it, wakes it at the same URL first, so you can
  ignore sleep entirely; a woken page has reloaded, so `/wait` before reading.
- Page tabs are saved and come back (asleep) after a restart.

## Event stream

`GET /events` (same token, no body) is a Server-Sent Events stream. Use it
instead of calling `/list_tabs` in a loop:

```sh
curl -sN http://127.0.0.1:8899/events -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN"
```

The first event is `hello` with `{"tabs", "account_ids", "visible_ids"}`.
After that, each event has an `id`, a name and JSON `data`:

| Event | `data` |
|-------|--------|
| `tab_opened` | `{"tab_id", "account_id", "by_muse"}` |
| `tab_closed` | `{"tab_id"}` |
| `tab_loaded` | `{"tab_id", "url"}`: a page finished loading |
| `tab_title` | `{"tab_id", "title"}` |
| `tab_asleep`, `tab_woke` | `{"tab_id"}` |
| `unread` | `{"tab_id"}`: a chat changed while out of sight |
| `attention` | `{"tab_id", "message"}` |
| `takeover`, `handed_back` | `{"tab_id"}`: the user took a tab over, or pressed Done |
| `claimed`, `released` | `{"tab_id", "agent"?}` |
| `handoff` | `{"id", "from", "to", "preview"}` |
| `approval` | `{"id", "account_id", "title"}`: waiting for the user's yes or no |
| `note` | `{"key", "by"?, "deleted"?}` |
| `plugin` | `{"name", "agent"}` |

A `: ping` comment every 15 seconds keeps the connection alive. At most 8
streams are open at once. A stream that falls 256 events behind is closed;
reconnect and read `hello` again.

## Size of results

`/read_tab` returns 4000 characters by default and `/inspect` 3000; pass a
larger `max_chars` (up to 200000) when you need more. Over the bridge that is
the only limit.

Requests Muse writes in its chat (` ```muse-app ` blocks, see
[LIGHT-CHAT.md](LIGHT-CHAT.md#how-muse-uses-the-app)) are answered in a chat
message, so they are capped harder: one result is 4000 characters, or the
request's `max_chars` up to 12000, and one answer holds at most 12000. A cut
result ends with "… (cut at N chars; …)" saying what gets more: a narrower
request (`selector`, note `section`) or, below 12000, a larger `max_chars`.

## Computer tools are not on the bridge

`read_file`, `list_dir`, `write_file`, `edit_file`, `run_command`,
`git_status` and `git_diff` exist only for Muse's own chat requests, in Work
chats, inside the folders allowed in **Settings → Computer access**
(LIGHT-CHAT.md). The bridge still has no free-form shell or file endpoint;
programs run over the bridge only through plugins. Computer tool results are
at most about 3500 characters and end with the `offset` that fetches the next
part.

## Two agents

Each Muse account can run its own agent. They share this bridge, so these
endpoints help them cooperate instead of colliding. Identify yourself with
`"agent": "<your account id>"` (from `/accounts`).

| Path | Request | `result` |
|------|---------|----------|
| `/accounts` | `{}` | `{"accounts": [{"account_id", "label", "loaded", "visible", "active"}]}` |
| `/handoff` | `{"to_account_id", "message", "agent"?, "deliver"?: "inbox"\|"chat"}` | `{"id", "to_account_id", "delivered_to_chat"}` |
| `/inbox` | `{"agent"}` or `{"account_id"}`, `"take"?: false` | `{"account_id", "messages": [{"id", "from", "to", "message", "at"}]}` |
| `/notes` | `{}` | `{"notes": {"<key>": {"value", "by", "at"}}}` |
| `/note_get` | `{"key", "section"?}` | `{"key", "value", "by", "at"}`; with `section`, `value` is only the Markdown heading whose text contains it (case-insensitive) down to the next heading of the same or higher level, plus `"section"`; 404 if no heading matches |
| `/note_append` | `{"key", "text", "agent"?}` | `{"key", "saved": true}`: adds to the end, never erases the other agent's part |
| `/note_set` | `{"key", "value", "agent"?, "if_at"?}` (key up to 100 chars, value up to 64 KiB, 500 notes) | `{"key", "saved": true}`; with `if_at` (the `at` from your last read), 409 if the note changed since |
| `/note_delete` | `{"key"}` | `{"key", "deleted"}` |
| `/claim` | `{"tab_id", "agent"}` | `{"tab_id", "agent", "claimed": true}`; 409 if the other agent holds it |
| `/release_claim` | `{"tab_id", "agent"}` | `{"tab_id", "agent", "claimed": false}` |
| `/plugins` | `{"agent"?}` | `{"plugins": [{"name", "title", "group", "description", "params", "inputs", "kind", "permission": "allow"\|"ask"\|"off", "enabled"}], "errors"}` |
| `/run_plugin` | `{"name", "params"?: {}, "agent"?, "tab_id"?}` | steps: `{"name", "steps": [{"call", "result"}], "tab_id"}`; command: `{"name", "output"}`; 409 if the user says no |
| `/ask` | `{"message", "agent"?}` (up to 600 chars) | `{"allowed": true\|false}` once the user answers |
| `/skills` | `{"agent"?}` | `{"skills": [{"name", "enabled", "content"}]}`: `content` is the skill's Markdown when enabled for you |
| `/skill` | `{"name", "file"?}` | `{"name", "content", "files"}`; with `file`, that file of a folder skill |

- **Handoff:** the message goes into the other account's inbox and a
  `handoff` event fires, so an agent watching `/events` picks it up at once.
  With `"deliver": "chat"` it is also typed into the other account's Muse
  chat as "[Handoff from <label>] …" and sent (409 if the user has taken
  that chat over).
- **Claims:** while a tab is claimed, tab actions from any other agent (or
  with no `agent`) get 409 `tab is claimed by the other Muse`. Claims live in
  memory and clear on restart. The sidebar shows who holds each tab.
- **Notes:** a shared notepad that survives restarts (`agents.json` in the
  app data folder). The Shared screen lists them.

### Plugins

A plugin is a JSON file in the plugins folder (`plugins/` in the app's data
folder, on Linux `~/.local/share/com.muse-client.app/`). Muse can also ask
for one from the chat ([LIGHT-CHAT.md](LIGHT-CHAT.md#how-muse-uses-the-app)).
Two kinds:

```json
{"name": "research-page", "description": "Open, wait, read.",
 "params": {"url": "The page to read"},
 "steps": [
   {"call": "navigate", "args": {"url": "{{url}}"}},
   {"call": "wait", "args": {"timeout_ms": 15000}},
   {"call": "read_tab", "args": {"max_chars": 12000, "links": true}}
 ]}
```

```json
{"name": "git-status", "description": "git status of a repo",
 "params": {"repo": "Path to the repository"},
 "command": {"program": "git", "args": ["-C", "{{repo}}", "status", "--short"], "timeout_secs": 20}}
```

- **Steps** are bridge calls run in order with `{{param}}` filled in
  (`{{param|url}}` URL-encodes it). The tab a step lands in carries on to the
  next step. `/run_plugin`, `/handoff`, `/note_delete` and `/ask` are not
  allowed inside a plugin; at most 30 steps.
- **Command** plugins run exactly the program written in the file, with the
  arguments filled in (no shell). This is the only way the bridge runs a
  program: an agent can't run anything you didn't put in a plugin file.
  They stop after `timeout_secs` (default 60) and output is cut at 1 MiB.
  Optional: `max_lines`, and `ok_codes` (exit codes that count as success).
  A value that would turn an argument into an option (leading `-`) is refused.
- Every param listed in `params` is required. A param is a description, or
  `{"label", "type": "repo"|"folder"|"url"|"choice"|"text", "options"?}`; a
  value outside `options` is refused.
- Optional `title`, `group` and `permission`.

### Permissions and approvals

Each tool is **Allow**, **Ask me** or **Never** per account. Without a choice,
browser-step tools are allowed and command tools ask, unless the file says
`"permission": "allow"`. **Always allow** on a question stores Allow;
**Settings → Ask again** forgets those.

For **Ask me**, `/run_plugin` blocks while the app shows the exact command in
the sidebar and sends a desktop notification. `/ask` works the same way for a
question of your own. No answer within 2 minutes counts as no, so give the
request a client timeout above that. A caller with no `agent` (or an unknown
one) gets the default, and **Never** if any account chose it. All agents share
one token, so these choices guide cooperating agents; they do not isolate one
agent from another.

The app comes with a library of tools; each is copied into the folder once
(command tools only if the program is installed). Delete any you don't want.

### Skills

A skill is a Markdown file in the skills folder: a `# Title`, one line of
description, then the instructions. A library of them is included. All are on
unless removed from an account on the Skills screen: `/skills` with
`"agent"` returns every skill, with `content` for the ones that account uses.

A skill can also be a folder holding a `SKILL.md` and the files it refers to
(the agent-skills format used on GitHub). Nine popular ones are included, with
their sources in `src-tauri/library/agent-skills.md`. `/skills` lists these
without `content`: load one with `/skill` when it is needed.

## User takeover

The sidebar lists each account's chat and page tabs and shows which are being
worked on (for 5 seconds after each bridge action). The user can press **Take
over** in the toolbar to work in a tab themselves, then **Hand back**.

While a tab is taken over, the bridge **rejects** every action that targets it
(`read_tab`, `click`, `type`, `scroll`, `back`, `forward`, `reload`, `wait`,
`close_tab`) with HTTP 409. (`/navigate` never acts on an existing tab; see
Tabs.)

```json
{"ok": false, "error": "tab is in user takeover"}
```

- Nothing is run and nothing is queued. After the user hands it back, re-issue
  the action you still need.
- Other tabs are unaffected: you can keep working in a different account by
  passing its `account_id`.
- The sidebar's pause button takes over every tab and also stops Muse opening
  new ones (`/navigate` and `/open_tab` return 409) until pressed again.
- `set_visible_accounts` returns the same 409 if it would hide a taken-over
  tab that is on screen.
- `get_active_tab` still works and lists the taken-over tabs in
  `takeover_ids`. Check it before you act, rather than retrying in a loop.
- The check runs before the action starts. An action already running when the
  user presses Take over finishes (at most about 5 seconds).
- Takeover state is kept in memory and clears when the app restarts.

## Examples

Run on the laptop, or prefix with `ssh laptop`:

```sh
# Open a site in a new tab below the active account's chat
curl -s http://127.0.0.1:8899/navigate \
  -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"url":"https://example.com"}'
# {"ok":true,"result":{"tab_id":"page-1","account_id":"…","url":"https://example.com/","opened":true,"below_tab_id":"…","shown":true}}

# Watch what happens instead of polling (Ctrl+C to stop)
curl -sN http://127.0.0.1:8899/events -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN"

# See a tab, not just read it
curl -s http://127.0.0.1:8899/screenshot -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{"tab_id":"page-1"}' | jq -r .result.base64 | base64 -d > tab.png

# Wait for it to load, then read it with its links
curl -s http://127.0.0.1:8899/wait -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{"tab_id":"page-1"}'
curl -s http://127.0.0.1:8899/read_tab -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{"tab_id":"page-1","links":true}'
# {"ok":true,"result":{"tab_id":"page-1","account_id":"…","url":"https://example.com/","title":"…","text":"…","truncated":false,"links":[…]}}
```
