# GitHub アカウント・リポジトリ乗っ取り対策チェックリスト (`GITHUB_SECURITY_CHECKLIST.md`)

本ドキュメントは、個人所有の公開 OSS（`Ischca/chiasma`）において、**既存の自動 PR 運用および CI を維持しながら**、GitHub アカウント・リポジトリの乗っ取りや不正改ざんを防ぐための管理者向け運用チェックリストです。

> [!NOTE]
> 本ドキュメントは運用手順・確認基準を定めたものであり、記載項目の実設定変更や認証情報の操作を行うものではありません。

---

## 1. アカウント認証・復旧手段（最優先）

GitHub アカウント（`Ischca`）が乗っ取られると、リポジトリ設定・Rulesets・署名鍵・Releases すべてが改ざん可能になります。

- [ ] **パスキー（Passkeys）を 2 つ以上登録する**
  - メイン端末（例: Mac の Touch ID）に加え、バックアップ用（別デバイスまたはハードウェアセキュリティキー）を登録し、単一端末の紛失・故障に備える。
- [ ] **フィッシング耐性の低い 2FA を整理する**
  - パスキー / 認証アプリ / ハードウェアキーを優先し、SMS ベースの 2FA が有効な場合は無効化する。
- [ ] **リカバリーコードをオフライン保管する**
  - GitHub 2FA リカバリーコードをダウンロードし、リポジトリやクラウド同期外の安全な場所（パスワードマネージャーの暗号化ノートや物理保管等）に保管する。

---

## 2. トークン・連携アプリ・権限の定期棚卸し

個人アカウントに紐づく認証情報や連携が乗っ取り・横展開の侵入口にならないよう、定期的に棚卸しを行います。

- [ ] **コラボレータ権限の維持（個人所有リポジトリの仕様に即した運用）**
  - 個人所有（User-owned）リポジトリでは Organization のような細分化ロール（`triage` / `maintain` / `admin` 等）は指定できず、追加したコラボレータには一律で書き込み（`write` / `push`）権限が付与される。
  - そのため原則としてコラボレータは追加せずオーナー（`Ischca`）1名のみを維持し、やむを得ず一時的に追加した場合も作業終了後に即時削除する。
- [ ] **PAT（Personal Access Tokens）の最小化**
  - Classic PAT は極力廃止し、対象リポジトリを `Ischca/chiasma` に限定・権限最小化・有効期限付きとした **Fine-grained PAT** を使用する。
  - 未使用・期限切れ間近・用途不明な PAT は即座に失効させる。
- [ ] **OAuth Apps / GitHub Apps の見直し**
  - GitHub `Settings > Applications` で、不要になったアプリや過剰な `repo` / `workflow` スコープを持つ連携を解除する。
- [ ] **Deploy Keys の棚卸し**
  - リポジトリの Deploy Keys は原則不使用とし、必要な場合も読み取り専用（Read-only）に限定する。書き込み権限付きキーが残っていれば削除する。

---

## 3. `main` ブランチ保護（Rulesets）と自動 PR 運用の両立

現行の `main-branch-protection` Ruleset（ID: `28375172`, `target: branch`, `~DEFAULT_BRANCH`）を基準に、以下の設定を維持します。

- [ ] **`main` の削除禁止・強制 push 禁止を維持する**
  - `deletion`（削除禁止）および `non_fast_forward`（force push 禁止）を有効のままにする。
  - `bypass_actors` は空（オーナー自身もバイパス不可）を維持し、誤操作や乗っ取り時の直接書き換えを防ぐ。
- [ ] **PR 必須かつ承認数 `0` を維持する（個人開発の重要制約）**
  - `pull_request` ルールを有効にしつつ、`required_approving_review_count` は **`0`** のまま維持する。
  - **理由**: 個人所有（メンテナー 1 名）の環境で承認数 `1` 以上を要求すると、自分の PR を自分で Approve できないため、既存の自動 PR 運用を含めマージ不能になる。
- [ ] **必須ステータスチェックと CI ジョブ名の一致を確認する**
  - `required_status_checks` に登録する以下の 2 チェック名は、[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) の `jobs.<id>.name` と厳密に一致させる。
    - `Frontend Lint, Typecheck & Wiring`
    - `Rust Clippy (2-Stage) & Workspace Tests`
  - **注意**: `ci.yml` のジョブ名を変更する場合は、同時に Ruleset 側のチェック名も更新しないと全 PR がマージ不能になる。
- [ ] **`signed_commits` ルールの段階的導入**
  - `main` ブランチで `signed_commits`（コミット署名必須）を即時有効化すると、ローカルやエージェントが作成する未署名コミットがすべて拒否される。
  - 自動 PR 運用を含む全作業環境の SSH 署名設定が安定するまでは、リリースタグの本人署名と GitHub Web-flow マージ署名で整合性を担保し、準備完了後に段階導入する。

---

## 4. リリースタグ保護（Tag Rulesets）

