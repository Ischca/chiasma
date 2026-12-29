#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$ROOT_DIR"

PROFILE="release"
SERVER_ONLY=0
DEV_PREVIEW=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug) PROFILE="debug" ;;
    --dev-preview) PROFILE="debug"; DEV_PREVIEW=1 ;;
    --server-only) SERVER_ONLY=1 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

DEFAULT_TARGET_ROOT="$ROOT_DIR/target"
if [[ "$PROFILE" == debug && "$ROOT_DIR" == *"/.worktrees/"* ]]; then
  MAIN_ROOT="${ROOT_DIR%%/.worktrees/*}"
  if [[ -f "$MAIN_ROOT/Cargo.toml" ]]; then
    DEFAULT_TARGET_ROOT="$MAIN_ROOT/target"
  fi
fi
TARGET_ROOT="${CARGO_TARGET_DIR:-$DEFAULT_TARGET_ROOT}"
[[ "$TARGET_ROOT" == /* ]] || TARGET_ROOT="$ROOT_DIR/$TARGET_ROOT"
export CARGO_TARGET_DIR="$TARGET_ROOT"
TARGET_DIR="$TARGET_ROOT/$PROFILE"
APP_DIR="$TARGET_DIR/Chiasma.app"
if [[ "$DEV_PREVIEW" -eq 1 ]]; then
  APP_DIR="$ROOT_DIR/target/dev-preview/Chiasma.app"
fi
DIST_DIR="$ROOT_DIR/dist"
if [[ "$PROFILE" == debug && "$SERVER_ONLY" -eq 0 ]]; then
  DIST_DIR="$ROOT_DIR/target/chiasma-ui"
fi

echo "[1/4] Building frontend bundle..."
CHIASMA_DIST_DIR="$DIST_DIR" bun run --bun desktop:build
# The checked-in HTML is the Vite entry point. Use the same document with the
# desktop asset names so a fresh checkout can launch without an existing dist.
sed -e 's|lang="en"|lang="ja"|' \
  -e 's|<script type="module" src="/src/main.tsx"></script>|<script src="./bundle.js"></script>|' \
  -e '/<\/head>/i\
    <link rel="stylesheet" href="./bundle.css" />\
' index.html > "$DIST_DIR/index.html.next"
mv "$DIST_DIR/index.html.next" "$DIST_DIR/index.html"

echo "[2/4] Building Rust backend ($PROFILE)..."
if [[ "$PROFILE" == "debug" ]]; then
  cargo build -p agent-kanban-desktop
else
  cargo build --release -p agent-kanban-desktop
fi
if [[ "$SERVER_ONLY" -eq 1 ]]; then
  exit 0
fi
SIGN_IDENTITY="${CHIASMA_CODESIGN_IDENTITY:-$(plutil -extract ChiasmaCodesignIdentity raw "$APP_DIR/Contents/Info.plist" 2>/dev/null || true)}"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
# Notarization requires the hardened runtime and a secure timestamp. Keep local
# builds on --timestamp=none so they stay offline and keep their current behavior.
CODESIGN_FLAGS=(--timestamp=none)
if [[ "${CHIASMA_CODESIGN_HARDENED:-0}" == 1 ]]; then
  if [[ "$SIGN_IDENTITY" == "-" ]]; then
    echo "CHIASMA_CODESIGN_HARDENED=1 requires CHIASMA_CODESIGN_IDENTITY (a Developer ID identity)." >&2
    exit 2
  fi
  CODESIGN_FLAGS=(--timestamp --options runtime --entitlements "$ROOT_DIR/src-tauri/macos-hardened.entitlements")
fi

echo "[3/4] Compiling macOS Cocoa/WKWebView shell ($PROFILE)..."
mkdir -p "$(dirname "$APP_DIR")"
STAGING_DIR="$(mktemp -d "$(dirname "$APP_DIR")/.chiasma-build.XXXXXX")"
trap 'rm -rf "$STAGING_DIR"' EXIT
STAGED_APP="$STAGING_DIR/Chiasma.app"
CONTENTS_DIR="$STAGED_APP/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
SWIFT_FLAGS=(-module-cache-path "$TARGET_ROOT/swift-module-cache" -framework Cocoa -framework WebKit -framework Security)
if [[ "$PROFILE" == "release" ]]; then
  SWIFT_FLAGS+=(-O)
fi
SHELL_SOURCE="$ROOT_DIR/src-tauri/macos_window.swift"
swiftc "${SWIFT_FLAGS[@]}" "$SHELL_SOURCE" -o "$MACOS_DIR/Chiasma"

echo "[4/4] Assembling bundle resources..."
cp "$TARGET_DIR/agent-kanban-desktop" "$MACOS_DIR/agent-kanban-desktop"

mkdir -p "$RESOURCES_DIR/dist"
cp -R "$DIST_DIR/." "$RESOURCES_DIR/dist/"

cp "$ROOT_DIR/src-tauri/icons/icon.icns" "$RESOURCES_DIR/AppIcon.icns"

cat > "$CONTENTS_DIR/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ja</string>
  <key>CFBundleDisplayName</key>
  <string>Chiasma</string>
  <key>CFBundleExecutable</key>
  <string>Chiasma</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>dev.chiasma.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Chiasma</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.2.0</string>
  <key>CFBundleVersion</key>
  <string>3</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSScreenCaptureUsageDescription</key>
  <string>依頼された画面の確認と操作結果の検証に使用します。</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>依頼されたアプリの操作と状態の確認に使用します。</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsLocalNetworking</key>
    <true/>
    <key>NSAllowsArbitraryLoads</key>
    <true/>
    <key>NSAllowsArbitraryLoadsInWebContent</key>
    <true/>
  </dict>
</dict>
</plist>
PLIST
if [[ "$PROFILE" == "debug" ]]; then
  plutil -insert ChiasmaSourceRoot -string "$ROOT_DIR" "$CONTENTS_DIR/Info.plist"
fi
if [[ "$DEV_PREVIEW" -eq 1 ]]; then
  plutil -replace CFBundleIdentifier -string dev.chiasma.desktop.preview "$CONTENTS_DIR/Info.plist"
fi
if [[ "$SIGN_IDENTITY" != "-" ]]; then
  plutil -insert ChiasmaCodesignIdentity -string "$SIGN_IDENTITY" "$CONTENTS_DIR/Info.plist"
fi
BUNDLE_ID="$(plutil -extract CFBundleIdentifier raw "$CONTENTS_DIR/Info.plist")"
BUILD_INPUTS=$(cd "$CONTENTS_DIR" && shasum -a 256 Info.plist MacOS/{Chiasma,agent-kanban-desktop} Resources/{AppIcon.icns,dist/index.html,dist/bundle.js,dist/bundle.css})
codesign --force --sign "$SIGN_IDENTITY" "${CODESIGN_FLAGS[@]}" \
  --identifier "$BUNDLE_ID.bridge" "$MACOS_DIR/agent-kanban-desktop"
BRIDGE_REQUIREMENT="$(codesign -d -r- "$MACOS_DIR/agent-kanban-desktop" 2>&1 | sed -n '/designated =>/p')"
BUILD_ID=$(printf '%s\n' "$BUILD_INPUTS" "$BRIDGE_REQUIREMENT" | shasum -a 256 | cut -d ' ' -f 1)
plutil -insert ChiasmaBuildID -string "$BUILD_ID" "$CONTENTS_DIR/Info.plist"
codesign --force --sign "$SIGN_IDENTITY" "${CODESIGN_FLAGS[@]}" "$STAGED_APP"
codesign --verify --deep --strict "$STAGED_APP"
if [[ "$SIGN_IDENTITY" == "-" ]]; then
  echo "Chiasma is signed ad hoc. Set CHIASMA_CODESIGN_IDENTITY to a consistent Apple code-signing identity to retain macOS privacy grants across rebuilds." >&2
fi

# Leave the installed app intact when signing fails or the build is unchanged.
PUBLISH_LOCK="$APP_DIR.publish-lock"
if ! shlock -f "$PUBLISH_LOCK" -p "$$"; then
  echo "Another build is publishing $APP_DIR. Retry after it finishes." >&2
  exit 1
fi
trap 'rm -f "$PUBLISH_LOCK"; rm -rf "$STAGING_DIR"' EXIT
OLD_ID="$(plutil -extract ChiasmaBuildID raw "$APP_DIR/Contents/Info.plist" 2>/dev/null || true)"
if [[ "$OLD_ID" == "$BUILD_ID" ]] && codesign --verify --deep --strict "$APP_DIR" 2>/dev/null &&
   [[ "$(codesign -d -r- "$APP_DIR" 2>&1 | sed -n '/designated =>/p')" == \
      "$(codesign -d -r- "$STAGED_APP" 2>&1 | sed -n '/designated =>/p')" ]]; then
  echo "Built $APP_DIR successfully (unchanged)."
  exit 0
fi

if [[ ! -d "$APP_DIR" ]]; then
  mv "$STAGED_APP" "$APP_DIR"
else
  # Update binaries and resources atomically in place so a running Chiasma.app
  # never has its bundle directory moved or deleted out from under it.
  TARGET_CONTENTS="$APP_DIR/Contents"
  TARGET_MACOS="$TARGET_CONTENTS/MacOS"
  TARGET_RESOURCES="$TARGET_CONTENTS/Resources"
  TARGET_DIST="$TARGET_RESOURCES/dist"
  TARGET_CODESIG="$TARGET_CONTENTS/_CodeSignature"
  mkdir -p "$TARGET_MACOS" "$TARGET_RESOURCES" "$TARGET_DIST" "$TARGET_CODESIG"

  mv -f "$MACOS_DIR/agent-kanban-desktop" "$TARGET_MACOS/agent-kanban-desktop"
  mv -f "$MACOS_DIR/Chiasma" "$TARGET_MACOS/Chiasma"

  if [[ -d "$TARGET_DIST" ]]; then
    for existing in "$TARGET_DIST"/*; do
      [[ -e "$existing" ]] || continue
      base="$(basename "$existing")"
      if [[ ! -e "$RESOURCES_DIR/dist/$base" ]]; then
        rm -rf "$existing"
      fi
    done
  fi
  for staged_file in "$RESOURCES_DIR/dist"/*; do
    [[ -e "$staged_file" ]] || continue
    base="$(basename "$staged_file")"
    if [[ -d "$staged_file" && -d "$TARGET_DIST/$base" ]]; then
      rm -rf "$TARGET_DIST/$base"
    fi
    mv -f "$staged_file" "$TARGET_DIST/$base"
  done

  mv -f "$RESOURCES_DIR/AppIcon.icns" "$TARGET_RESOURCES/AppIcon.icns"

  for sig_file in "$CONTENTS_DIR/_CodeSignature"/*; do
    [[ -e "$sig_file" ]] || continue
    mv -f "$sig_file" "$TARGET_CODESIG/$(basename "$sig_file")"
  done

  # Update Info.plist last so a running instance observing ChiasmaBuildID sees
  # the completed binaries and signature.
  mv -f "$CONTENTS_DIR/Info.plist" "$TARGET_CONTENTS/Info.plist"
  touch "$APP_DIR"
  codesign --verify --deep --strict "$APP_DIR"
fi
echo "Built $APP_DIR successfully."
