# Light chat

An account can talk to its Muse directly instead of loading muse.ai in a
webview. The Rust side (`src-tauri/src/gateway/`) speaks the same private
protocol the website uses, worked out by
[nikships/muse-cli](https://github.com/nikships/muse-cli) (MIT), and a small
page (`chat.html`, `src/chat/`) shows the conversation. Tabs, accounts, the
bridge and the tool and skill library work as before.

**Know the risk.** This is not a supported API. Muse can change it without
notice, and using it may not be allowed by Muse's terms. The website view stays
available for every account.

## Try it

1. Sign in to muse.ai in the account's tab as usual (or in Firefox, LibreWolf
   or Zen).
2. Settings, **Light chat**: pick where to borrow the login from and press
   **Use light chat**. The app checks it can connect before switching.
3. Send a message. The reply should appear in the chat. To check the extras,
   ask: *"Ask me to pick Red or Blue with quick-reply buttons."* Tapping a
   button sends the answer.
4. Skills screen: **Add** copies a skill to `.agents/skills/muse-client-<name>/`
   on your Muse's computer; **Send** tells Muse to use it.
5. To go back: Settings, **Use website** (keeps the login) or **Sign out**
   (deletes it).

## Memory

On Linux the light chats run in the interface's own WebKit process, and
WebKit's DMABUF renderer is switched off while any account uses the light chat
(set `WEBKIT_DISABLE_DMABUF_RENDERER` yourself to override). The second part
takes effect at the next start, so **restart the app after switching**.

Measured on build 37e8bb2, two light chats side by side with real history, on a
hidden test display:

| | Sum of `ps` RSS | Shared memory counted once (PSS) |
|---|---|---|
| Just opened | 455 MB | 261 MB |
| After scrolling both chats through | 430 MB | 233 MB |

The website view was 1.43 GB for two chats. Page tabs you open add their own
process, and so does any account left on the website view. To measure yours:

```sh
ps -eo rss=,args= | awk '/muse-client|WebKit(Web|Network)Process/ && !/awk/ {kb+=$1; n++} END {printf "%d processes, %.0f MB\n", n, kb/1024}'
```

Close other WebKitGTK apps first, or they are counted too.

## What is stored

`~/.config/muse-client/accounts/<account>/` holds `cookies.txt` (your muse.ai
login, readable only by you) and `chat.json`. Only muse.ai cookies are copied.
**Sign out** or removing the account deletes the folder.

## When something breaks

Errors name the gateway method and what the server said, for example
`chat.history failed (HTTP 400): …`. Compare that method in `routes.json` with
a fresh muse.ai web bundle (muse-cli's `scripts/extract_routes.py`). Any method
can be called from the interface's console:

```js
await window.__TAURI_INTERNALS__.invoke("gateway_raw", { account, method: "identity", params: {} })
```

With a login saved, these check the real gateway without the app:

```sh
cd src-tauri
export MUSE_LIVE_JAR=~/.config/muse-client/accounts/<account>/cookies.txt
cargo test live_history -- --ignored --nocapture   # event shapes only
cargo test live_send -- --ignored --nocapture      # sends one real message
```