現在タグ保護が未設定のため、公式リリース導入前までに `target: tag`（対象: `refs/tags/v*`）の Ruleset を**作成制御用**と**更新・削除禁止用**の 2 つに分けて作成し、本人のタグ作成を妨げずに改ざん・削除を防止します。具体的な適用・確認・復旧コマンドと JSON 定義は [`GITHUB_SETTINGS_APPLY_GUIDE.md`](GITHUB_SETTINGS_APPLY_GUIDE.md) を参照してください。

- [ ] **作成制限 Ruleset（例: `release-tag-creation`）**:
  - 対象パターン: `refs/tags/v*`
  - 有効ルール: `creation`（タグの新規作成を制限）
  - バイパス設定: オーナー本人（`Repository admin`）のみ限定的な例外（バイパス）を許可し、外部からの勝手なタグ作成を防ぎつつ本人が署名付きタグを作成できるようにする。
- [ ] **更新・削除禁止 Ruleset（例: `release-tag-immutability`）**:
  - 対象パターン: `refs/tags/v*`
  - 有効ルール: `update`（既存タグの更新・付け替え禁止）および `deletion`（公開済みタグの削除禁止）
  - バイパス設定: `bypass_actors` は空（オーナーを含めバイパス不可）とし、作成済みタグの書き換え・削除を防ぐ（`creation` Ruleset と分離することで、オーナーの作成権限と既存タグの不変性を両立する）。

---

## 5. GitHub Actions の最小権限とワークフロー整合性

GitHub Actions 経由のトークン悪用・サプライチェーン攻撃を防ぐため、以下を維持・強化します。

- [ ] **トークン権限と外部 PR 実行承認を維持する**
  - `default_workflow_permissions: "read"`（既定の `GITHUB_TOKEN` を読み取り専用に制限）を維持する。
  - `can_approve_pull_request_reviews: false`（Actions による PR 自動承認の禁止）を維持する。
  - Fork PR のワークフロー実行承認は `all_external_contributors`（初回限定ではなく、コラボレータ以外のすべての外部コントリビューターによる Fork PR 実行ごとにメンテナー承認が必要）を維持する。
- [ ] **既存ワークフローの安全設計を壊さない**
  - [`.github/workflows/ci.yml`](../.github/workflows/ci.yml): `permissions: contents: read` のみで動作することを維持する（`pull_request` トリガーのため上記 Fork PR 承認設定の対象となる）。
  - [`.github/workflows/pr-gate.yml`](../.github/workflows/pr-gate.yml): `pull_request_target` を使用するが、**`pull_request_target` は上記の Fork PR 承認設定の対象外（承認待ちにならず自動実行される）**であるため、PR コードの `actions/checkout` は行わず、`permissions: pull-requests: write, issues: read` で `accepted` ラベル付き Issue 紐付けのみを検査する最小構成を維持する。
- [ ] **サードパーティ Action のコミット SHA ピン留めと利用制限（段階導入）**
  - ワークフロー内の `uses:`（`actions/checkout`, `oven-sh/setup-bun`, `dtolnay/rust-toolchain`, `actions/github-script`）をバージョンタグ指定からフルコミット SHA ピン留めに更新する。
  - SHA ピン留め完了後、リポジトリの Actions 設定で `sha_pinning_required: true` を有効化し、`allowed_actions` も使用中の Action のみ（`selected`）へ制限する。

---

## 6. 侵害・乗っ取り疑い時の初動対応（インシデントレスポンス）

アカウントやリポジトリの不正アクセス・改ざんが疑われる場合は、以下の順で対応します。

1. **即時封じ込め（アカウント）**
   - GitHub パスワードを変更し、アクティブな Web セッションをすべて終了する。
   - 登録済みパスキー・2FA デバイス・リカバリーコードに不審な変更がないか確認し、不正登録があれば即削除する。
   - すべての PAT、OAuth App 認可、Deploy Keys を一括で無効化・再点検する。
2. **リポジトリ権限・設定の点検**
   - Collaborators に見覚えのないアカウントが追加されていないか確認し、即時削除する。
   - Rulesets（`main-branch-protection` / タグ保護）、Actions Secrets / Variables、Webhooks の改ざん有無を確認する。
3. **署名鍵・履歴・ワークフローの検証**
   - GitHub アカウント上の `SSH Signing Keys` / `GPG Keys` に不審な鍵がないか確認し、侵害の疑いがある鍵を削除する。
   - `main` ブランチの直近コミット・マージされた PR・タグ（`v*`）・GitHub Releases・`.github/workflows/*` に不正な変更がないか精査する。
4. **独立経路での告知と記録**
   - GitHub アカウント外で管理している独立した確認経路（公開サイト・SNS 等）で、侵害の事実・旧鍵の失効・安全な最新コミット/タグを告知する。
   - 発見された脆弱性や影響範囲は [`SECURITY.md`](../SECURITY.md) の方針に従って記録・報告する。
