#!/bin/sh
set -eu

REPO="Aayush0966/muse-client"
APP_NAME="muse-client"
DISPLAY_NAME="Muse"
VERSION="${MUSE_VERSION:-latest}"
BIN_DIR="${MUSE_BIN_DIR:-$HOME/.local/bin}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_HOME/$APP_NAME"
ICON_DIR="$DATA_HOME/icons/hicolor/128x128/apps"
DESKTOP_DIR="$DATA_HOME/applications"

status() {
  printf '%s\n' ">>> $*"
}

error() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || error "Required command not found: $1"
}

OS="$(uname -s)"
case "$OS" in
  Linux) ;;
  *) error "Unsupported OS: $OS. Download a release from https://github.com/$REPO/releases" ;;
esac

ARCH_RAW="$(uname -m)"
case "$ARCH_RAW" in
  x86_64|amd64) ARCH_PAT="amd64|x86_64" ;;
  aarch64|arm64) ARCH_PAT="arm64|aarch64" ;;
  *) error "Unsupported architecture: $ARCH_RAW" ;;
esac

for cmd in curl mktemp chmod mkdir ln mv rm grep sed head; do
  need_cmd "$cmd"
done

if [ "$VERSION" != "latest" ]; then
  case "$VERSION" in
    v*) ;;
    *) VERSION="v$VERSION" ;;
  esac
fi

resolve_url_from_api() {
  if [ "$VERSION" = "latest" ]; then
    api_url="https://api.github.com/repos/$REPO/releases/latest"
  else
    api_url="https://api.github.com/repos/$REPO/releases/tags/$VERSION"
  fi

  json="$(curl -fsSL "$api_url" 2>/dev/null || true)"
  [ -n "$json" ] || return 1

  printf '%s\n' "$json" \
    | grep -o '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]*\.AppImage"' 2>/dev/null \
    | sed 's/.*"browser_download_url"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/' \
    | grep -E "($ARCH_PAT)" 2>/dev/null \
    | head -n 1 || true
}

resolve_url_from_html() {
  if [ "$VERSION" = "latest" ]; then
    effective="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" 2>/dev/null || true)"
    tag="${effective##*/}"
    case "$tag" in
      ""|releases|latest) return 1 ;;
    esac
  else
    tag="$VERSION"
  fi

  html="$(curl -fsSL "https://github.com/$REPO/releases/expanded_assets/$tag" 2>/dev/null || true)"
  [ -n "$html" ] || return 1

  rel_path="$(printf '%s\n' "$html" \
    | grep -o "href=\"/$REPO/releases/download/[^\"]*\.AppImage\"" 2>/dev/null \
    | sed 's/^href="//; s/"$//' \
    | grep -E "($ARCH_PAT)" 2>/dev/null \
    | head -n 1 || true)"

  [ -n "$rel_path" ] || return 1
  printf 'https://github.com%s\n' "$rel_path"
}

status "Finding $DISPLAY_NAME AppImage ($VERSION, $ARCH_RAW)..."
APPIMAGE_URL="$(resolve_url_from_api || true)"
if [ -z "$APPIMAGE_URL" ]; then
  APPIMAGE_URL="$(resolve_url_from_html || true)"
fi
[ -n "$APPIMAGE_URL" ] || error "No AppImage found for $ARCH_RAW ($VERSION) at https://github.com/$REPO/releases"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

TMP_APPIMAGE="$TMP_DIR/$APP_NAME.AppImage"
status "Downloading $APPIMAGE_URL"
curl -fL --progress-bar "$APPIMAGE_URL" -o "$TMP_APPIMAGE"
chmod +x "$TMP_APPIMAGE"

mkdir -p "$APP_DIR" "$BIN_DIR" "$ICON_DIR" "$DESKTOP_DIR"
TARGET_APPIMAGE="$APP_DIR/$APP_NAME.AppImage"
mv -f "$TMP_APPIMAGE" "$TARGET_APPIMAGE"
ln -sf "$TARGET_APPIMAGE" "$BIN_DIR/$APP_NAME"

ICON_URL="https://raw.githubusercontent.com/$REPO/main/src-tauri/icons/128x128.png"
if curl -fsSL "$ICON_URL" -o "$TMP_DIR/$APP_NAME.png" 2>/dev/null; then
  mv -f "$TMP_DIR/$APP_NAME.png" "$ICON_DIR/$APP_NAME.png"
fi

cat > "$DESKTOP_DIR/$APP_NAME.desktop" <<EOF
[Desktop Entry]
Name=$DISPLAY_NAME
Comment=$DISPLAY_NAME Desktop Client
Exec="$BIN_DIR/$APP_NAME" %U
Icon=$APP_NAME
Type=Application
Categories=Network;Utility;
StartupWMClass=$APP_NAME
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
fi

status "Installed $DISPLAY_NAME to $TARGET_APPIMAGE"
status "Launcher linked at $BIN_DIR/$APP_NAME"

case ":${PATH:-}:" in
  *":$BIN_DIR:"*) ;;
  *)
    printf '\nNote: %s is not in PATH. Add it with:\n  export PATH="%s:$PATH"\n' "$BIN_DIR" "$BIN_DIR"
    ;;
esac

if command -v ldconfig >/dev/null 2>&1 && ! ldconfig -p 2>/dev/null | grep -q 'libfuse\.so\.2'; then
  printf '\nNote: libfuse2 not detected. If the AppImage fails to start, install fuse2 or run with APPIMAGE_EXTRACT_AND_RUN=1.\n'
fi
