# Muse Desktop Client — Project Info (Tauri)

A minimal, low-RAM desktop client for Muse. Two or more Muse accounts in one window, with tools the Muse website doesn't have.

## Goal

Very, very minimal and very simple. It should not take much RAM or resources. A small app that stays out of the way and just works.

## Tech stack — Tauri

- **Tauri v2** — Rust backend + web frontend (HTML/JS/React).
- **Why Tauri, not Electron:** Electron bundles a whole Chromium browser, so it eats RAM (hundreds of MB just sitting there). Tauri uses the webview already on the system (WebKit on Linux), so the app is tiny and uses a fraction of the RAM — tens of MB, not hundreds. Small binary, fast startup.
- **Frontend:** HTML/JavaScript (React if we want it). Your existing React skills carry over directly.
- **Backend:** Rust, but only for the thin native layer (window management, webviews, local commands). Most of the app is web tech.

## Core features

### 1. Account switcher
- Sign in to multiple Muse accounts at once (start with two, support more).
- Each account lives in its own isolated session — separate cookies and storage per account (separate WebContext per webview), so they never mix.
- Switch between accounts from the bar at the top, instantly, without logging out.
- Add or remove accounts. Show which account is active.
- Sessions persist — stay logged in across restarts.

### 2. Skills selector
- Choose which skills each Muse can use. A panel that lists the available skills, with a toggle per skill, per account.
- So if you only want a Muse to use certain skills, you turn the others off, and that Muse only works with the ones you picked.
- Note: Muse's skills live server-side, so the exact enforcement mechanism needs a design decision — the client has to communicate the selection into the Muse session (for example by injecting the preference into the session, or through a skills API if Muse exposes one). This is a design point to settle before building this part.

### 3. Whole browser under Muse's control
- Treat the client like a browser that Muse can drive. The webview is not just a viewer — Muse can control it: navigate, click, fill forms, read pages, take actions on the web.
- This is like the Muse for Chrome extension, but built into the client itself, so it works without a separate browser extension.
- The client exposes browser-control commands that Muse can invoke.

### 4. Computer control — no SSH needed
- The app should be able to control your computer: run commands, read/write files, open apps, manage the system.
- **No SSH tunnel needed.** The Tauri app runs on your laptop, so it talks to the OS directly. Tauri's shell and filesystem plugins let it run local commands and manage files. Muse (inside the client) calls the Tauri backend, which runs things locally. That replaces the SSH workaround.
- The SSH tunnel was only needed because the cloud Muse (me) had to reach your laptop from outside. With a local client, the bridge is built in — the app is already on the machine.
- Mechanism: the Tauri backend exposes local operations as commands, and optionally runs a local MCP (Model Context Protocol) server so Muse can call tools like file read/write, shell, and app control.
- If you ever want the cloud Muse to reach the client remotely, that's when you'd need a tunnel (Tailscale/Cloudflare) — but for day-to-day use, the local app handles it.

### 5. Split view (removed 2026-12-19)
- Two Muses side by side was built in Phase 2 and removed to keep the app small: one Muse on screen, switch with the top bar or Ctrl+1..9.

## More ideas

- **Muse to Muse:** one Muse asks the other a question with `ask_muse` and gets the answer back (built 2026-12-19; replaced handoff, inbox, shared notes and tab claims).
- **Keyboard shortcuts:** quick account switch, new chat, jump to a chat.
- **Quick launcher (Ctrl+K):** jump to any chat or account instantly.
- **System tray + notifications:** sit in the tray, notify on replies.
- **Local file attach:** drag and drop files from your computer straight into a chat.
- **Voice input:** talk to Muse from the client.
- **Per-account settings:** different skills, theme, or behaviour per account.
- **Auto-update:** the app updates itself.
- **Offline indicator:** show when you're offline or Muse is unreachable.
- **Minimal UI, dark mode:** keep it clean and dark.
- **Privacy:** all sessions stay local on your machine. No third-party server in the middle.
- **Local MCP server:** expose file system, shell, and apps to Muse as tools, so Muse can do real work on your computer through the client.

## Architecture (short version)

