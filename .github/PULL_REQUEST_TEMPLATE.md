## 概要
- 関連 Issue（外部コントリビューターは `accepted` ラベル付き Issue の指定必須: `Closes #`）: 
- 

## アーキテクチャ & パリティ確認
- [ ] **4-Layer Context Spine** (L1 Global -> L2 Repo Harness² -> L3 EpicSharedBoard -> L4 TurnDigest) に準拠している
- [ ] **Engine & Provider Parity** (`Direct` / `Orchestrator` / `Goal` / `Subagent` かつ `claude_code` / `codex` / `antigravity`) を維持している
- [ ] **UI Guardrails** (ネイティブ `<select>` 不使用・絵文字アイコン不使用・モノクロ SVG・固定幅カンバン) を満たしている

## 検証コマンド実行結果
- [ ] `bun run check:wiring`
- [ ] `CHIASMA_DIST_DIR="$(mktemp -d)" bun run check`
- [ ] UI 変更がある場合: Playwright ヘッドレス視覚検証 + スクリーンショット確認

## スクリーンショット / 補足
- 
