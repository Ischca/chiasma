# chiasma-agent-core

複数のデスクトップアプリに組み込める、外部依存のない Rust ライブラリです。利用者が追加でインストールするものはありません。別のアプリの起動状態に依存せず、常駐サービスやアプリ間通信も作りません。

## どこまで共通にするか

| モジュール | ライブラリが判断すること | 呼び出し元が管理すること |
| --- | --- | --- |
| [delegation](src/delegation.rs) | 役割の許可、空の目標、依存先の整合性、着手と再試行の可否 | 本人やプロジェクトの権限、計画の生成、依頼の重複、実行直前の再確認、起動・中止・保存 |
| [provider](src/provider.rs) | Claude Code・Codex・Antigravity の識別子と実行ファイル名 | 探索できる場所、モデルとアカウント、認証、CLI の引数とツールの権限 |
| [failure](src/failure.rs) | 失敗時の出力を認証の期限切れ・未認証・利用制限・モデル不正・その他に分類 | プロセスの終了判定、出力の読み取り上限、利用者への案内 |
| [karte](src/karte.rs) | 形式2の定型語彙、同義の方針、衝突・抑止の除外 | 学習の可否、ファイルの読み書き、表示言語、本人の確定と送信許可 |

`agent-kanban-core` は引き続き作業ツリー、セッション、MCP と CLI の起動を扱います。両方のライブラリの依存方向は `agent-kanban-core` から `chiasma-agent-core` への一方向です。

## 委任の例

先に調査を終えてから確認に進む計画です。役割は呼び出し元の型で表せます。依存先にはそのタスクより前の行だけを指定できます。

```rust
use chiasma_agent_core::delegation::{Availability, Plan, Task};

let plan = Plan {
    intent_summary: "調査して確認".into(),
    tasks: vec![
        Task { role: "調査", objective: "再現条件を整理する".into(), depends_on_indices: vec![] },
        Task { role: "確認", objective: "手順を照合する".into(), depends_on_indices: vec![0] },
    ],
};
let plan = plan.normalized(|role| matches!(*role, "調査" | "確認"))?;
let completed = [false, false];
let deps = plan.tasks[1].depends_on_indices.iter().map(|&i| completed[i]);
assert!(!Availability::Ready.can_dispatch(true, deps));
# Ok::<(), chiasma_agent_core::delegation::PlanError>(())
```

実行時は同じプロジェクト・セッション・計画に属する依存先を照合し、現在の権限と停止状態を確認してください。取り消された権限で再試行しないよう、権限拒否は再試行の判定に渡す前に打ち切ります。

## アプリ間の境界

同じライブラリを使っても、認証情報、会話、許可、カルテや稼働中の依頼は共有されません。両アプリが同じ CLI の標準ログインを使う場合、同じ利用枠を消費することがあります。`suggestions` が返すのは定型の項目と選択肢だけです。取り込み先がその候補を本人に提示し、既存の選択・抑止と照合します。共有元の承認をそのまま送信許可として使えません。

## ビルドと検証

このリポジトリではパス依存を使います。外部の Cargo プロジェクトでは、このリポジトリの URL と検証したコミットの完全な SHA を Git 依存の `git` と `rev` に指定し、ロックファイルを管理します。crates.io への配布は無効です。

```sh
cargo tree --locked -p chiasma-agent-core
cargo test --locked -p chiasma-agent-core
cargo clippy --locked -p chiasma-agent-core --all-targets
```
