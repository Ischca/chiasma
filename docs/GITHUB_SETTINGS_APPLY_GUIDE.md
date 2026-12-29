# GitHub 実設定 適用・検証・復旧ガイド (`GITHUB_SETTINGS_APPLY_GUIDE.md`)

本ドキュメントは、[`GITHUB_SECURITY_CHECKLIST.md`](GITHUB_SECURITY_CHECKLIST.md) の項目（4〜5章）に基づき、`Ischca/chiasma` へリリースタグ保護（Tag Rulesets）および Actions セキュリティ設定を安全に適用するための差分確認・適用・検証・復旧手順をまとめたものです。

> [!NOTE]
> 本ドキュメントおよび JSON ファイルは適用準備のみを目的としており、GitHub 上の実設定変更や認証情報の操作は行っていません。

---

## 1. GitHub API 再監査結果（読み取り専用）

| 対象 | 取得エンドポイント | 現状（確認済み） | 目標状態 |
| --- | --- | --- | --- |
| **Rulesets** | `GET /repos/Ischca/chiasma/rulesets` | `main-branch-protection` (`id: 28375172`, `target: branch`, `~DEFAULT_BRANCH`) のみ `active`。`target: tag` は **0 件（未設定）** | `main-branch-protection` を維持しつつ、`release-tag-creation` と `release-tag-immutability` を追加 |
| **Actions 権限** | `GET /repos/Ischca/chiasma/actions/permissions` | `enabled: true`, `allowed_actions: "all"`, `sha_pinning_required: false` | ワークフローの SHA ピン留めが `main` にマージされた後に `sha_pinning_required: true` へ移行（必要に応じ `allowed_actions: "selected"`） |
| **GITHUB_TOKEN 権限** | `GET /repos/Ischca/chiasma/actions/permissions/workflow` | `default_workflow_permissions: "read"`, `can_approve_pull_request_reviews: false` | 現状維持（最小権限を満たしている） |
| **Fork PR 承認** | `GET /repos/Ischca/chiasma/actions/permissions/fork-pr-contributor-approval` | `approval_policy: "all_external_contributors"` | 現状維持 |
| **署名用公開鍵** | `GET /users/Ischca/ssh_signing_keys`, `GET /users/Ischca/gpg_keys` | ともに **0 件（未登録）** | 本人管理の署名鍵発行後に登録 |

### 未確認項目（API で取得不可のため GitHub UI で要確認）
- `Ischca` アカウントの **パスキー登録状況（2 つ以上推奨）**、**2FA 方式（SMS 無効化）**、**リカバリーコードのオフライン保管**
- **PAT / OAuth Apps / GitHub Apps / Deploy Keys** の棚卸し状況
- GitHub 外の **独立した公開鍵フィンガープリント確認経路** の公開先

---

## 2. 適用する Tag Rulesets と競合・権限の検証

1. **[`docs/github-rulesets/release-tag-creation.json`](github-rulesets/release-tag-creation.json)**
   - `target: "tag"`, `conditions.ref_name.include: ["refs/tags/v*"]`
   - `rules: [{"type": "creation"}]`
   - `bypass_actors: [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]`（`actor_id: 5` = Repository Admin = 個人所有リポジトリのオーナー `Ischca` のみ新規作成可能。外部ユーザーや `GITHUB_TOKEN` によるタグ作成を拒否）
2. **[`docs/github-rulesets/release-tag-immutability.json`](github-rulesets/release-tag-immutability.json)**
   - `target: "tag"`, `conditions.ref_name.include: ["refs/tags/v*"]`
   - `rules: [{"type": "update"}, {"type": "deletion"}]`
   - `bypass_actors: []`（オーナーを含め既存 `refs/tags/v*` の更新・削除を禁止）
3. **既存 `main` 保護との非競合**:
   - 既存 `main-branch-protection`（ID: `28375172`）は `target: "branch"`, `~DEFAULT_BRANCH` のみが対象であり、`target: "tag"` の 2 件とは完全に直交するため競合しません。

---

## 3. 適用前後の確認・適用・復旧コマンド

### 3.1 適用前の差分確認と実行単位バックアップ領域の準備（読み取り専用）
実行ごとに一意の安全な一時ディレクトリを確保し、変更前の Actions 設定と今回新規作成した Ruleset ID の記録先を定義します。

