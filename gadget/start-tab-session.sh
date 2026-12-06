#!/usr/bin/env bash
# Explicit user launch. Existing Muse data remain local to the same app.
set -euo pipefail
umask 077
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
python="$data/muse-client-gadget-venv/bin/python"
test -x "$python"
notify_error(){
  printf '%s\n' "$1" >&2
  if [[ ! -t 2 ]] && command -v zenity >/dev/null; then
    zenity --error --no-markup --title="Muse Share Tab" --text="$1" 2>/dev/null || true
  fi
}
if ! gate=$("$python" "$root/gadget/muse_browser.py" check-tab 2>&1); then
  notify_error "$gate"
  exit 1
fi
export MUSE_CLIENT_GADGET=tab-session GDK_BACKEND=wayland LD_LIBRARY_PATH=/usr/lib
: "${XDG_RUNTIME_DIR:?Run in your desktop session}"
exec 9>"$XDG_RUNTIME_DIR/muse-client-tab-session.lock"
flock -n 9 || { echo "A Muse sharing window is already open." >&2; exit 1; }
if pgrep -u "$(id -u)" -x muse-client >/dev/null; then
  notify_error "Close the existing Muse window or public proof before sharing a tab."
  exit 1
fi
"$root/src-tauri/target/debug/muse-client" &
app=$!
cleanup(){ kill "${adapter:-$app}" "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; }
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
socket="$XDG_RUNTIME_DIR/muse-client-gadget/browser-$app.sock"
for ((i=0;i<100;i++)); do
  [[ -S "$socket" ]] && break
  kill -0 "$app" 2>/dev/null || exit 1
  sleep .1
done
[[ -S "$socket" ]]
"$python" "$root/gadget/muse_browser.py" serve-tab "$socket" &
adapter=$!
wait -n "$app" "$adapter"
