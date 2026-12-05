# Muse client local bridge

A small HTTP server inside the Tauri app that exposes the app's browser actions as JSON, so an agent with SSH access to the laptop
can drive the Muse webviews with `curl`.

- **Address:** `http://127.0.0.1:8899`. The bridge binds to 127.0.0.1 only. Set MUSE_CLIENT_BRIDGE_PORT to choose another port (1024–65535), and use that port in the examples.
- **Reach it:** only from the laptop itself, so in practice over SSH
  (`ssh laptop 'curl ...'`, or `ssh -L 8899:127.0.0.1:8899 laptop`).
- **Auth and lifecycle:** start Muse with a randomly generated 64-character
  hexadecimal MUSE_CLIENT_BRIDGE_TOKEN. The bridge is off without it.
  Requests must send the same token as a Bearer credential.
  The bridge stops when Muse quits. Check the sidebar for listening status.
  Treat the token as access to your Muse webviews, including signed-in pages.
  Keep it private and do not publish or forward the port.
- **Scope:** shell, file access and OS notifications are not exposed through HTTP.
- **Cost:** one thread blocked in `accept()`, so no CPU when idle. It adds no
  dependencies and does no polling. Requests are handled one at a time.

## Request rules

Every request must send an Authorization: Bearer header containing the bridge token, and must:

- be `POST`,
- send `Content-Type: application/json`,
- send `Host: 127.0.0.1:8899` or `localhost:8899` (curl does this already),
- **not** send `Origin` or any `Sec-Fetch-*` header.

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
| 403 | Rejected by the rules above |
| 404 | Unknown endpoint, unknown account, or no active account |
| 405 | Method other than POST |
| 409 | The tab is in user takeover (see [User takeover](#user-takeover)) |
| 413 | Body too large |

## Targeting

Browser endpoints act on the **active** account's webview: the one the sidebar
has selected, or the left pane in split view. Pass `"account_id": "<id>"` to act
on another account instead. If that account has no webview, the bridge returns
404 with `account <id> has no webview`. Use `get_active_tab` to list account ids.

## Endpoints

In the table below, "Request" lists the JSON body fields; `?` marks an optional
field. Every response is wrapped as `{"ok":true,"result":...}`.

| Path | Request | `result` |
|------|---------|----------|
| `/navigate` | `{"url": "example.com", "account_id"?}`. Bare domains get `https://`. | `{"account_id", "navigation_requested": true}` |
| `/read_tab` | `{"account_id"?, "max_chars"?: 20000}` (max 200000) | `{"account_id", "url", "title", "text", "truncated"}`. `text` is the page's visible `innerText`. |
| `/get_active_tab` | `{}` | `{"account_id", "url", "title", "visible_ids": [...], "account_ids": [...], "takeover_ids": [...]}` |
| `/click` | `{"selector"?: "css", "text"?: "Sign in", "account_id"?}`, one of `selector` or `text` | `{"account_id", "clicked": {"tag", "text"}}` |
| `/type` | `{"text": "...", "selector"?, "append"?: false, "submit"?: false, "account_id"?}` | `{"account_id", "typed": {"tag", "text"}, "submitted"}` |
| `/scroll` | `{"direction"?: "down"\|"up"\|"top"\|"bottom", "pixels"?: 600, "account_id"?}` | `{"account_id", "scroll_y", "scroll_height"}` |
| `/back`, `/forward`, `/reload` | `{"account_id"?}` | `{"account_id"}` |
| `/set_visible_accounts` | `{"ids": ["<id>"]}` for single view, or `{"ids": ["<id>", "<id>"]}` for split view | `{"visible_ids": [...]}` |

### Endpoint details

- **click:** `selector` uses `document.querySelector`. `text` matches visible
  links, buttons, tabs, menu items and labels: an exact match on visible text,
  `aria-label` or value wins, otherwise the first one containing the text.
  Matching ignores case.
- **type:** targets the `selector` element if given, otherwise the focused
  element. It works on `input`, `textarea` and `contenteditable` elements. It
  replaces the existing value unless `append` is true. With `submit: true` it
  also presses Enter and submits the element's form.
- **scroll:** `pixels` scrolls by that many pixels. Positive scrolls down, and
  `direction: "up"` makes it negative. With no `pixels`, it scrolls 80% of the
  viewport. `top` and `bottom` jump to either end of the page.
- **Page actions:** `read_tab`, `click`, `type`, `scroll` and the title in
  `get_active_tab` work by calling one fixed, bundled helper
  (`src-tauri/src/bridge.js`) with JSON arguments. No endpoint runs
  caller-supplied JavaScript. A page that is still loading may time out after
  5 seconds; retry.
- **set_visible_accounts:** the sidebar follows the change (active account and
  split toggle). In split view the shell always places the next account in the
  list beside the active one. If you ask for a different second account, the
  shell may replace it.
## User takeover

The sidebar's **Tabs** panel shows each account's tab, which one Muse used
last ("Muse is here"), and "Muse is working" for 5 seconds after each bridge
action on a tab. The user can press **Take over** on a tab to work in it
themselves, then **Done** to hand it back.

While a tab is taken over, the bridge **rejects** every action that targets it
(`navigate`, `read_tab`, `click`, `type`, `scroll`, `back`, `forward`,
`reload`) with HTTP 409:

```json
{"ok": false, "error": "tab is in user takeover"}
```

- Nothing is run and nothing is queued. After the user presses Done, re-issue
  the action you still need.
- Other tabs are unaffected: you can keep working in a different account by
  passing its `account_id`.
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
# Go to a URL in the active account
curl -s http://127.0.0.1:8899/navigate \
  -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"url":"https://muse.ai"}'
# {"ok":true,"result":{"account_id":"…","navigation_requested":true}}

# Read the active tab
curl -s http://127.0.0.1:8899/read_tab \
  -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{}'
# {"ok":true,"result":{"account_id":"…","url":"https://muse.ai/","title":"…","text":"…","truncated":false}}
```
