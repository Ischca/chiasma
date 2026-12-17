#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: verify-release-tag.sh --tag <tag> --expected-fingerprint <SHA256:...> (--public-key <file> | --allowed-signers <file>) [options]

Verify an SSH-signed Git release tag against a key and fingerprint verified out-of-band.
Never trust a key from the repository without matching an out-of-band fingerprint.

Required:
  --tag <tag>                        Release tag name to verify (e.g. v0.1.0)
  --expected-fingerprint <fp>        Out-of-band verified SSH key fingerprint (SHA256:...)
  --public-key <file>                Out-of-band verified SSH public key file (.pub)
  --allowed-signers <file>           Out-of-band verified SSH allowed_signers file

Options:
  --revocation-file <file>           Optional SSH revocation list (gpg.ssh.revocationFile)
  --signer <principal>               Principal used with --public-key (default: release-signer@chiasma)
  --remote <name>                    Git remote to fetch tags from (default: origin)
  --no-fetch                         Skip git fetch --tags (verify already-fetched tag)
  --repo <path>                      Target Git repository path (default: .)
  -h, --help                         Show this help
EOF
}

die() {
  echo "Error: $*" >&2
  exit 1
}

TAG=""
EXPECTED_FP=""
PUBLIC_KEY_FILE=""
ALLOWED_SIGNERS_FILE=""
REVOCATION_FILE=""
SIGNER_PRINCIPAL="release-signer@chiasma"
REMOTE="origin"
NO_FETCH=0
REPO_DIR="."

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag)
      [[ $# -ge 2 ]] || die "--tag requires a value"
      TAG="$2"
      shift 2
      ;;
    --expected-fingerprint)
      [[ $# -ge 2 ]] || die "--expected-fingerprint requires a value"
      EXPECTED_FP="$2"
      shift 2
      ;;
    --public-key)
      [[ $# -ge 2 ]] || die "--public-key requires a value"
      PUBLIC_KEY_FILE="$2"
      shift 2
      ;;
    --allowed-signers)
      [[ $# -ge 2 ]] || die "--allowed-signers requires a value"
      ALLOWED_SIGNERS_FILE="$2"
      shift 2
      ;;
    --revocation-file)
      [[ $# -ge 2 ]] || die "--revocation-file requires a value"
      REVOCATION_FILE="$2"
      shift 2
      ;;
    --signer)
      [[ $# -ge 2 ]] || die "--signer requires a value"
      SIGNER_PRINCIPAL="$2"
      shift 2
      ;;
    --remote)
      [[ $# -ge 2 ]] || die "--remote requires a value"
      REMOTE="$2"
      shift 2
      ;;
    --no-fetch)
      NO_FETCH=1
      shift
      ;;
    --repo)
      [[ $# -ge 2 ]] || die "--repo requires a value"
      REPO_DIR="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "Unknown option: $1"
      ;;
  esac
done

[[ -n "$TAG" ]] || die "--tag is required"
[[ "$TAG" != -* ]] || die "Invalid tag name: $TAG"
[[ -n "$EXPECTED_FP" ]] || die "--expected-fingerprint is required (must be verified out-of-band)"
[[ "$EXPECTED_FP" == SHA256:* ]] || die "--expected-fingerprint must start with SHA256:"

if [[ -n "$PUBLIC_KEY_FILE" && -n "$ALLOWED_SIGNERS_FILE" ]]; then
  die "Specify either --public-key or --allowed-signers, not both"
fi
if [[ -z "$PUBLIC_KEY_FILE" && -z "$ALLOWED_SIGNERS_FILE" ]]; then
  die "Either --public-key or --allowed-signers is required"
fi

if [[ -n "$REVOCATION_FILE" && ! -f "$REVOCATION_FILE" ]]; then
  die "Revocation file not found: $REVOCATION_FILE"
fi
[[ -d "$REPO_DIR" ]] || die "Repository directory not found: $REPO_DIR"

TMP_DIR=""
cleanup() {
  if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup EXIT

SIGNERS_FILE=""
if [[ -n "$PUBLIC_KEY_FILE" ]]; then
  [[ -f "$PUBLIC_KEY_FILE" ]] || die "Public key file not found: $PUBLIC_KEY_FILE"
  ACTUAL_FP="$(ssh-keygen -lf "$PUBLIC_KEY_FILE" | awk 'NR==1 {print $2}')"
  [[ -n "$ACTUAL_FP" ]] || die "Failed to read fingerprint from $PUBLIC_KEY_FILE"
  [[ "$ACTUAL_FP" == "$EXPECTED_FP" ]] || die "Public key fingerprint mismatch: expected $EXPECTED_FP, got $ACTUAL_FP"

  TMP_DIR="$(mktemp -d)"
  SIGNERS_FILE="$TMP_DIR/allowed_signers"
  PUB_LINE="$(tr -d '\r\n' < "$PUBLIC_KEY_FILE")"
  printf '%s %s\n' "$SIGNER_PRINCIPAL" "$PUB_LINE" > "$SIGNERS_FILE"
else
  [[ -f "$ALLOWED_SIGNERS_FILE" ]] || die "allowed_signers file not found: $ALLOWED_SIGNERS_FILE"
  TMP_DIR="$(mktemp -d)"
  FOUND_FP=0
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -z "$line" || "$line" == \#* ]] && continue
    KEY_PART="$(printf '%s\n' "$line" | awk '{for (i=2; i<=NF; i++) printf "%s%s", $i, (i<NF?" ":"\n")}')"
    [[ -n "$KEY_PART" ]] || continue
    printf '%s\n' "$KEY_PART" > "$TMP_DIR/check.pub"
    LINE_FP="$(ssh-keygen -lf "$TMP_DIR/check.pub" 2>/dev/null | awk 'NR==1 {print $2}' || true)"
    if [[ "$LINE_FP" == "$EXPECTED_FP" ]]; then
      FOUND_FP=1
      break
    fi
  done < "$ALLOWED_SIGNERS_FILE"
  [[ "$FOUND_FP" -eq 1 ]] || die "Expected fingerprint $EXPECTED_FP not found in $ALLOWED_SIGNERS_FILE"
  SIGNERS_FILE="$ALLOWED_SIGNERS_FILE"
fi

if [[ "$NO_FETCH" -eq 0 ]]; then
  git -C "$REPO_DIR" fetch --tags "$REMOTE" >/dev/null 2>&1 || die "Failed to fetch tags from remote: $REMOTE"
fi

git -C "$REPO_DIR" rev-parse -q --verify "refs/tags/${TAG}^{tag}" >/dev/null 2>&1 \
  || die "Tag '$TAG' is missing or is an unsigned lightweight tag"

GIT_VERIFY_ARGS=(-C "$REPO_DIR" -c "gpg.ssh.allowedSignersFile=$SIGNERS_FILE")
if [[ -n "$REVOCATION_FILE" ]]; then
  GIT_VERIFY_ARGS+=(-c "gpg.ssh.revocationFile=$REVOCATION_FILE")
fi
GIT_VERIFY_ARGS+=(verify-tag "$TAG")

VERIFY_OUT=""
if ! VERIFY_OUT="$(git "${GIT_VERIFY_ARGS[@]}" 2>&1)"; then
  echo "$VERIFY_OUT" >&2
  die "Signature verification failed for tag '$TAG'"
fi

if [[ "$VERIFY_OUT" != *"$EXPECTED_FP"* ]]; then
  echo "$VERIFY_OUT" >&2
  die "Verified signature fingerprint did not match expected $EXPECTED_FP"
fi

COMMIT_SHA="$(git -C "$REPO_DIR" rev-parse -q --verify "refs/tags/${TAG}^{commit}")" \
  || die "Failed to resolve commit SHA for verified tag '$TAG'"

printf 'VERIFIED_TAG=%s\n' "$TAG"
printf 'VERIFIED_COMMIT=%s\n' "$COMMIT_SHA"
printf 'VERIFIED_FINGERPRINT=%s\n' "$EXPECTED_FP"
printf 'Next: git -C %q checkout %q\n' "$REPO_DIR" "tags/$TAG"
