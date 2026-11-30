# Application Settings Architecture & Design Guidelines

本ドキュメントは、**AgentKanban** におけるアプリ全体の設定（Settings）の情報アーキテクチャ、3階層スコープモデル（Global / Repository / Session）、および **Linear / Cursor / OpenAI Codex Desktop / Arc Browser** 水準のUI/UXガイドラインを定義します。

---

## 1. 基本設計思想（Core Philosophy）

### 原則 1: 「メイン画面は静寂、エンジン・自動化・ハーネスはすべて設定画面（`⌘,`）へ集約」
- **Zero-Noise Workspace**: メイン画面（左サイドバー・中央ボード・下部プロンプトコンポーザー・右サイドパネル）には、`Harness²` や `Auto-Heal` といった内部エンジンの専門用語ボタンや設定スイッチを露出させない。
- **Autonomous by Default**: 日常のタスク実行では、裏側で **Git Worktree 分離・Cross-Agent Self-Healing PR・Harness² Experience Reflection（自動学習）・Arc風スマートセッション圧縮** がデフォルトで自律稼働する。人間はメイン画面の「結論3行＋選択肢ボタン」の意思決定だけに集中する。
- **Inspectable & Overridable in Settings**: 「裏でどんなルールが学習されているか覗きたい」「自動修復や自動圧縮の条件を変えたい」「8つのハーネス要素を手動でチューニングしたい」という時だけ、`⌘,`（または左サイドバーの `設定`）から設定画面を開く。

### 原則 2: 設定の3階層スコープモデル（3-Tier Configuration Scope）
設定項目が「アプリ全体に効くのか」「このリポジトリ固有なのか」「今の1セッションだけなのか」を明確に分離する。

| 階層 | スコープ | 保存先 | 主な対象項目 |
| :--- | :--- | :--- | :--- |
| **Tier 1: Global** | アプリ全体（全リポジトリ共通） | `~/.agent-kanban/config.json` | 役割別デフォルトエージェント、CLIバイナリパス（`claude`, `codex`, `agy`, `gh`）、通知設定、キーボードショートカット |
| **Tier 2: Repository** | リポジトリ固有（Git共有可能） | `<repo>/.agent-kanban/settings.json`<br>`<repo>/.agent-kanban/harness.json` | ベースブランチ、Worktree作成先、**Harness² の8コンポーネントと学習履歴**、Self-Healing PR のテストコマンド・自動修復ポリシー、スマート圧縮ルール |
| **Tier 3: Session** | その場の1セッション限り（一時変更） | メモリ / セッション単位状態 | 下部コンポーザーのフラットトリガーによるモデル切替（`Claude Opus 4.7 ⌄`）、承認モード（`代わりに承認`）、実行環境（`Worktree自動` / `ローカル`） |

---

## 2. 設定画面の情報アーキテクチャ（6カテゴリ構成）

設定モーダル（`⌘,`）は、**左サイドレール（カテゴリ一覧）＋ 右コンテンツペイン** の2ペイン構造とし、アプリ全体のすべての設定を以下の6カテゴリに整理する。

### ① 一般・ショートカット (General)
- **起動時・新規作成時のデフォルト挙動**: 新規セッション作成時の初期配置（単発セッション vs アクティブEpic配下）。
- **デスクトップ通知ポリシー**: 全ログ通知ではなく、「人間の判断待ち（`needs_decision`）発生時」および「Self-Healing PR 修復完了・承認待ち時」のみ通知。
- **グローバルショートカット一覧**:
  - `⌘,` : 設定を開く
  - `⌘K` : コマンドパレット & 全セッション（圧縮カプセル含む）横断検索
  - `⌘B` : 左サイドバー開閉
  - `⌘J` : 右パネル（成果物・PR変更）開閉

### ② エージェント & ツールチェーン (Agents & Toolchains)
- **役割別デフォルト担当エージェント**:
  1. **実装・作業エージェント (Worker)**: 新規セッション・別Worktree切り出し時の初期担当（例: `Claude Opus 4.7`）
  2. **状況整理・統括エージェント (Conductor)**: Epic全体の要約・判断選択肢の整理担当（例: `Claude Opus 4.7`）
  3. **レビュー・CI修復エージェント (Reviewer / Healer)**: PRレビューや Self-Healing PR で元担当とクロスチェックする担当（例: `OpenAI Codex`）
- **ローカル CLI ツールチェーン検証**:
  - `git`, `claude`, `codex`, `antigravity (agy)`, `gh` の検出状態・バイナリパス・バージョン表示と再スキャン。
- **デフォルト実行承認モード**:
  - `代わりに承認（Auto-Approve in Isolated Worktree）` / `要確認（Ask Permission）` / `プランのみ（Plan Only）`

### ③ Worktree & PR 自動修復 (Worktree & Self-Healing PR)
- **Git Worktree ライフサイクル**:
  - 新規セッション開始時の独立 Worktree 自動プロビジョニング（`.agent-kanban/worktrees/<branch>`）。
  - ベースブランチへマージ完了後の不要 Worktree 自動クリーンアップ。
