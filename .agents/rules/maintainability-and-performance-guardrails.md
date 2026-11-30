# 保守性・パフォーマンス・セキュリティ ガードレール

Chiasma のコードベースを商用レベルで維持するため、すべての実装・修正において以下を厳守すること。詳細は `docs/MAINTAINABILITY_GUIDELINES.md` を参照。

## 1. 2段階品質ゲート（構造破綻・型ごまかし = Error/Deny、行数 = Warnセンサー）
- **Error / Deny（機械的ブロック）**:
  - **TypeScript (`tsconfig.json` + `eslint.config.mjs`)**: `strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `noImplicitOverride`, `noPropertyAccessFromIndexSignature`, `verbatimModuleSyntax` に加え、`complexity` (`<= 12`), `max-depth` (`<= 3`), `no-explicit-any`, `no-non-null-assertion`, `consistent-type-assertions` (`"never"`, `as const` のみ可), `no-floating-promises`, `switch-exhaustiveness-check`, `ExportAllDeclaration`（`export *` バレル禁止）, `process.env` 直参照禁止。
  - **Rust (`Cargo.toml` `[workspace.lints]` + `clippy.toml`)**: `unsafe_code = "deny"`（監査済み POSIX FFI のみ理由付き `#[expect(unsafe_code, reason = "...")]`）、`cognitive_complexity = "deny"`（閾値 `15`）、`unwrap_used = "deny"`, `panic = "deny"`, `todo = "deny"`, `unimplemented = "deny"`, `dbg_macro = "deny"`, `allow_attributes = "deny"`, `allow_attributes_without_reason = "deny"`, `wildcard_imports = "deny"`, `std::env::var` 禁止（`crates/agent-kanban-core/src/env_config.rs` のみ例外）。
- **Warn（リファクタリング・センサー）**:
  - ファイル・関数行数（TS: `max-lines: 500`, `max-lines-per-function: 80`, `max-params: 4` / Rust: `too_many_lines: 80`, `too_many_arguments: 5`, `pedantic`）は **Warn** として可視化する。`cargo clippy --workspace --all-targets --all-features` に `-D warnings` は付けず、ESLint にも `--max-warnings 0` を付けない。
- CSS は `src/styles/*.css` に分割し、`src/styles.css` は `@import` インデックスのみ（`50` 行以内）とする。
- 無視ディレクティブを使う場合は、`#[allow(...)]` ではなく理由付きの `#[expect(..., reason = "...")]`、ESLint は `-- 10文字以上の具体的理由` 付きの `eslint-disable` / `ts-expect-error` のみを許可する。

## 2. フロントエンド描画・React.memo インバリアント
- 重量コンポーネント（`ChatTimeline`, `RightChangesPane`, `RightFilesPane`, `PromptComposer`, `TerminalPane`, `LeftSidebar`, `SettingsModal`）は `React.memo` を維持し、JSX 上で直接 `?? []` や `?? {}`、インラインオブジェクト/アロー関数を渡してメモ化を破壊しない。定数フォールバック（`EMPTY_STRING_ARRAY` 等）や `useMemo` / `useCallback` を使う。
- 3〜4 秒間隔のバックグラウンドポーリング（`/api/projects/activity`, `/api/orchestrator`, `/api/goals` 等）では、前回結果と同一の場合に `setState` を呼ばない（同一参照を返す）。
- 80 件超の長大タイムラインや差分は、全件 DOM マウントを避け、ウィンドウ表示や差分メモ化を行う。

## 3. 永続化とセッションログ分離
- `.chiasma/workspace-state.json` には軽量なインデックスとメタデータのみを保持し、セッション生ログは `.chiasma/sessions/<id>.json` へ内容ハッシュ重複排除付きで分離保存する。
- 未ロードのスタブ（`logsLoaded === false`）を自動保存時に空配列で上書きしてディスク上のログを消去してはならない。

## 4. バックエンド安全性とリモートアクセス境界
- `src-tauri/src/` および `crates/agent-kanban-core/src/` の本番コード（`#[cfg(test)]` より前）では `.unwrap()` を使わず、`?` / `.unwrap_or(...)` / `let ... else` で安全にエラーハンドリングする。
- HTTP/SSE ブリッジはデフォルトで `127.0.0.1` のみにバインドする。リモートアクセス（Tailscale / LAN）を有効化する場合も専用アプリ向け API（`/api/*`、`Authorization: Bearer` / `X-Chiasma-Token` ヘッダー認証）のみ許可し、非ループバックからの Web UI（`GET /`・`/bundle.*`）・ブラウザ `Origin`・Cookie・クエリ `?token=`・`/mcp`・`/api/remote/config` は遮断する。

## 5. 型・デバッグ衛生
- `src/` 配下で `as any` / `@ts-ignore` / `@ts-nocheck` / `debugger` / 本番 `console.log(` を残さない（意図したエラー通知は `console.error` / `console.warn` を使用）。
