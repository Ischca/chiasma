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

### 3.1 適用前の差分確認（読み取り専用）
```bash
# 現在の Rulesets と Actions 権限を確認
gh api repos/Ischca/chiasma/rulesets
gh api repos/Ischca/chiasma/actions/permissions

# 適用予定の JSON 内容を確認
cat docs/github-rulesets/release-tag-creation.json
cat docs/github-rulesets/release-tag-immutability.json
```

### 3.2 Tag Rulesets の適用（オーナー権限で実行）
```bash
gh api --method POST repos/Ischca/chiasma/rulesets \
  --input docs/github-rulesets/release-tag-creation.json

gh api --method POST repos/Ischca/chiasma/rulesets \
  --input docs/github-rulesets/release-tag-immutability.json
```

### 3.3 Actions SHA ピン留め必須化（ワークフロー SHA ピン留め PR の `main` マージ後に実行）
> [!WARNING]
> `main` 上の `.github/workflows/*.yml` が SHA ピン留めされる前に `sha_pinning_required: true` を有効化すると、既存の `@v4` 等を参照する CI が失敗します。必ず SHA ピン留め PR のマージ後に実行してください。

```bash
gh api --method PUT repos/Ischca/chiasma/actions/permissions \
  -F enabled=true \
  -f allowed_actions=all \
  -F sha_pinning_required=true
```

### 3.4 適用後の確認
```bash
# Rulesets が 3 件（main-branch-protection + release-tag-creation + release-tag-immutability）すべて active であることを確認
gh api repos/Ischca/chiasma/rulesets --jq '.[] | {id, name, target, enforcement}'

# 各 Tag Ruleset のルールと bypass_actors を確認
gh api repos/Ischca/chiasma/rulesets/<CREATION_RULESET_ID> --jq '{name, rules, bypass_actors}'
gh api repos/Ischca/chiasma/rulesets/<IMMUTABILITY_RULESET_ID> --jq '{name, rules, bypass_actors}'

# Actions 権限を確認
gh api repos/Ischca/chiasma/actions/permissions
```

### 3.5 復旧・ロールバック方法
誤設定や運用支障が発生した場合は、以下のコマンドで即座に無効化・削除または元の値へ戻せます。

```bash
# Tag Ruleset を削除する場合（<RULESET_ID> は適用後確認で取得した ID）
gh api --method DELETE repos/Ischca/chiasma/rulesets/<RULESET_ID>

# Actions の SHA ピン留め必須化を元に戻す場合
gh api --method PUT repos/Ischca/chiasma/actions/permissions \
  -F enabled=true \
  -f allowed_actions=all \
  -F sha_pinning_required=false
```
