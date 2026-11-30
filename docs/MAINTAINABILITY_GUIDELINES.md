# Chiasma 保守性・品質ガイドライン (`MAINTAINABILITY_GUIDELINES.md`)

本ドキュメントは、Chiasma を商用レベルの品質で継続開発するための設計基準と、自動 Lint（`bun run lint`）の運用ルールを定義します。

## 1. 自動品質ゲート (`bun run lint` / `bun run lint:clippy` / `bun run check`)

Chiasma では「構造の破綻・型のごまかし・無視コメントの乱用」を **Error / Deny** で機械的に遮断し、「ファイル・関数の行数」は圧縮ハックを防ぐため **Warn** のリファクタリング・センサーとして運用します。

| コマンド | 検査内容 |
| :--- | :--- |
| `bun run lint` | `check-architecture-wiring.mjs`（MCP/API ルーティング/Context Spine/UI ガードレール）＋ `check-codebase-quality.mjs`（`React.memo` 破壊 props、0-`as any`/0-`console.log`、本番 Rust 0-`.unwrap()`、CSS インデックス `<= 50` 行）＋ `eslint src`（`complexity <= 12`, `max-depth <= 3`, `consistent-type-assertions: never`, 理由必須 disable 検査、行数系は Warn） |
| `bun run lint:clippy` | `cargo clippy --workspace --all-targets --all-features`（`-D warnings` は付けない。`cognitive_complexity <= 15`, `unwrap_used`, `panic`, `allow_attributes`, `wildcard_imports`, `std::env::var` 禁止は Deny、`too_many_lines <= 80` や `pedantic` は Warn センサー） |
| `CHIASMA_DIST_DIR="$(mktemp -d)" bun run check` | `bun run lint` + `tsc --noEmit`（`noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `verbatimModuleSyntax` 等）+ `bun run lint:clippy` + `esbuild` バンドル + `cargo test --workspace` |

## 2. コンポーネント・モジュール分割と無視コメント運用基準

- **目安サイズ（Warn センサー）**: TS/TSX ファイルは `500` 行・関数は `80` 行（引数 `4` 個）、Rust 関数は `80` 行（引数 `5` 個）を超えると Warn が出力される。新設モジュールはこの目安内に収め、既存モノリスは段階的に分割する。
- **CSS パーシャル構成**: スタイルは `src/styles/*.css` に分割し、`src/styles.css` は `@import` インデックスのみ（`50` 行以内）に保つ。
- **バレル `export *` 禁止**: `src/components/Icons.tsx` を含め、`export *` は禁止し、定義元から直接 import または個別 named re-export を行う。
- **環境変数の集中管理**: `src/` での `process.env` 直参照および Rust での `std::env::var` 散発参照は禁止し、Rust 側は `crates/agent-kanban-core/src/env_config.rs` 経由で型付き構造体として注入する。
- **抑制ディレクティブの厳格化**: Rust の `#[allow(...)]` は禁止し、理由付き `#[expect(..., reason = "...")]` のみ許可する（原因解消時にコンパイラが自動で不要通知を出す）。ESLint でも `-- 10文字以上の具体的理由` を必須とし、未使用の `eslint-disable` は Error とする。

## 3. パフォーマンス設計原則

1. **参照安定性（Memoization Hygiene）**:
   - `React.memo` コンポーネントに `prop={value ?? []}` や `prop={value ?? {}}` をインラインで渡すと毎レンダーで別参照となりメモ化が無効化されるため禁止（モジュール定数 `EMPTY_STRING_ARRAY` 等を使用）。
2. **ポーリングと自動保存の分離**:
   - 定期ポーリングはペイロードの変化がない限り `setState` をスキップする。
   - UI 選択状態（選択中タブ・カード等）の変更だけで大容量状態の即時 `fsync` を走らせず、データ変更デバウンスと分離する。
3. **セッションログの外部化**:
   - 大容量ログは `<repo>/.chiasma/sessions/<id>.json` に保存し、非アクティブな大容量セッション（`>= 64 KB`）は復元時にスタブ（`logsLoaded: false`）として遅延読込する。

## 4. セキュリティ・信頼性基準

- `src-tauri/src/` および `crates/agent-kanban-core/src/` の本番コード（`#[cfg(test)]` より前）ではパニック要因となる `.unwrap()` を禁止する。
- フロントエンド `src/` では型安全性を損なう `as any` / `@ts-ignore` / `@ts-nocheck` を禁止する。
- リモートアクセスはオプトイン（`remoteAccessEnabled` / `--remote` / `CHIASMA_BIND_HOST`）とし、非ループバック通信は専用コンパニオンアプリ向けの `/api/*`（`Authorization: Bearer` / `X-Chiasma-Token` ヘッダー認証必須）のみに限定し、Web UI 配信（`GET /`）・ブラウザ `Origin`・Cookie・クエリ `?token=`・`/mcp`・`/api/remote/config` はすべて遮断する。
