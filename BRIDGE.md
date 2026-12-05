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

## Tabs

Every account has a **chat tab** (its muse.ai webview; its `tab_id` is the
account id) and any number of **page tabs** (`tab_id` like `page-3`). Page
tabs share the account's profile, so they are signed in wherever the account
is.

**Muse never navigates an existing tab.** This is a safeguard, not a
default: `/navigate` (with or without `tab_id`) and `/open_tab` always create
a **new page tab** in the account, placed **directly below the tab the
account's pane was showing** (usually the chat), and show it there. The tab
it came from keeps its URL, scroll and state, and stays right above the new
one, so the user can click back to it. `tab_id` only picks the account; the
URL never loads into that tab. Each account has its own tab order: a tab is
only ever created in the account asked for. If the user has taken over the
tab on screen, the new tab opens in the background (marked *new*) instead.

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
| `/navigate` | `{"url": "example.com", "account_id"?, "tab_id"?}`: always opens a **new page tab** directly below the tab on screen and shows it (`tab_id` only names the account). Bare domains get `https://`. | `{"tab_id", "account_id", "url", "opened": true, "below_tab_id", "shown"}` |
| `/open_tab` | same as `/navigate` | same as `/navigate` |
| `/list_tabs` | `{}` | `{"tabs": [{"tab_id", "kind": "chat"\|"page", "account_id", "url", "title", "working", "takeover", "muse_here", "shown", "by_muse", "unseen", "attention"}]}` |
| `/close_tab` | `{"tab_id"}` (page tabs only) | `{"tab_id", "closed": true}` |
| `/wait` | `{"tab_id"?, "selector"?, "text"?, "timeout_ms"?: 10000}` (max 30000) | `{"tab_id", "url", "title", "ready", "found"?, "waited_ms"}` |
| `/attention` | `{"message", "tab_id"?, "account_id"?}` | `{"tab_id", "account_id"}` |
| `/read_tab` | `{"tab_id"?, "account_id"?, "max_chars"?: 20000, "links"?: false}` (max 200000) | `{"tab_id", "account_id", "url", "title", "text", "truncated", "links"?}`. `text` is the page's visible `innerText`. |
| `/get_active_tab` | `{}` | `{"account_id", "shown_tab_id", "url", "title", "visible_ids": [...], "account_ids": [...], "takeover_ids": [...]}` (`url`/`title` are the chat's) |
| `/click` | `{"selector"?: "css", "text"?: "Sign in", "tab_id"?, "account_id"?}`, one of `selector` or `text` | `{"tab_id", "account_id", "clicked": {"tag", "text"}}`; in a chat tab, a link to another page returns the `/navigate` result for a new tab instead |
| `/type` | `{"text": "...", "selector"?, "append"?: false, "submit"?: false, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "typed": {"tag", "text"}, "submitted"}` |
| `/scroll` | `{"direction"?: "down"\|"up"\|"top"\|"bottom", "pixels"?: 600, "tab_id"?, "account_id"?}` | `{"tab_id", "account_id", "scroll_y", "scroll_height"}` |
| `/back`, `/forward`, `/reload` | `{"tab_id"?, "account_id"?}`; page tabs only (400 on a chat tab) | `{"tab_id", "account_id"}` |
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
- **wait:** polls every 300 ms until the page has finished loading and, if
  given, `selector` matches an element or `text` appears in the page. Use it
  after `/navigate` or a click that loads a page, instead of sleeping. It
  times out with 400. The bridge handles one request at a time, so a long
  wait delays other calls.
- **read_tab links:** with `"links": true`, also returns up to 200 visible
  links as `[{"text", "href"}]`.
- **attention:** "Muse needs you". Marks the tab in amber in the sidebar and
  tab strip with the message (up to 300 characters) and sends a desktop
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
## User takeover

The sidebar's **Tabs** panel shows each account's chat and page tabs, which one Muse used
last ("Muse is here"), and "Muse is working" for 5 seconds after each bridge
action on a tab. The user can press **Take over** on a tab to work in it
themselves, then **Done** to hand it back.

While a tab is taken over, the bridge **rejects** every action that targets it
(`read_tab`, `click`, `type`, `scroll`, `back`, `forward`, `reload`, `wait`,
`close_tab`) with HTTP 409. (`/navigate` never acts on an existing tab; see
Tabs.)

```json
{"ok": false, "error": "tab is in user takeover"}
```

- Nothing is run and nothing is queued. After the user presses Done, re-issue
  the action you still need.
- Other tabs are unaffected: you can keep working in a different account by
  passing its `account_id`.
- **Take over all** also stops Muse opening new tabs (`/navigate` and
  `/open_tab` return 409) until the user presses **Resume all**.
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

# Wait for it to load, then read it with its links
curl -s http://127.0.0.1:8899/wait -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{"tab_id":"page-1"}'
curl -s http://127.0.0.1:8899/read_tab -H "Authorization: Bearer $MUSE_CLIENT_BRIDGE_TOKEN" \
  -H 'Content-Type: application/json' -d '{"tab_id":"page-1","links":true}'
# {"ok":true,"result":{"tab_id":"page-1","account_id":"…","url":"https://example.com/","title":"…","text":"…","truncated":false,"links":[…]}}
```