- **Cross-Agent Self-Healing PR（CI落ち・コンフリクト自動修復ループ）**:
  - **自動修復トリガー**: CI失敗（`draft_ci_failed`）またはマージ競合（`draft_conflict`）検知時に自動起動するかどうかのトグル。
  - **異種エージェント・クロス修復（Blind-Spot 回避）**: 元の実装担当が Claude なら Codex、Codex なら Claude へ自動スイッチして修復パッチを作成するルール。
  - **Push 安全性ガード**: 修復パッチがローカル検証（`cargo test` / `tsc`）を通過した後、自動でリモートへ Push するか、カードの1クリック承認ボタン（`Pushを承認`）を待つかの選択（デフォルトは人間承認待ち）。

### ④ スマートアーカイブ (Smart Archive — Arc Style)
- **AI＋状態判定による自動圧縮ポリシー**:
  - 単純な「1〜2日経過で一律消去」は行わず、**「マージ済み（`merged_unreleased`）」「完了（`done`）」「別セッションへ引き継ぎ完了」** のセッションのみを軽量カプセル（`CompressedSessionCapsule`）へ圧縮する。
- **絶対保護ガード（Protected States）**:
  - **人間の判断待ち（`needs_decision`）** および **未解決コンフリクト（`draft_conflict`）** のセッションは、何日経過しても絶対に自動圧縮しない。
- **検索・即時復元（Hydration）保証**:
  - 圧縮カプセルには「3行要約・人間が選んだ意思決定履歴・ブランチ名・変更ファイル・キーワード」を保持し、サイドバー検索や `⌘K` からいつでも全文検索でき、1クリックで元のセッション状態へ即時復元（Hydrate）できる。

### ⑤ ハーネス & 自動学習 (Harness² Engine)
*Google Research `harness2`（Apache License 2.0）アーキテクチャ準拠の自己進化ハーネス設定。*
- **Experience Reflection（自動学習トグル）**:
  - 人間がカードの選択肢ボタン（`DecisionOption`）を選んだ時、出力に 👍/👎 を付けた時、または Self-Healing PR が成功した時に、判断理由を抽出して裏でハーネスを自動更新するかどうか（デフォルト: ON）。
- **Task-Level Recursion (`Propose–Probe–Compose`)**:
  - 難所タスクや複数回リトライ時に、複数 Worktree で異なるハーネス候補（Claude 構成 vs Codex 構成）を並列 Probe 試行し、対照比較（Contrastive Analysis）から最良構成を合成する機能。
- **8つの自己進化ハーネスコンポーネント（折りたたみ式インスペクタ）**:
  - `SystemPrompt` / `Guardrails` / `Memory` / `Skills` / `ToolGuidance` / `Scripts` / `Subagents` / `Plugins` の現在値・リビジョン番号・最終更新元（`Reflection` / `Manual Edit`）の確認と手動オーバーライド。
- **学習履歴（Reflection Audit Log）**:
  - いつ・どのタスクのどの判断から、どのコンポーネントにどんなルールが追加されたかの監査ログとリセット機能。

### ⑥ MCP & 外部連携 (MCP & Integrations)
- **内蔵ローカル MCP サーバー**:
  - エージェントへ公開している MCP ツール（`kanban_get_task`, `kanban_toggle_subtask`, `kanban_move_card`）の有効状態確認。
- **GitHub Issues / PR 同期**:
  - `gh` CLI を介した Issue / PR ステータスの双方向同期設定。

---

## 3. 設定画面のUIアンチパターンと必須デザインルール

[`docs/UI_DESIGN_GUIDELINES.md`](UI_DESIGN_GUIDELINES.md) と連動し、設定画面でも「チープな管理画面感」を徹底排除する。

1. **ブラウザ標準 `<input type="checkbox">` や `<select>` の露出禁止**
   - ON/OFF はすべて **カスタムピルトグルスイッチ（`.settings-toggle-switch`）** で描画する。
   - 選択肢は **セグメントピル（`.settings-agent-pill-group`）** で描画する。
2. **「設定を保存」ボタンの廃止（即時オートセーブ）**
   - Linear や macOS 設定アプリと同様、トグルやピルを切り替えた瞬間に即時反映・永続化し、モーダル下部に重苦しい「保存」「キャンセル」ボタンを置かない。
3. **巨大な `<textarea>` の一覧露出禁止**
   - Harness² の8コンポーネントを最初から8個の `<textarea>` として画面いっぱいに並べると圧迫感が出るため、通常は **1行サマリー＋バージョンバッジのコンパクトなリスト（クリックで展開して編集できるアコーディオン）** として表示する。
4. **2ペイン固定レイアウト**
   - モーダル左側に幅 `210px` のカテゴリナビゲーション、右側にコンテンツ領域を配置し、タブ切り替え時にモーダルの横幅や高さがガタガタと変わらないように固定サイズ（`width: 860px, height: 620px`）にする。
