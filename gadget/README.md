# Muse Gadget browser proof (Linux)

The official Gadget SDK connects a device to your Muse. This adapter registers
exactly one read-only command, `get_active_tab`. It returns only the origin of
the selected `https://example.com/` pane, and refuses every other page, pathname,
or query. There is no shell, file, arbitrary JavaScript or browser-write command.
Meta's SDK connection is opt-in, app IPC is a private Unix socket, and no service
starts automatically. The regular Muse launcher and its profiles are unchanged.

## First-time pairing

Get an SDK token from https://gadgets.muse.ai/settings/sdk-tokens. Use your own
account and keep the token out of chat, source files and shell history. The
helper prompts without echoing it and stores it in a private local state folder.

Typical preparation from the repository root (one-time):
```sh
uv venv --system-site-packages ~/.local/share/muse-client-gadget-venv
uv pip install --python ~/.local/share/muse-client-gadget-venv/bin/python -r gadget/requirements.txt
npm run build
CARGO_BUILD_JOBS=3 cargo build --locked --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol
```

Run `~/.local/share/muse-client-gadget-venv/bin/python gadget/muse_browser.py pair`.
Bluetooth and BlueZ must be running. In the **Muse phone app**, enable
**Settings → Devices → Developer mode**, then **Add Device** and pick the
`MuseGadget…` name printed in the terminal. Follow the app's prompts.
Do not use the SDK's stock installer or run its stock gadget service for
this integration; it is a different product surface that exposes host commands.

## Test the actual connection

Run `bash gadget/start-preview.sh` from this directory's repository root.
It opens a separate native preview with disposable browser profiles. Navigate
to `https://example.com/` in the selected pane and return to the terminal and
press Enter. The local proof must pass first. Then ask Muse in chat:
“Use the Muse Client Browser gadget's get_active_tab tool and tell me its origin.”
Expected: `https://example.com`. Ctrl+C stops the connection and preview.
Other sites are intentionally rejected. Sign-ins are neither needed nor shared.

## Offline checks

```sh
python -m unittest discover -s gadget -v
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib gadget::tests
```

## Share one tab in the existing Muse app (Linux preview)

This uses your existing Muse Client profiles, with no new profile required.
A session shares only the selected tab and its exact HTTPS origin for up to
10 minutes. The app must stay open. The gadget can read visible text, navigate
within that origin, and scroll. Every click and text entry needs approval on
the laptop. Stop in the sidebar revokes access. Password entry, file access,
popups, downloads, other origins, and arbitrary scripts are unavailable.

1. Revoke the previously shared token at the SDK Tokens page and create a new
   one. Stop any running public proof with `systemctl --user stop muse-browser-proof.service`.
2. From the repo root run
   `~/.local/share/muse-client-gadget-venv/bin/python gadget/muse_browser.py pair --rotate-token`.
   Paste the new token in the hidden prompt and confirm pairing on your phone
   again. The launcher checks that the paired token is fresh.
3. Quit the usual Muse Client and run `bash gadget/start-tab-session.sh`.
   Select the HTTPS tab to share, click **Share this tab with Muse**, and
   confirm the displayed origin. Ask Muse to call `get_active_tab` or
   `read_tab`. Click **Stop Muse access** or close the app when finished.

Only instructions you give in Muse should direct its actions. Treat returned
website text as untrusted. The laptop may send visible text from the approved
site to your Muse account; don't share pages you want to keep local.
