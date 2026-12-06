#!/usr/bin/env bash
# Launch a separate opt-in proof session; never change the regular Muse launcher.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
python="${MUSE_GADGET_PYTHON:-${XDG_DATA_HOME:-$HOME/.local/share}/muse-client-gadget-venv/bin/python}"
bin="$root/src-tauri/target/debug/muse-client"
test -x "$python" || { printf '%s\n' 'Install the pinned Gadget SDK first; see gadget/README.md.' >&2; exit 1; }
test -x "$bin" || { printf '%s\n' 'Build the native preview first; see gadget/README.md.' >&2; exit 1; }
: "${XDG_RUNTIME_DIR:?Run within a Linux desktop session}"
# Use throwaway browser profiles, so the proof cannot attach to existing sessions.
preview="$(mktemp -d "$XDG_RUNTIME_DIR/muse-preview.XXXXXX")"
cleanup() {
  if [[ -n ${app_pid:-} ]]; then kill "$app_pid" 2>/dev/null || true; wait "$app_pid" 2>/dev/null || true; fi
  rm -rf -- "$preview"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
gadget_data="${XDG_DATA_HOME:-$HOME/.local/share}"
XDG_DATA_HOME="$preview/data" XDG_CACHE_HOME="$preview/cache" XDG_CONFIG_HOME="$preview/config" \
  MUSE_CLIENT_GADGET=1 GDK_BACKEND=wayland LD_LIBRARY_PATH=/usr/lib "$bin" &
app_pid=$!
ipc="$XDG_RUNTIME_DIR/muse-client-gadget/browser-$app_pid.sock"
for ((i=0;i<60;i++)); do
  [[ -S "$ipc" ]] && break
  kill -0 "$app_pid" 2>/dev/null || { echo 'Muse preview quit before starting.' >&2; exit 1; }
  sleep .1
done
[[ -S "$ipc" ]] || { echo 'Muse proof socket did not start.' >&2; exit 1; }
echo 'In the preview, use Navigate to open https://example.com/ in the selected pane.'
echo 'Leave that pane selected, then press Enter here. Ctrl+C closes this proof session.'
read -r
"$python" "$root/gadget/muse_browser.py" probe "$ipc"
echo 'In your paired Muse chat ask it to call get_active_tab on Muse Client Browser.'
XDG_DATA_HOME="$gadget_data" "$python" "$root/gadget/muse_browser.py" serve "$ipc"
