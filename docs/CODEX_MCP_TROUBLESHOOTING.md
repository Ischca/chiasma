# Codex MCP 認証・起動時間・`config.toml` トラブルシューティング

Chiasma から Codex CLI (`codex-cli 0.163.0` 以降) を起動した際に発生しやすい外部 MCP 連携エラーや設定警告の切り分け・復旧手順です。

## 1. 外部 MCP（Notion・Suno 等）の OAuth 再認証
タイムラインに `MCP認証・起動`（`401 Unauthorized` / `auth required` / `OAuth`）が表示される場合、Codex 側の OAuth トークンが未設定または期限切れです。

```sh
# 登録済み MCP サーバーと状態を確認
codex mcp list

# 対象サーバーを正規の OAuth フローで再認証（ブラウザが開きます）
codex mcp login notion
codex mcp login suno
```

- 認証が不要な外部サーバーは、Chiasma のツール設定（または `~/.codex/config.toml` の `[mcp_servers.<name>]` に `enabled = false`）で無効化すると起動遅延を防げます。
- オーケストレーター／ゴールの内部計画ターン（`chiasma_mcp_only`）では Chiasma 側が `chiasma-mcp` のみを起動するため、外部 MCP の影響を受けません。

## 2. ローカル stdio MCP（Storiiva・Unreal 等）の起動遅延・失敗
`Broken pipe` や `timed out` が表示される場合、対象アプリのローカルサーバーが未起動か、stdio ハンドシェイクに時間がかかっています。

- **ローカルアプリ連携型**（Unreal 等）: 先に対象アプリケーションまたはブリッジ側を起動してから通常セッションを実行してください。
- **重いビルド／`npx` 起動型**: 初回ダウンロードや依存解決で起動タイムアウトすることがあります。通常チャットで使わない場合はツール設定で無効化してください。

## 3. `~/.codex/config.toml` の設定警告への対処

### `network_access` の無効キー警告
`codex-cli 0.163.0` では、`network_access` はトップレベルのキーではなく `[sandbox_workspace_write]` テーブル配下の設定です。トップレベルに書かれていると警告になり、意図したサンドボックス権限にも反映されません。

```toml
# 誤: トップレベルに配置
# network_access = true

# 正: [sandbox_workspace_write] 配下に配置
[sandbox_workspace_write]
network_access = true
```

### `chronicle` 等の開発中（`under development`）フラグ警告
`codex features list` で `under development`（既定 `false`）と表示されるフラグを `[features]` で有効化している場合、起動時に警告が出ます。

```sh
codex features list | grep -E "chronicle|under development"
```

意図して検証中でなければ `~/.codex/config.toml` の `[features]` から `chronicle = true` を削除（または `false` に変更）してください。
