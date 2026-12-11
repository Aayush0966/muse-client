#!/bin/sh
set -eu

REPO="Aayush0966/muse-client"
APP_NAME="muse-client"
DISPLAY_NAME="Muse"
VERSION="${MUSE_VERSION:-latest}"
PREFIX="${MUSE_PREFIX:-/usr/local}"
BIN_DIR="${MUSE_BIN_DIR:-$PREFIX/bin}"
SHARE_DIR="$PREFIX/share"
ICON_DIR="$SHARE_DIR/icons/hicolor/128x128/apps"
DESKTOP_DIR="$SHARE_DIR/applications"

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

can_write_dir() {
  d="$1"
  while [ ! -e "$d" ]; do
    parent="${d%/*}"
    [ -n "$parent" ] || parent="/"
    [ "$parent" = "$d" ] && break
    d="$parent"
  done
  [ -d "$d" ] && [ -w "$d" ]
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

for cmd in curl mktemp chmod rm grep sed head tar install id find; do
  need_cmd "$cmd"
done

if [ "$VERSION" != "latest" ]; then
  case "$VERSION" in
    v*) ;;
    *) VERSION="v$VERSION" ;;
  esac
fi

RELEASE_JSON=""
EXPANDED_HTML=""

fetch_release_json() {
  [ -n "$RELEASE_JSON" ] && return 0
  if [ "$VERSION" = "latest" ]; then
    api_url="https://api.github.com/repos/$REPO/releases/latest"
  else
    api_url="https://api.github.com/repos/$REPO/releases/tags/$VERSION"
  fi
  RELEASE_JSON="$(curl -fsSL "$api_url" 2>/dev/null || true)"
}

fetch_expanded_html() {
  [ -n "$EXPANDED_HTML" ] && return 0
  if [ "$VERSION" = "latest" ]; then
    effective="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" 2>/dev/null || true)"
    tag="${effective##*/}"
    case "$tag" in
      ""|releases|latest) return 1 ;;
    esac
  else
    tag="$VERSION"
  fi
  EXPANDED_HTML="$(curl -fsSL "https://github.com/$REPO/releases/expanded_assets/$tag" 2>/dev/null || true)"
}

resolve_url_from_api() {
  ext_pat="$1"
  fetch_release_json
  [ -n "$RELEASE_JSON" ] || return 1

  printf '%s\n' "$RELEASE_JSON" \
    | grep -o "\"browser_download_url\"[[:space:]]*:[[:space:]]*\"[^\"]*\\.$ext_pat\"" 2>/dev/null \
    | sed 's/.*"browser_download_url"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/' \
    | grep -E "($ARCH_PAT)" 2>/dev/null \
    | head -n 1 || true
}

resolve_url_from_html() {
  ext_pat="$1"
  fetch_expanded_html || return 1
  [ -n "$EXPANDED_HTML" ] || return 1

  rel_path="$(printf '%s\n' "$EXPANDED_HTML" \
    | grep -o "href=\"/$REPO/releases/download/[^\"]*\\.$ext_pat\"" 2>/dev/null \
    | sed 's/^href="//; s/"$//' \
    | grep -E "($ARCH_PAT)" 2>/dev/null \
    | head -n 1 || true)"

  [ -n "$rel_path" ] || return 1
  printf 'https://github.com%s\n' "$rel_path"
}

resolve_asset_url() {
  url="$(resolve_url_from_api "$1" || true)"
  if [ -z "$url" ]; then
    url="$(resolve_url_from_html "$1" || true)"
  fi
  printf '%s\n' "$url"
}

status "Finding $DISPLAY_NAME binary ($VERSION, $ARCH_RAW)..."
fetch_release_json
ASSET_KIND="tarball"
ASSET_URL="$(resolve_asset_url "tar\\.gz")"
if [ -z "$ASSET_URL" ]; then
  ASSET_KIND="appimage"
  ASSET_URL="$(resolve_asset_url "AppImage")"
fi
[ -n "$ASSET_URL" ] || error "No Linux binary or AppImage found for $ARCH_RAW ($VERSION) at https://github.com/$REPO/releases"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

if [ "$ASSET_KIND" = "tarball" ]; then
  TMP_ARCHIVE="$TMP_DIR/$APP_NAME.tar.gz"
  status "Downloading $ASSET_URL"
  curl -fL --progress-bar "$ASSET_URL" -o "$TMP_ARCHIVE"
  tar -xzf "$TMP_ARCHIVE" -C "$TMP_DIR"
