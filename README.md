# Muse Client

## Install (Linux)

```sh
curl -fsSL https://raw.githubusercontent.com/Aayush0966/muse-client/main/install.sh | sh
```

Installs the prebuilt `muse-client` binary to `/usr/local/bin/muse-client` along with its desktop entry and icon under `/usr/local/share` (prompts for `sudo` if needed).

Optional environment variables:
- `MUSE_VERSION=v0.1.1` to install a specific release tag (defaults to `latest`)
- `MUSE_PREFIX=/usr/local` to change the install prefix (e.g. `MUSE_PREFIX="$HOME/.local"` for a user-local install)
- `MUSE_BIN_DIR="$MUSE_PREFIX/bin"` to override the binary directory

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-analyzer)