```bash
set -euo pipefail

RUN_BACKUP_DIR="$(mktemp -d)"
chmod 700 "${RUN_BACKUP_DIR}"
ACTIONS_BACKUP="${RUN_BACKUP_DIR}/actions-permissions.json"
CREATED_RULESETS_FILE="${RUN_BACKUP_DIR}/created-tag-rulesets.tsv"
: > "${CREATED_RULESETS_FILE}"

echo "RUN_BACKUP_DIR=${RUN_BACKUP_DIR}"

# 現在の Rulesets と Actions 権限を確認
gh api repos/Ischca/chiasma/rulesets --jq '.[] | {id, name, target, enforcement}'
gh api repos/Ischca/chiasma/actions/permissions | tee "${ACTIONS_BACKUP}"

# 適用予定の JSON 内容を確認
cat "docs/github-rulesets/release-tag-creation.json"
cat "docs/github-rulesets/release-tag-immutability.json"
```

### 3.2 Tag Rulesets の適用（重複作成を防止し、今回作成した ID のみ記録）
既存の `target == "tag"` Ruleset を名前で確認して重複作成を防ぎ、**今回 `POST` に成功した Ruleset の ID・名前・`target` だけ** を `${CREATED_RULESETS_FILE}` に記録します。

```bash
set -euo pipefail

[[ -n "${RUN_BACKUP_DIR:-}" && -d "${RUN_BACKUP_DIR}" ]] || { echo "Error: RUN_BACKUP_DIR is not set" >&2; exit 1; }
CREATED_RULESETS_FILE="${RUN_BACKUP_DIR}/created-tag-rulesets.tsv"
[[ -f "${CREATED_RULESETS_FILE}" ]] || : > "${CREATED_RULESETS_FILE}"

EXISTING_RULESETS="$(gh api repos/Ischca/chiasma/rulesets)"

apply_tag_ruleset_if_missing() {
  local ruleset_name="$1"
  local input_file="$2"
  local existing_id=""
  local created_resp=""
  local created_id=""

  existing_id="$(printf '%s\n' "${EXISTING_RULESETS}" | jq -r --arg name "${ruleset_name}" '.[] | select(.target == "tag" and .name == $name) | .id')"
  if [[ -n "${existing_id}" ]]; then
    echo "Skip '${ruleset_name}': already exists (id=${existing_id})"
    return 0
  fi

  created_resp="$(gh api --method POST repos/Ischca/chiasma/rulesets --input "${input_file}")"
  created_id="$(printf '%s\n' "${created_resp}" | jq -r '.id')"
  [[ "${created_id}" =~ ^[0-9]+$ ]] || { echo "Error: unexpected created ruleset id '${created_id}'" >&2; exit 1; }

  printf '%s\t%s\t%s\n' "${created_id}" "${ruleset_name}" "tag" >> "${CREATED_RULESETS_FILE}"
  echo "Created '${ruleset_name}' (id=${created_id})"
}

apply_tag_ruleset_if_missing "release-tag-creation" "docs/github-rulesets/release-tag-creation.json"
apply_tag_ruleset_if_missing "release-tag-immutability" "docs/github-rulesets/release-tag-immutability.json"
```

### 3.3 Actions SHA ピン留め必須化（既存の `allowed_actions` 等を保持して更新）
> [!WARNING]
> `main` 上の `.github/workflows/*.yml` が SHA ピン留めされる前に `sha_pinning_required: true` を有効化すると、既存の `@v4` 等を参照する CI が失敗します。必ず SHA ピン留め PR のマージ後に実行してください。

```bash
set -euo pipefail

[[ -n "${RUN_BACKUP_DIR:-}" && -d "${RUN_BACKUP_DIR}" ]] || { echo "Error: RUN_BACKUP_DIR is not set" >&2; exit 1; }
ACTIONS_BACKUP="${RUN_BACKUP_DIR}/actions-permissions.json"
[[ -s "${ACTIONS_BACKUP}" ]] || { echo "Error: valid pre-change backup missing at ${ACTIONS_BACKUP}" >&2; exit 1; }

CURRENT_ACTIONS="$(gh api repos/Ischca/chiasma/actions/permissions)"
printf '%s\n' "${CURRENT_ACTIONS}" \
  | jq '{enabled, allowed_actions, sha_pinning_required: true}' \
  | gh api --method PUT repos/Ischca/chiasma/actions/permissions --input -
```