else
  TMP_APPIMAGE="$TMP_DIR/$APP_NAME.AppImage"
  status "Downloading $ASSET_URL"
  curl -fL --progress-bar "$ASSET_URL" -o "$TMP_APPIMAGE"
  chmod +x "$TMP_APPIMAGE"
  status "Extracting binary from AppImage..."
  (cd "$TMP_DIR" && "./$APP_NAME.AppImage" --appimage-extract >/dev/null)
fi

BIN_SRC=""
if [ -f "$TMP_DIR/$APP_NAME" ]; then
  BIN_SRC="$TMP_DIR/$APP_NAME"
elif [ -f "$TMP_DIR/squashfs-root/usr/bin/$APP_NAME" ]; then
  BIN_SRC="$TMP_DIR/squashfs-root/usr/bin/$APP_NAME"
else
  BIN_SRC="$(find "$TMP_DIR" -type f -name "$APP_NAME" | head -n 1 || true)"
fi
[ -n "$BIN_SRC" ] && [ -f "$BIN_SRC" ] || error "Extracted archive did not contain $APP_NAME binary"

ICON_URL="https://raw.githubusercontent.com/$REPO/main/src-tauri/icons/128x128.png"
ICON_SRC=""
if curl -fsSL "$ICON_URL" -o "$TMP_DIR/$APP_NAME.png" 2>/dev/null; then
  ICON_SRC="$TMP_DIR/$APP_NAME.png"
elif [ -f "$TMP_DIR/squashfs-root/usr/share/icons/hicolor/128x128/apps/$APP_NAME.png" ]; then
  ICON_SRC="$TMP_DIR/squashfs-root/usr/share/icons/hicolor/128x128/apps/$APP_NAME.png"
fi

cat > "$TMP_DIR/$APP_NAME.desktop" <<EOF
[Desktop Entry]
Name=$DISPLAY_NAME
Comment=$DISPLAY_NAME Desktop Client
Exec=$BIN_DIR/$APP_NAME %U
Icon=$APP_NAME
Type=Application
Categories=Network;Utility;
StartupWMClass=$APP_NAME
EOF

SUDO=""
if [ "$(id -u)" -ne 0 ]; then
  if ! can_write_dir "$BIN_DIR" || ! can_write_dir "$ICON_DIR" || ! can_write_dir "$DESKTOP_DIR"; then
    if command -v sudo >/dev/null 2>&1; then
      SUDO="sudo"
    elif command -v doas >/dev/null 2>&1; then
      SUDO="doas"
    else
      error "Root privileges required to install to $PREFIX (run as root or set MUSE_PREFIX=\$HOME/.local)"
    fi
  fi
fi

status "Installing $DISPLAY_NAME to $BIN_DIR/$APP_NAME"
$SUDO install -Dm755 "$BIN_SRC" "$BIN_DIR/$APP_NAME"
if [ -n "$ICON_SRC" ]; then
  $SUDO install -Dm644 "$ICON_SRC" "$ICON_DIR/$APP_NAME.png"
fi
$SUDO install -Dm644 "$TMP_DIR/$APP_NAME.desktop" "$DESKTOP_DIR/$APP_NAME.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  $SUDO update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  $SUDO gtk-update-icon-cache -q -t -f "$SHARE_DIR/icons/hicolor" >/dev/null 2>&1 || true
fi

status "Installed $DISPLAY_NAME binary at $BIN_DIR/$APP_NAME"

RESOLVED_BIN="$(command -v "$APP_NAME" 2>/dev/null || true)"
if [ -n "$RESOLVED_BIN" ] && [ "$RESOLVED_BIN" != "$BIN_DIR/$APP_NAME" ]; then
  printf '\nWarning: %s is shadowed in PATH by %s\n' "$BIN_DIR/$APP_NAME" "$RESOLVED_BIN"
fi

case ":${PATH:-}:" in
  *":$BIN_DIR:"*) ;;
  *)
    printf '\nNote: %s is not in PATH. Add it with:\n  export PATH="%s:$PATH"\n' "$BIN_DIR" "$BIN_DIR"
    ;;
esac

if command -v ldd >/dev/null 2>&1; then
  MISSING_LIBS="$(ldd "$BIN_DIR/$APP_NAME" 2>/dev/null | grep 'not found' || true)"
  if [ -n "$MISSING_LIBS" ]; then
    printf '\nWarning: missing shared libraries detected:\n%s\n' "$MISSING_LIBS"
  fi
fi
