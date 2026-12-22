# chiasma-agent-core

複数のデスクトップアプリに組み込める、外部依存のない Rust ライブラリです。利用者が追加でインストールするものはありません。別のアプリの起動状態に依存せず、常駐サービスやアプリ間通信も作りません。

## どこまで共通にするか

| モジュール | ライブラリが判断すること | 呼び出し元が管理すること |
| --- | --- | --- |
| [decision](src/decision.rs) | 状況と優先度に基づく候補の整列、確認待ち・提案・自動着手の区別、候補の一意性、行動からの学習候補 | 観測対象、本文の取り扱い、本人の許可、モデルに渡す候補、学習結果の確定 |
| [cycle](src/cycle.rs) | 次回実行時刻、失敗時の待機、同一対象の重複抑止、判断後の停止と再開の検知、起動順と件数 | 時計、停止世代の更新、起動直前の再認可と実プロセスの制御 |
| [orchestration](src/orchestration.rs) | 計画・統合の指示、役割と依存関係の検証、停止後の応答の棄却、部分失敗を含む統合結果 | モデル選択、応答の復号、依頼単位の認証、統合結果の表示と保管 |
| [delegation](src/delegation.rs) | 計画の正規化、依存先の整合性、着手と再試行の可否 | 利用できる役割、実行環境、プロジェクトの境界 |
| [execution](src/execution.rs) | 担当間の依存順、状態遷移、重複計画、再試行、失敗伝播、復帰時の扱い | 実際の起動と完了の確認、試行の識別、永続化、必要な権限の再確認 |
| [provider](src/provider.rs) | Claude Code・Codex・Antigravity の識別子と実行ファイル名 | 探索できる場所、モデルとアカウント、認証、CLI の引数とツールの権限 |
| [failure](src/failure.rs) | 失敗時の出力を認証の期限切れ・未認証・利用制限・モデル不正・その他に分類 | プロセスの終了判定、出力の読み取り上限、利用者への案内 |
| [karte](src/karte.rs) | 形式2の定型語彙、同義の方針、衝突・抑止の除外 | 学習の可否、ファイルの読み書き、表示言語、本人の確定と送信許可 |
| [operation](src/operation.rs) | 操作の許可判定、派生 Bot の権限上限、承認待ちの重複防止と失効、自動着手の再試行抑止 | 許可設定の読み書き、現在の対象の取得、実行・記録・保存、画面文言への変換 |

`agent-kanban-core` は引き続き作業ツリー、セッション、MCP と CLI の起動を扱います。両方のライブラリの依存方向は `agent-kanban-core` から `chiasma-agent-core` への一方向です。

## 観測から自動着手まで

同じ候補一覧で、本人の返答を待つ仕事を残しながら、許可された別の仕事に着手できます。起動直前に対象と権限を取り直すため、ホストの確認処理を渡します。実行を許可できないときは `None` を返します。

```rust
use chiasma_agent_core::{
    cycle::{Current, Cycle, Selected},
    decision::{rank, resident::Lifecycle, Authority, Candidate, Signal},
};

let items = [
    Candidate { id: "review", signal: Signal::NeedsInput, authority: Authority::Suggest, ..Default::default() },
    Candidate { id: "draft", signal: Signal::Ready, authority: Authority::Automatic, ..Default::default() },
];
let order = rank(&items, false).into_iter().map(|d| {
    let id = items[d.index].id;
    Selected { key: id, action: id, disposition: d.disposition }
});
let cycle = Cycle::begin(7, Lifecycle::Acting, true, 1).ok_or("停止中")?;
let started = cycle.dispatch(
    order,
    |&id| (id == "draft").then_some(Current { generation: 7, paused: false, permit: () }),
    |id, ()| id,
);
assert_eq!(started, ["draft"]);
# Ok::<(), &'static str>(())
```

起動前の確認が済んでも、ネットワークやファイルの処理中に権限が変わることがあります。ホストは副作用の直前と結果の反映時にも、停止世代・対象・本人の許可を照合します。再起動で結果が分からなくなった仕事は、明示的な再開か実行履歴との照合を待ちます。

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