- Tauri v2 app, one window.
- One chat webview per Muse account, showing the app's own chat page (LIGHT-CHAT.md). Each account has its own profile for sign-in and page tabs.
- A bar at the top for the account switcher and navigation.
- Rust backend: window + webview management, local commands (shell, filesystem).
- Frontend: the shell UI (top bar, Now screen, meetings, skills, usage, settings) + the chat page. muse.ai is only loaded to sign in.
- Optional local MCP server for computer-control tools.
- No bundled Chromium. No Electron.

## Roadmap

- **Phase 1 — Core:** two accounts, isolated sessions, account switcher, minimal UI. Get it running and using it daily.
- **Phase 2 — Skills + split view:** skills selector panel, side-by-side split view.
- **Phase 3 — Control:** browser control by Muse, computer control (local commands / MCP server).
- **Phase 4 — Polish:** shortcuts, tray, notifications, auto-update, file attach, voice input.

## Open questions to settle

- How exactly to enforce the skills selection (depends on how Muse exposes skills to the client).
- The exact session-isolation mechanism in Tauri on Linux (separate WebContext per webview — the one fiddly part; Electron does this in one line, Tauri needs a bit more care).
- Frontend: plain HTML/JS or React.
- Whether to run a local MCP server for computer control, or just use Tauri commands.

## Status

- Phase 1 DONE (2026-12-05): sidebar account switcher + one isolated webview per Muse account (own data_directory per account). TypeScript passes; Rust uncompiled.
- Phase 2 DONE (2026-12-05): skills selector (per-account toggles, persisted, injected into the webview session storage) + split view (two accounts side by side).
- Phase 3 DONE (2026-12-05): browser control (navigate/reload/back/forward) and computer control (run_command, read_file, write_file, notify) via Tauri commands. No MCP server; the Tauri commands are the surface.
- Phase 4 DONE (2026-12-05): keyboard shortcuts (Ctrl+1..9, Ctrl+K quick switcher), system tray (Show/Quit), update check (GitHub releases), file attach (drag-drop). Voice input skipped — needs a heavy speech-to-text engine.
- Rust is UNCOMPILED (no cargo check, per the no-heavy-tests instruction). Run `cargo check` or `npm run tauri dev` before trusting the Rust side.
- Third-party Muse Desktop app (xusofty-cyber/muse-ai-Desktop) was installed and removed on 2026-12-05 — we're building our own instead.

## Status (December 2026)

Built and checked with `cargo check`, `cargo test` and `tsc`:

- **Lighter:** accounts load on first use; idle page tabs sleep after 10
  minutes and wake on demand; page tabs come back after a restart.
- **Smoother:** commands run asynchronously with a timeout and output cap;
  the bridge serves requests in parallel; the shell is split into small
  components (`src/components`).
- **Desktop:** cross-platform notifications, a tray icon that toggles the
  window and shows a red dot when something is waiting, Ctrl+Shift+M to
  show or hide from anywhere, and a CSP for the shell.
- **Bridge:** removed 2026-12-19 (the localhost SSH bridge, its two-agent
  endpoints, plugins and the gadget proof). Muse reaches the app through
  muse-app blocks in the chat and the relay.

Still open: screenshots on macOS and Windows, auto-update.
- **Chat:** attachments (pick, paste, drop), in-app PDF viewer, live status and
  tool steps, skill and tool mentions, stop, new/rename/delete/search chats,
  and Muse using the app from the chat (see LIGHT-CHAT.md). Tools screen
  removed; Skills is one list. (The Tasks screen was removed on 2026-12-14.)

## Updating

**Settings → Check for updates** fetches `main` from GitHub into the app's cache
folder (`update/`), builds it there and puts the new program where the running
one is, keeping the old one beside it as `muse-client.before-<commit>`. Then
**Restart now**. It needs `git`, `npm`, `cargo` and `cmake`, and works on Linux.

It only moves forward: `main` must contain the commit the running app was built
from, so work that was not pushed is never replaced. A build made from
uncommitted changes asks before replacing itself. `main` is trusted as is:
whatever is there gets built and run.

## Cleanup (2026-12-19)

Removed to keep the app small: split view, the localhost SSH bridge, the
Gadget proof, plugins, the Shared screen (notes, inbox, handoff, tab claims,
"Send to"), the Ask Muse dialog, the chat usage meter and token estimates,
and the muse-ui generated-interface engine. Kept and added: HTML widgets with
saved state, list widgets, file previews that open in the side panel, code
highlighting with an isolated Run button, `ask_muse` between two Muses, and a
curated set of bundled skills.