### 3.4 適用後の確認（名前・種類・ID を明示確認）
```bash
set -euo pipefail

# Rulesets の一覧（id, name, target, enforcement）を確認
ALL_RULESETS="$(gh api repos/Ischca/chiasma/rulesets)"
printf '%s\n' "${ALL_RULESETS}" | jq '.[] | {id, name, target, enforcement}'

# Tag Rulesets の ID を名前と target == "tag" で特定し、詳細を確認
CREATION_RULESET_ID="$(printf '%s\n' "${ALL_RULESETS}" | jq -r '.[] | select(.target == "tag" and .name == "release-tag-creation") | .id')"
IMMUTABILITY_RULESET_ID="$(printf '%s\n' "${ALL_RULESETS}" | jq -r '.[] | select(.target == "tag" and .name == "release-tag-immutability") | .id')"

[[ "${CREATION_RULESET_ID}" =~ ^[0-9]+$ ]] || { echo "Error: release-tag-creation not found" >&2; exit 1; }
[[ "${IMMUTABILITY_RULESET_ID}" =~ ^[0-9]+$ ]] || { echo "Error: release-tag-immutability not found" >&2; exit 1; }

gh api "repos/Ischca/chiasma/rulesets/${CREATION_RULESET_ID}" --jq '{id, name, target, rules, bypass_actors}'
gh api "repos/Ischca/chiasma/rulesets/${IMMUTABILITY_RULESET_ID}" --jq '{id, name, target, rules, bypass_actors}'

# Actions 権限を確認
gh api repos/Ischca/chiasma/actions/permissions
```

### 3.5 復旧・ロールバック方法（今回作成したものだけを削除・有効なバックアップがある場合のみ復元）
誤設定や運用支障が発生した場合は、**既存の `main-branch-protection` や適用前から存在していた同名 Tag Ruleset には触れず**、`${CREATED_RULESETS_FILE}` に記録された ID と現在の名前・`target` を照合して今回作成したものだけを削除します。また、Actions 設定は有効な変更前バックアップがない場合は復元を停止し、無条件に `sha_pinning_required` を `false` に戻しません。

```bash
set -euo pipefail

[[ -n "${RUN_BACKUP_DIR:-}" && -d "${RUN_BACKUP_DIR}" ]] || { echo "Error: RUN_BACKUP_DIR is not set" >&2; exit 1; }
CREATED_RULESETS_FILE="${RUN_BACKUP_DIR}/created-tag-rulesets.tsv"
ACTIONS_BACKUP="${RUN_BACKUP_DIR}/actions-permissions.json"

# 1. 有効な Actions 変更前バックアップの存在を先に検証（欠落時は無条件復元せず停止）
[[ -s "${ACTIONS_BACKUP}" ]] || { echo "Error: Actions backup file not found: ${ACTIONS_BACKUP}" >&2; exit 1; }
jq -e '(.enabled | type == "boolean") and (.allowed_actions | type == "string") and (.sha_pinning_required | type == "boolean")' "${ACTIONS_BACKUP}" >/dev/null \
  || { echo "Error: Invalid Actions backup JSON: ${ACTIONS_BACKUP}" >&2; exit 1; }

# 2. 今回 POST に成功して記録された Ruleset のみを、現在の ID・名前・target と照合して削除
if [[ -f "${CREATED_RULESETS_FILE}" && -s "${CREATED_RULESETS_FILE}" ]]; then
  ALL_RULESETS="$(gh api repos/Ischca/chiasma/rulesets)"
  while IFS=$'\t' read -r rec_id rec_name rec_target; do
    [[ -n "${rec_id}" ]] || continue
    [[ "${rec_id}" =~ ^[0-9]+$ ]] || { echo "Error: invalid recorded id '${rec_id}'" >&2; exit 1; }

    matched_id="$(printf '%s\n' "${ALL_RULESETS}" | jq -r --argjson id "${rec_id}" --arg name "${rec_name}" --arg target "${rec_target}" \
      '.[] | select(.id == $id and .name == $name and .target == $target) | .id')"
    if [[ -z "${matched_id}" ]]; then
      echo "Skip id=${rec_id} (${rec_name}): no longer matches current ruleset state"
      continue
    fi

    echo "Deleting created tag ruleset '${rec_name}' (id=${matched_id}, target=${rec_target})..."
    gh api --method DELETE "repos/Ischca/chiasma/rulesets/${matched_id}"
  done < "${CREATED_RULESETS_FILE}"
else
  echo "No newly created tag rulesets recorded; skipping ruleset deletion."
fi

# 3. 検証済みの変更前バックアップから Actions 設定をそのまま復元
jq '{enabled, allowed_actions, sha_pinning_required}' "${ACTIONS_BACKUP}" \
  | gh api --method PUT repos/Ischca/chiasma/actions/permissions --input -
```
