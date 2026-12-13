# Codex MCP 認証・起動時間・`config.toml` トラブルシューティング

Chiasma から Codex CLI (`codex-cli 0.163.0` 以降) を起動した際に発生しやすい外部 MCP 連携エラーや設定警告の切り分け・復旧手順です。

## 1. 外部 HTTP MCP（Notion・Storiiva・Suno 等）の OAuth 再認証
タイムラインに `MCP認証・起動`（`AuthRequired` / `401 Unauthorized` / `OAuth authorization required`）が表示される場合、リモート HTTP MCP サーバーの OAuth 認証が未完了または期限切れです。

```sh
# 登録済み MCP サーバーと接続方式（HTTP / stdio）・認証状態を確認
codex mcp list

# ~/.codex/config.toml に登録済みの OAuth 対応サーバーを正規フローで再認証（ブラウザが開きます）
codex mcp login notion
codex mcp login storiiva
```

- **他エージェント設定から自動ディスカバリされた HTTP MCP**（`codex mcp list` に表示されないサーバー、例: `suno` 等）を Codex 側でも OAuth 利用する場合は、`codex mcp add <name> --url <URL>` で登録したうえで `codex mcp login <name>` を実行してください。
- 認証・利用が不要な外部サーバーは、Chiasma のツール設定（または `~/.codex/config.toml` の `[mcp_servers.<name>]` に `enabled = false`）で無効化すると起動遅延を防げます。
- オーケストレーター／ゴールの内部計画ターン（`chiasma_mcp_only`）では Chiasma 側が `chiasma-mcp` のみを起動するため、外部 MCP の影響を受けません。

## 2. ローカル HTTP MCP（Unreal 等）および stdio MCP の接続・起動遅延切り分け
外部 MCP には **リモート HTTP**（Notion・Storiiva 等）、**ローカル HTTP**（`http://127.0.0.1:8000/mcp` 等の Unreal MCP）、**ローカル stdio**（`npx` / `uvx` 等）があります。

- **ローカル HTTP MCP**（`error sending request for url (http://127.0.0.1:...)`）: 対象のローカルサーバー／エディタ側ブリッジが未起動のため接続拒否になっています。先にローカル側の MCP サーバーを起動するか、不要であれば無効化してください。
- **リモート HTTP MCP の接続遅延・失敗**: ネットワーク到達性および `codex mcp login <name>` による OAuth 状態を確認してください。
- **ローカル stdio MCP**（`Broken pipe` や `timed out`）: `npx` / `uvx` の初回ダウンロードや依存解決で起動タイムアウトすることがあります。通常チャットで使わない場合はツール設定で無効化してください。

## 3. `~/.codex/config.toml` の設定警告への対処

### `network_access` の無効キー警告
`codex-cli 0.163.0` では、`network_access` はトップレベルのキーではなく `[sandbox_workspace_write]` テーブル配下の設定です。トップレベルに書かれていると警告になり、サンドボックス権限にも反映されません。

```toml
# 誤: トップレベルに配置（無視・警告対象）
# network_access = true

# 正: workspace-write でネットワークを許可したい場合のみ [sandbox_workspace_write] 配下に配置
[sandbox_workspace_write]
network_access = true
```

権限を広げたくない場合は、トップレベルの `network_access = true` 行を削除してください。

### `chronicle` 等の開発中（`under development`）フラグ警告
`codex features list` で `under development`（既定 `false`）と表示されるフラグを `[features]` で有効化している場合、起動時に警告が出ます。

```sh
codex features list | grep -E "chronicle|under development"
```

意図して検証中であればそのまま維持でき、不要であれば `~/.codex/config.toml` の `[features]` から `chronicle = true` を削除（または `false` に変更）してください。
