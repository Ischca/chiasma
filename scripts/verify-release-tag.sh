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
  --no-fetch                         Skip remote lookup/fetch (verify already-fetched tag)
  --repo <path>                      Target Git repository path (default: .)
  -h, --help                         Show this help
EOF
}

die() {
  echo "Error: $*" >&2
  exit 1
}

validate_tag_name() {
  local tag="$1"
  [[ -n "$tag" ]] || die "--tag is required"
  [[ "$tag" != -* ]] || die "Invalid tag name: $tag"
  [[ "$tag" != refs/* ]] || die "Pass bare tag name without refs/ prefix: $tag"
  if [[ "$tag" == *$'\n'* || "$tag" == *$'\r'* || "$tag" == *" "* || "$tag" == *$'\t'* ]]; then
    die "Invalid whitespace in tag name: $tag"
  fi
  git check-ref-format "refs/tags/$tag" >/dev/null 2>&1 || die "Invalid Git tag name: $tag"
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

validate_tag_name "$TAG"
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
TEMP_REF=""
cleanup() {
  if [[ -n "$TEMP_REF" ]]; then
    git -C "$REPO_DIR" update-ref -d "$TEMP_REF" >/dev/null 2>&1 || true
  fi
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

TARGET_REF="refs/tags/${TAG}"
if [[ "$NO_FETCH" -eq 0 ]]; then
  REMOTE_LINE="$(git -C "$REPO_DIR" ls-remote --tags --exit-code "$REMOTE" "refs/tags/$TAG" 2>/dev/null)" \
    || die "Tag '$TAG' does not exist on remote '$REMOTE' or fetch failed"
  REMOTE_TAG_OID="$(printf '%s\n' "$REMOTE_LINE" | awk 'NR==1 {print $1}')"
  [[ -n "$REMOTE_TAG_OID" ]] || die "Failed to resolve remote tag object for '$TAG'"

  TEMP_REF="refs/chiasma-verify/tmp-$$-${RANDOM}"
  git -C "$REPO_DIR" fetch --force --no-tags "$REMOTE" "refs/tags/$TAG:$TEMP_REF" >/dev/null 2>&1 \
    || die "Failed to fetch tag '$TAG' from remote '$REMOTE'"

  FETCHED_OID="$(git -C "$REPO_DIR" rev-parse -q --verify "$TEMP_REF" 2>/dev/null)" \
    || die "Failed to resolve fetched ref '$TEMP_REF'"
  [[ "$FETCHED_OID" == "$REMOTE_TAG_OID" ]] \
    || die "Fetched ref OID mismatch for '$TAG': expected $REMOTE_TAG_OID, got $FETCHED_OID"
  TARGET_REF="$TEMP_REF"
fi

TAG_OID="$(git -C "$REPO_DIR" rev-parse -q --verify "${TARGET_REF}^{tag}" 2>/dev/null)" \
  || die "Tag '$TAG' is missing or is an unsigned lightweight tag"
if [[ "$NO_FETCH" -eq 0 ]]; then
  [[ "$TAG_OID" == "$REMOTE_TAG_OID" ]] \
    || die "Tag object OID mismatch for '$TAG': expected $REMOTE_TAG_OID, got $TAG_OID"
fi

SIGNED_TAG_NAME="$(git -C "$REPO_DIR" cat-file tag "$TAG_OID" 2>/dev/null | awk '/^$/ {exit} /^tag / {print substr($0, 5); exit}')" \
  || die "Failed to read tag object '$TAG_OID'"
[[ "$SIGNED_TAG_NAME" == "$TAG" ]] \
  || die "Signed tag name mismatch: expected '$TAG', tag object '$TAG_OID' is signed for '$SIGNED_TAG_NAME'"

GIT_VERIFY_ARGS=(-C "$REPO_DIR" -c "gpg.ssh.allowedSignersFile=$SIGNERS_FILE")
if [[ -n "$REVOCATION_FILE" ]]; then
  GIT_VERIFY_ARGS+=(-c "gpg.ssh.revocationFile=$REVOCATION_FILE")
fi
GIT_VERIFY_ARGS+=(verify-tag "$TAG_OID")

VERIFY_OUT=""
if ! VERIFY_OUT="$(git "${GIT_VERIFY_ARGS[@]}" 2>&1)"; then
  echo "$VERIFY_OUT" >&2
  die "Signature verification failed for tag '$TAG' ($TAG_OID)"
fi

VERIFIED_SIG_FP="$(printf '%s\n' "$VERIFY_OUT" | awk '/^Good "git" signature for .* with .* key / {print $NF; exit}')"
[[ -n "$VERIFIED_SIG_FP" ]] || {
  echo "$VERIFY_OUT" >&2
  die "Failed to parse signer fingerprint from verify-tag output"
}
[[ "$VERIFIED_SIG_FP" == "$EXPECTED_FP" ]] || {
  echo "$VERIFY_OUT" >&2
  die "Verified signature fingerprint mismatch: expected $EXPECTED_FP, got $VERIFIED_SIG_FP"
}

COMMIT_SHA="$(git -C "$REPO_DIR" rev-parse -q --verify "${TAG_OID}^{commit}" 2>/dev/null)" \
  || die "Failed to resolve commit SHA for verified tag '$TAG' ($TAG_OID)"

printf 'VERIFIED_TAG=%s\n' "$TAG"
printf 'VERIFIED_TAG_OID=%s\n' "$TAG_OID"
printf 'VERIFIED_COMMIT=%s\n' "$COMMIT_SHA"
printf 'VERIFIED_FINGERPRINT=%s\n' "$VERIFIED_SIG_FP"
printf 'Next: git -C %q checkout %s\n' "$REPO_DIR" "$COMMIT_SHA"
