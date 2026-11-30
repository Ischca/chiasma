#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="43115"
REPO="$ROOT_DIR"
SERVER_ONLY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --port)
      PORT="${2:?missing value for --port}"
      shift 2
      ;;
    --repo)
      REPO="${2:?missing value for --repo}"
      shift 2
      ;;
    --server-only)
      SERVER_ONLY=1
      shift
      ;;
    -h|--help)
      cat <<'HELP'
Usage: ./scripts/dev-preview.sh [--port <N>] [--repo <path>] [--server-only]

Builds the live frontend + Rust debug backend for <repo> and launches an
isolated Chiasma Dev Preview on port <N> (default: 43115) without overwriting
the stable parent Chiasma `~/.chiasma/bridge-port` or `bridge-token`.
HELP
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

REPO="$(cd "$REPO" && pwd -P)"

if [[ -z "${CARGO_TARGET_DIR:-}" && "$REPO" == *"/.worktrees/"* ]]; then
  MAIN_ROOT="${REPO%%/.worktrees/*}"
  if [[ -f "$MAIN_ROOT/Cargo.toml" ]]; then
    export CARGO_TARGET_DIR="$MAIN_ROOT/target"
  fi
fi

TARGET_ROOT="${CARGO_TARGET_DIR:-$REPO/target}"
[[ "$TARGET_ROOT" == /* ]] || TARGET_ROOT="$REPO/$TARGET_ROOT"
export CARGO_TARGET_DIR="$TARGET_ROOT"
cd "$REPO"

export CHIASMA_DEV_PREVIEW=1
export CHIASMA_DEV_HOT_RELOAD="${CHIASMA_DEV_HOT_RELOAD:-1}"
export CHIASMA_DEV_REPO_ROOT="$REPO"
export CHIASMA_PORT="$PORT"

if [[ "$SERVER_ONLY" -eq 1 ]]; then
  export CHIASMA_DIST_DIR="$REPO/dist"
  "$REPO/scripts/build-macos-app.sh" --debug --server-only
  echo "[dev-preview] Starting isolated bridge server on http://127.0.0.1:$PORT (repo=$REPO)"
  exec "$TARGET_ROOT/debug/agent-kanban-desktop" --server-only
fi

"$REPO/scripts/build-macos-app.sh" --dev-preview
export CHIASMA_DIST_DIR="$REPO/target/chiasma-ui"
echo "[dev-preview] Launching Chiasma [Dev :$PORT] for $REPO ..."
exec "$REPO/target/dev-preview/Chiasma.app/Contents/MacOS/Chiasma"
