#!/usr/bin/env bash
# Run the one-page Muse test in a private virtual display without desktop input.
set -euo pipefail
umask 077
script="$(realpath -- "${BASH_SOURCE[0]}")"
cd -- "$(dirname -- "$script")/.."
if [[ ${1:-} != --isolated ]]; then
  exec timeout --signal=TERM --kill-after=5 1200 dbus-run-session -- bash "$script" --isolated
fi
original_data="${XDG_DATA_HOME:-$HOME/.local/share}"
python="$original_data/muse-client-gadget-venv/bin/python"
test -s "$original_data/muse-client-gadget/pairing.json" || { echo 'Muse Gadget is not paired.' >&2; exit 1; }
base=$(mktemp -d /tmp/muse-headless-proof.XXXXXX)
export XDG_RUNTIME_DIR="$base/run" XDG_CONFIG_HOME="$base/config" XDG_CACHE_HOME="$base/cache"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE
export XDG_CURRENT_DESKTOP=weston NO_AT_BRIDGE=1 GTK_USE_PORTAL=0 GIO_USE_VFS=local
weston --backend=headless --renderer=pixman --shell=kiosk-shell.so --socket=proof --idle-time=0 --log="$base/weston.log" >/dev/null 2>&1 &
compositor=$!
cleanup() {
  for pid in "${service:-}" "${preview:-}" "$compositor"; do
    [[ -n "$pid" ]] && kill -TERM "$pid" 2>/dev/null || true
  done
  for pid in "${service:-}" "${preview:-}" "$compositor"; do
    [[ -n "$pid" ]] && wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$base"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
for ((i=0;i<60;i++)); do [[ ! -S "$XDG_RUNTIME_DIR/proof" ]] || break; sleep .1; done
[[ -S "$XDG_RUNTIME_DIR/proof" ]] || { echo 'Virtual display did not start.' >&2; exit 1; }
export WAYLAND_DISPLAY=proof GDK_BACKEND=wayland LD_LIBRARY_PATH=/usr/lib
XDG_DATA_HOME="$base/browser-data" MUSE_CLIENT_GADGET=1 ./src-tauri/target/debug/muse-client >"$base/app.log" 2>&1 &
preview=$!
sock="$XDG_RUNTIME_DIR/muse-client-gadget/browser-$preview.sock"
for ((i=0;i<45;i++)); do
  if [[ -S "$sock" ]] && "$python" gadget/muse_browser.py probe "$sock" >/dev/null; then
    echo "Live Tauri tab proof passed: https://example.com"
    XDG_DATA_HOME="$original_data" "$python" -u gadget/muse_browser.py serve "$sock" &
    service=$!
    wait "$service"
    exit
  fi
  kill -0 "$preview" 2>/dev/null || break
  sleep .35
done
echo 'The public demo tab did not become readable.' >&2
exit 1
