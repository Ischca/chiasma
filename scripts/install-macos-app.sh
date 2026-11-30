#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$ROOT_DIR"

PROFILE="release"
PASS_ARGS=()
for arg in "$@"; do
  case "$arg" in
    --debug)
      PROFILE="debug"
      PASS_ARGS+=("$arg")
      ;;
    --dev-preview)
      PROFILE="debug"
      PASS_ARGS+=("$arg")
      ;;
    *)
      PASS_ARGS+=("$arg")
      ;;
  esac
done

"$ROOT_DIR/scripts/build-macos-app.sh" "${PASS_ARGS[@]+"${PASS_ARGS[@]}"}"

TARGET_ROOT="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
[[ "$TARGET_ROOT" == /* ]] || TARGET_ROOT="$ROOT_DIR/$TARGET_ROOT"
BUILT_APP="$TARGET_ROOT/$PROFILE/Chiasma.app"
if [[ ! -d "$BUILT_APP" ]]; then
  echo "Built app not found at $BUILT_APP" >&2
  exit 1
fi

INSTALL_DIR="${CHIASMA_INSTALL_DIR:-$HOME/Applications}"
DEST_APP="$INSTALL_DIR/Chiasma.app"
mkdir -p "$INSTALL_DIR"

TMP_APP="$(mktemp -d "$INSTALL_DIR/.Chiasma.app.installing.XXXXXX")"
rm -rf "$TMP_APP"
ditto "$BUILT_APP" "$TMP_APP"
rm -rf "$DEST_APP"
mv "$TMP_APP" "$DEST_APP"

echo "✓ Installed Chiasma.app -> $DEST_APP"
