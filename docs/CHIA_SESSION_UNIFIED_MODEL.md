# Chia とセッションを同じ枠組みで扱う設計

Chia（常駐エージェント）とセッションを、一覧・状態表示・履歴・操作の4領域で同じ型と同じ UI 部品で扱えるようにするための設計です。

- 対象のコード: `e076d86`（#175 マージ後の main）
- 前提の調査: 先行 Bot の現状調査レポートは引き継ぎの途中で切れていて、全文を参照できませんでした。この設計書の「現状」欄は上のコミットのコードを読み直して確かめた内容です。
- 段階1（型・アダプタ・取得と購読の口）は実装済みです（`src/lib/workEntity.ts`、`src/lib/workEntityAdapters/`、`src/lib/workEntityStore.ts`）。実装で決めたことは各節に反映し、まとめを7章の段階1に書いています。
- 段階2は、一覧の行と状態表示の共通化までを実装しました（7章の段階2）。派生 Bot タスクの子行と、ポーリングの `setState` の抑制は段階2bに分けています。
- 段階3（履歴）と段階4（操作と遷移）を実装しました（7章）。失敗表示の統合（`WorkFailureBanner`）は段階4bに分けています。

## 0. 4領域の方針の要約

| 領域 | 現状の差異（所在） | 共通化の方針 | 共通 UI 部品 | 主な影響ファイル | 移行段階 |
|---|---|---|---|---|---|
| 一覧 | セッションは `SidebarQuickRow` / `SidebarEpicRow`（`src/components/SidebarSessionRows.tsx:385`, `:308`）の行。Chia は行ではなく、サイドバー上部の専用カード `ChiaDockCard`（`src/components/ChiaResidentPresence.tsx:371`、配置は `src/components/LeftSidebar.tsx:347`）とヘッダーのピル（`ChiaResidentPresence.tsx:436`）。Chia の派生 Bot タスクは一覧に出ない | 一覧の行を `WorkEntityRow` 1種類にする。Chia 本体は「固定行」、派生 Bot タスクは依頼元セッションの子行として出す | `WorkEntityRow`、`WorkEntityKindIcon`、`SessionStatusMark`（既存を流用） | `SidebarSessionRows.tsx`、`ChiaResidentPresence.tsx`、`LeftSidebar.tsx` | 段階2 |
| 状態表示 | セッションは `SessionIndicatorTone`（`src/types/kanban.ts:886`）から `SessionStatusMark`（`src/components/SessionStatusMark.tsx:6`）で点・鍵・件数を描く。Chia は `ChiaActivityPhase`（`src/lib/chia.ts:108`）の9値を `.chia-phase-pill--*`（`src/styles/01-base-sidebar-center.css:1608`）の文字ピルで描き、色の対応も別系統 | 状態を `WorkEntityStatus`（tone ＋ 詳細ラベル ＋ 停止理由）に統一する。Chia の phase は対応表（3章）で tone に写す。`SessionIndicatorTone` は変えず、上位の型 `WorkEntityTone` で `paused` と `offline` を足す | `SessionStatusMark`（tone 追加）、`WorkEntityStatusPill` | `workEntity.ts`（新規）、`sessionStatusIndicator.ts`、`SessionStatusMark.tsx`、CSS 2ファイル | 段階1 |
| 履歴 | セッションは `SessionLogEntry[]`（`src/types/kanban.ts:139`）を `ChatTimeline`（`src/components/ChatTimeline.tsx:893`）で描く。Chia は会話 `ChiaChatMessage`（`src/lib/chia.ts:2229`）を `ChiaChatPanel`（`src/components/ChiaWorkspace.tsx:167`）で、活動 `ChiaHistoryEntry` と `ChiaOperationRecord` を `ChiaHistoryPanel`（`src/components/ChiaActivityPanel.tsx:290`）で、それぞれ独自に描く | 履歴を「会話」と「活動」の2系統に分ける。会話は `ConversationItem` に揃えて既存の吹き出し部品を共有する。活動は新しい `ActivityItem` に揃えて `ActivityList` で描く。活動の記録を `ChatTimeline` に混ぜない | `ConversationView`（`ChatTimeline` の吹き出し部品を抽出）、`ActivityList` | `ChatTimeline.tsx`、`ChiaWorkspace.tsx`、`ChiaActivityPanel.tsx` | 段階3 |
| 操作 | セッションの操作は行のホバーボタン（ピン留め・名前変更・アーカイブ、`SidebarSessionRows.tsx:445` 付近）と、会話末尾の `InteractiveApprovalCard`（`src/components/InteractiveApprovalCard.tsx:23`）。Chia の操作は `ChiaWorkspaceHeader` の独自ボタン（`ChiaWorkspace.tsx:310`）と `ChiaApprovalsPanel`（`ChiaActivityPanel.tsx:178`）。画面遷移は `stopReason` の文字列前方一致で振り分けている（`src/App.tsx:10865`） | 操作を `WorkEntityAction`（id・ラベル・実行可否・不可の理由）の一覧として実体から導出する。承認は操作の一覧から分け、カードの外枠だけ共有して処理は種別ごとに分ける。画面遷移は `WorkEntityRef` と開く区画で行う | `WorkEntityActionBar`、`ApprovalCardShell`、`openWorkEntity()` | `App.tsx`（配線のみ）、`ChiaWorkspace.tsx`、`ChiaActivityPanel.tsx`、`InteractiveApprovalCard.tsx`、`AttentionQueuePanel.tsx` | 段階4 |

**4領域とも、保存するデータの形は変えません。** 共通エンティティは既存の `QuickStandaloneSession` / `EpicSubItem` / Chia の API 応答からアダプタで組み立てる表示用のモデルです。Chia を `quickSessions` に入れることはしません（2.1節）。

## 1. 現状の整理

### 1.1 データの取得経路

| 対象 | 正となるデータ | 取得経路 | 更新の契機 |
|---|---|---|---|
| 単発セッション | `QuickStandaloneSession`（`src/types/kanban.ts:661`） | `.chiasma/workspace-state.json` と、ストリーム（`src/lib/sessionStream.ts`） | ターンのストリーム、保存、照合（`src/lib/workspaceSessionReconcile.ts`） |
| Epic の子セッション | `EpicSubItem`（`src/types/kanban.ts:555`） | 同上 | 同上 |
| セッションの会話 | `SessionLogEntry[]` | `sessionLogs`。64KB 以上は `logsLoaded: false` のスタブで遅延読込 | 同上 |
| Chia 本体の状態 | `ChiaStatusResponse` ＋ `ResidentStatusResponse` ＋ `ChiaBotsResponse` ＋ 要対応 → `deriveChiaActivityState`（`src/lib/chia.ts:1445`） | `/api/chia/status`、`/api/resident/status`、`/api/chia/bots`、`/api/resident/attention` を `refreshResidentState`（`src/App.tsx:6970`）でまとめて取得 | 15秒ごとのポーリング、フォーカス復帰（`src/App.tsx:7025`） |
| Chia の会話 | `ChiaChatMessage[]` | `/api/chia/chat`（`useChiaWorkspaceData`、`src/components/ChiaWorkspace.tsx:498`） | Chia 画面を開いている間、状態の `evaluatedAtEpoch` / `updatedAtEpoch` が変わるたびに全件を再取得 |
| Chia の活動 | `ChiaHistoryEntry[]`、`ChiaOperationRecord[]` | `/api/chia/history`、`/api/chia/operations` | 同上 |
| Chia の承認・提案 | `ChiaApprovalItem`（`src/lib/chia.ts:1929`）、`ChiaTaskProposal`（`:1950`） | `/api/chia/operations` | 同上 |
| 派生 Bot タスク | `ChiaBotTask`（`src/lib/chia.ts:299`） | `/api/chia/bots` | 15秒ごとのポーリング |

### 1.2 Chia だけが別扱いになっている箇所

1. 中央画面は `CenterMode` に追加した `"chia"` のモードで専用画面に切り替えている（`src/types/kanban.ts:1143`、`src/App.tsx:7078`）。選択中のセッションは解除される。
2. 要対応キューから遷移するときは、`stopReason` が `chia_approval_` で始まるか、`chia_production_deploy_failed` と一致するかで Chia 画面のタブに振り分けている（`src/App.tsx:10865`, `:10869`）。型 `SupervisorStopReason` の外にある文字列を、いったん `string` に戻して比べている。
3. Chia 画面からセッションを開く `onOpenSession(projectId, sessionId)` は常に `setSelectedQuickId` を呼ぶ（`src/App.tsx:10922`）。対象が Epic の子セッションだった場合は開けない。
4. 派生 Bot タスクの `sessionId` は依頼元のセッションを指す。Rust 側の `ChiaBotTask.session_id` が依頼元で、実際に動いているセッションは `execution_session_id`（`src-tauri/src/chia_bots.rs:201`, `:209`）。実行セッションの ID は `<session_id>--<task_id>` の形で作られ（`src-tauri/src/resident_agent.rs:5873`）、`spawn_direct_worktree_session_for_project`（`src-tauri/src/lib.rs:1786`）で起動される。この経路では `quickSessions` に行が追加されない。`/api/chia/bots` の応答には `executionSessionId` が含まれる（`src-tauri/src/chia_bots.rs:404`, `:936`）が、フロントの型 `ChiaBotTask` はそれを読んでいない。依頼元の ID は依頼の経路で次のように変わる。
   - 会話からの依頼: `chia-chat-<projectId>`（`src-tauri/src/resident_agent.rs:5469`）。実在するセッションではない
   - 画面からの依頼（`handleDelegateToChia`、`src/App.tsx:7051`）: 選択中のセッション。何も選択していなければ `chia-<projectId>` で、これも実在しない
   - 提案からの自動着手: 先に単発セッションを `quickSessions` に作り、その ID を依頼元として渡す（`src-tauri/src/resident_agent.rs:6390` 付近）
8. 派生 Bot の表示は3か所に分かれている。要対応キューの `ChiaBotsStrip`（`src/components/AttentionQueuePanel.tsx:135`）、ポップオーバーの `ChiaPopoverBotList`（`src/components/ChiaResidentPresence.tsx:40`）、Chia の会話の委任中の作業の欄（`src/components/ChiaWorkspace.tsx:218`）である。
5. 見た目の部品にも `chia-btn` / `chia-badge` / `chia-phase-pill` などの専用クラスを使っている。`.chia-badge` は `src/styles/01-base-sidebar-center.css:1334` と `src/styles/13-chia-workspace.css:511` の2か所で定義されている。Chia 画面のボタンにはインラインの `style={{ outline: "none" }}` がある。
6. ポーリングの `refreshResidentState` は、応答が前回と同じでも毎回 `setState` している。保守性ガイドラインの「変化がなければ `setState` しない」に反している（`docs/MAINTAINABILITY_GUIDELINES.md` 3章）。
7. 失敗の表示では、セッションは `SessionFailureBanner`（`src/components/SessionFailureBanner.tsx`）を使う。Chia の LLM エラーは `ChiaPopoverLlmError`（`ChiaResidentPresence.tsx:95`）と `ChiaSummaryLlmError`（`src/components/AttentionQueuePanel.tsx:388`）の2か所で、別々に描いている。

## 2. 共通エンティティの型とインターフェース

新しいファイル `src/lib/workEntity.ts` に置きます。`App.tsx` には新しい判定ロジックを書かず、組み立てとアダプタはこのファイルと `src/lib/workEntityAdapters/` にまとめます。型は既存の規約（`| undefined` の明示、型アサーションを使わない、`switch` の網羅チェック）に従います。

### 2.1 保存モデルではなく表示モデルにする理由

- `.agents/rules/architecture-and-cohesion-guardrails.md` の Single Continuum は「モードごとに別のセッション・タスクのモデルを作らない」ことを求めています。Chia を `quickSessions` に入れると、次の処理が Chia を本物のセッションとして扱ってしまいます。
  - 監督・自動再開（`src/lib/sessionSupervisor.ts`）
  - ボードの配置（`resolveBoardPlacement`、`src/lib/sessionStatus.ts:930`）
  - 照合（`src/lib/workspaceSessionReconcile.ts`）
  - 保存と Rust 側の `quickSessions` 走査（`src-tauri/src/resident_agent.rs` の複数箇所）
- 表示モデルにすれば、保存データの移行は要りません。旧クライアントとの互換も保たれます。
- Chia の正となるデータは今後も Rust 側（`chia.rs`、`chia_bots.rs`、`chia_chat.rs`、`chia_operations.rs`）に置きます。

### 2.2 識別子と種別

```ts
/** 一覧・遷移・選択で使う参照。文字列 ID だけで種別を推測しない。 */
export type WorkEntityRef =
  | { kind: "chia_resident" }
  | {
      kind: "chia_bot_task";
      taskId: string;
      projectId: string;
      botId: string;
      /** 依頼元。実在しない `chia-chat-<projectId>` や `chia-<projectId>` のこともある。 */
      originSessionId: string;
      /** 実際に動いているセッション（`<originSessionId>--<taskId>`）。起動前は undefined。 */
      executionSessionId?: string | undefined;
      /** 実行中・承認待ちの試行。中断の要求に要る。 */
      attemptId?: string | undefined;
    }
  | { kind: "quick_session"; sessionId: string; projectId?: string | undefined }
  | { kind: "epic_sub_item"; sessionId: string; epicId: string; projectId?: string | undefined };

export type WorkEntityKind = WorkEntityRef["kind"];

/** React の key・Map のキー・選択状態の比較に使う一意の文字列。 */
export function workEntityKey(ref: WorkEntityRef): string;
// chia_resident                 → "chia"
// chia_bot_task                 → "chia_bot_task:<projectId>:<taskId>"
// quick_session / epic_sub_item → "<kind>:<projectId ?? "">:<sessionId>"
```

- Chia 本体はプロジェクトをまたぐ1体なので、`projectId` を持ちません。
- 派生 Bot タスクの実行セッションは `quickSessions` に入らないので、セッションの行と二重には出ません。Bot タスクは依頼元の子として出します（4.2節）。
- Epic 自体（`EpicGroup`）は子を束ねる見出しとして今のまま残します。共通エンティティには含めません。

### 2.3 状態

```ts
/** 既存の SessionIndicatorTone に、Chia 由来の2値を足したもの。 */
export type WorkEntityTone = SessionIndicatorTone | "paused" | "offline";

export interface WorkEntityStatus {
  tone: WorkEntityTone;
  /** 行末やピルに出す短い文言（既存の badgeText / ChiaActivityState.label をそのまま使う）。 */
  label: string;
  /** 停止理由。セッションは SessionStopReason、Chia は承認待ち・LLM エラーなどを写す。 */
  stopReason: WorkEntityStopReason;
  /** 要対応の件数。0 のときは「!」を出す。 */
  attentionCount?: number | undefined;
  /** 作業内容の1行要約（ChiaActivityState.workSummary / EpicSubItem.stateSummary）。 */
  detail?: string | undefined;
  /** LLM・プロバイダーの失敗。表示は共通の失敗バナーで行う。 */
  failure?: WorkEntityFailure | undefined;
  updatedAtEpoch?: number | undefined;
}

export type WorkEntityStopReason =
  | SessionStopReason
  | "chia_approval_wait"
  | "chia_deploy_failed"
  | "chia_paused"
  | "chia_disabled";

export interface WorkEntityFailure {
  kindLabel: string;
  providerLabel: string;
  reason: string;
  recoveryAction: string;
  authRequired: boolean;
  retryable: boolean;
}
```

- `SessionIndicatorTone` そのものは変更しません。`WorkEntityTone` は上位の型として別に定義します。`resolveToneDotClass`（`src/lib/sessionStatusIndicator.ts:33`）は引数を `WorkEntityTone` に広げ、`paused` と `offline` の分岐を足します。網羅チェックがあるので、分岐を書き忘れれば型エラーで気づけます。
- `interrupted` は「アーカイブで止まったセッション」専用の意味（`src/types/kanban.ts:885` のコメント）なので、Chia の一時停止には使いません。
- `WorkEntityFailure` は `ChiaLlmErrorInfo`（`src/lib/chia.ts:148`）と `ChiaChatLlmError`（`:2218`）の共通部分です。セッション側の失敗（`findLatestErrorSinceLastUser` の結果）も、同じ型に写せる部分だけ写します。

### 2.4 履歴

```ts
/** 会話（人とエージェントのやり取り）。 */
export interface ConversationItem {
  id: string;
  role: "user" | "assistant" | "tool";
  content: string;
  /** 表示用の時刻。epoch 秒に統一し、表示の書式は描画側で決める。 */
  timestampEpoch?: number | undefined;
  provider?: string | undefined;
  modelId?: string | undefined;
  failure?: WorkEntityFailure | undefined;
  /** Chia の会話で委任したタスクの要約。セッションでは空。 */
  delegatedTasks: readonly string[];
}

/** 活動（巡回・判断・操作の実行や却下）。会話とは別の一覧で出す。 */
export interface ActivityItem {
  id: string;
  timestampEpoch: number;
  /** 同じ内容が続いたときの最終時刻と回数（ChiaHistoryEntry の集約をそのまま使う）。 */
  lastTimestampEpoch?: number | undefined;
  count?: number | undefined;
  category: "patrol" | "decision" | "operation";
  outcome: string;
  outcomeLabel: string;
  summary: string;
  reason?: string | undefined;
  target?: WorkEntityRef | undefined;
  projectName?: string | undefined;
}

/** 会話の出どころ。セッションは SessionLogEntry[] をそのまま返し、ChatTimeline が読む。 */
export type ConversationSource =
  | { kind: "session_logs"; sessionId: string; source: HistorySource<SessionLogEntry> }
  | { kind: "items"; source: HistorySource<ConversationItem> };

export interface WorkEntityHistory {
  conversation: ConversationSource;
  activity: HistorySource<ActivityItem>;
}

/** 取得と購読の共通の口（2.7節）。中央画面だけが getHistory を呼び、一覧の描画では履歴を読まない。 */

/** 遅延読込と全件取得の違いを吸収する。 */
export type HistorySource<T> =
  | { state: "unsupported" }
  | { state: "not_loaded"; load: () => Promise<void> }
  | { state: "loading" }
  | { state: "ready"; items: readonly T[] }
  | { state: "error"; message: string };
```

- 履歴は `WorkEntity` に持たせず、`WorkEntitySource.getHistory(ref)` で中央画面を開いたときに取得します。一覧を描くたびに会話を読まないためです。Chia 本体は `{ kind: "items" }` と活動の両方、派生 Bot タスクは実行セッションの会話（取得経路は8章の未決事項）を返します。
- セッションの会話は `{ kind: "session_logs" }` として、今のまま `SessionLogEntry[]` を `ChatTimeline` に渡します。保存済みのログは配列の参照をそのまま返します。`logsLoaded: false` で外部化されたログがあるとき（App の遅延読込と同じ条件）だけ `not_loaded` にし、読込は呼び出し側から注入する `requestSessionLogs` に頼みます。`ChatTimeline` はツール呼び出し・サブエージェント・Orchestrator・Goal の表示を持つので、`ConversationItem` に変換すると情報が落ちます。共有するのは、`ChatTimeline` の中にある吹き出しとメタ情報の部品だけです（5.3節）。
- 活動の記録は `ChatTimeline` に混ぜません。会話の読み流しと監査の確認は、目的が違うからです。セッションには今のところ活動の系統がないので、`activity: { state: "unsupported" }` にします。

### 2.5 実行できる操作

```ts
/** 中央画面で開く区画。Chia では ChiaWorkspaceTab に対応する。 */
export type WorkEntitySection =
  | "conversation"
  | "activity"
  | "proposals"
  | "approvals"
  | "permissions"
  | "karte";

/** 操作の要求。操作ごとに要る値を持たせ、ハンドラ側で推測しない。 */
export type WorkEntityActionRequest =
  | { id: "open"; target?: WorkEntityRef | undefined; section?: WorkEntitySection | undefined }
  | { id: "rename" }
  | { id: "pin" }
  | { id: "archive" }
  | { id: "stop_session" }
  | { id: "pause_resident" }
  | { id: "resume_resident" }
  | { id: "retry_evaluate" }
  | { id: "open_settings" }
  | { id: "open_provider_login" }
  | { id: "pause_bot"; botId: string }
  | { id: "resume_bot"; botId: string }
  | { id: "interrupt_bot"; taskId: string; attemptId: string };

export interface WorkEntityAction {
  request: WorkEntityActionRequest;
  label: string;
  /** 押せない場合の理由。undefined なら押せる。 */
  disabledReason?: string | undefined;
  /** 影響が個別の行にとどまらない操作（Chia 全体の一時停止など）。確認を挟む。 */
  scope: "entity" | "global";
  tone?: "default" | "primary" | "danger" | undefined;
}

/** 承認は操作の一覧に入れず、承認待ちの項目ごとに扱う。Chia は複数件を同時に持てる。 */
export type WorkEntityApproval =
  | { kind: "session_tool"; sessionId: string; approval: PendingApprovalItem }
  | { kind: "chia_operation"; item: ChiaApprovalItem };

export type WorkEntityApprovalResponse =
  | { kind: "session_tool"; response: InteractiveApprovalResponse }
  | { kind: "chia_operation"; approvalId: string; approved: boolean; rejectReason?: string | undefined };

export interface WorkEntityActionHandlers {
  onAction: (ref: WorkEntityRef, request: WorkEntityActionRequest) => void;
  onRespondApproval: (response: WorkEntityApprovalResponse) => void;
}

/** 一覧・要対応キュー・Chia 画面からの遷移をここに集める。 */
export function openWorkEntity(ref: WorkEntityRef, section?: WorkEntitySection): void;
```

- 操作の一覧は実体ごとにアダプタが返します。描画側は `disabledReason` を見るだけで、種別による分岐は書きません。
- セッションの停止（`stop_session`）は、今は入力欄の停止ボタン（`PromptComposer` の `onStop`、`src/components/PromptComposer.tsx:65`）から `handleStopSession`（`src/App.tsx:7710`）を呼んでいます。操作の一覧に入れて、ヘッダーからも同じ処理を呼べるようにします。
- 派生 Bot の一時停止・再開は `/api/chia/bots/control`（`src-tauri/src/server/resident_routes.rs:377`）、中断は `/api/chia/bots/complete` に `taskId` と `attemptId` を送る処理（`:298`、`docs/ARCHITECTURE_SPINE.md` の「派生Botの中断と旧クライアントの互換性」）に対応づけます。
- `openWorkEntity` の `section` で、Chia の承認タブや活動タブを直接開けるようにします。要対応キューの項目の `ref` と `section` は `src/lib/residentAgent.ts` で API の応答を読み込むときに1回だけ `stopReason`（`chia_approval_*`、`chia_production_deploy_failed`）から決めます。API の形は変えないので、文字列を見る場所はこの読み込みの1か所に限ります。
- 承認は外枠（見出し・対象・根拠・ボタン列）だけを共有し、処理は分けます。

| | セッションの承認 | Chia の承認 |
|---|---|---|
| 型 | `PendingApprovalItem` | `ChiaApprovalItem` |
| 何を承認するか | ツールやコマンドの実行要求 | マージ・Issue のクローズ・本番デプロイなどの操作 |
| 固有の入力 | 「ハーネスに許可ルールを保存する」 | 却下理由、`snapshotFingerprint` |
| 固有の状態 | なし | `invalidated`（承認前に対象が変わった） |
| API | 既存のセッション承認 | `/api/chia/operations/approve`、`/reject` |

- セッションの `ApprovalMode`（`ask_permission` / `auto_approve`）と、Chia の操作別許可（`deny` / `ask` / `auto`、`src/lib/residentAgent.ts:8`）は、意味が違うので統合しません。
- `pause_resident` は Chia 全体に効くので `scope: "global"` にします。Chia の行に出しても、その行だけの操作とは扱いません。

#### 実行できない操作の扱い（段階4で実装）

- その実体に無い操作は、操作の一覧に入れません。Chia の名前変更・ピン留め・アーカイブ・停止、セッションの一時停止・再評価・設定がこれに当たります。一覧に無い操作は、行・ヘッダー・ポップオーバーのどこにも出ません。押せない状態で並べることもしません。
- 操作はあるが今は押せない場合は、アダプタが `disabledReason` を付けます。ボタンは押せない状態で出し、理由をツールチップに出します。今あるのは次の2つです。
  - Chia に接続できない間（phase が `disconnected`）の一時停止・再開・再評価。理由は「Chia に接続できません」。画面を開く操作と設定は手元で済むので押せる
  - 停止を要求して応答を待っているセッションの停止。理由は「停止しています」
- 置き場所ごとに出す操作と順は `src/lib/workEntityActions.ts` の `ROW_ACTION_IDS` / `HEADER_ACTION_IDS` / `POPOVER_ACTION_IDS` / `FAILURE_ACTION_IDS` で決めます。描画（`WorkEntityActionBar`）は、この順に実体が持つ操作だけを並べ、種別では分岐しません。ヘッダーは Chia とセッションで同じ一覧を使います。
- `scope: "global"` の操作は、実行の前に確認を挟みます（`useWorkEntityActionRunner`）。一時停止と再開は、今の状態を反転させず、押した要求のとおりに `setResidentPaused(true / false)` を送ります。設定画面の一時停止のボタンだけは段階4bまで例外で、確認を挟まずに今の状態を反転させます。

### 2.6 共通エンティティ本体

```ts
export interface WorkEntity {
  ref: WorkEntityRef;
  title: string;
  /** 一覧で親として表示する実体（Bot タスクの依頼元など）。 */
  parent?: WorkEntityRef | undefined;
  agent?: AgentKind | undefined;
  status: WorkEntityStatus;
  actions: readonly WorkEntityAction[];
  /** 承認待ちの項目。セッションは0〜1件、Chia 本体は複数件になりうる。 */
  approvals: readonly WorkEntityApproval[];
  /** 種別固有の表示を差し込む場所。共通部品はこの中身を解釈しない。 */
  extension: WorkEntityExtension;
}

export type WorkEntityExtension =
  | { kind: "chia_resident"; appearance: ChiaAppearanceConfig | undefined; activeBotCount: number }
  | { kind: "chia_bot_task"; role: ChiaBotRole; objective: string }
  | { kind: "quick_session"; session: QuickStandaloneSession; pinned: boolean }
  | { kind: "epic_sub_item"; item: EpicSubItem; epicName: string };
```

セッションは元のデータをそのまま持たせます。`SessionLinkBadges` などの既存の部品に、変換せずに渡せるようにするためです。

- `open` の `target` は、開く先が実体そのものと違う場合に使います。派生 Bot タスクの `open` は依頼元（`parent`）を指します。

### 2.7 取得と購読の口

```ts
export interface WorkEntitySnapshot {
  /** Chia 本体、派生 Bot タスク、単発セッション、Epic の子の順。 */
  entities: readonly WorkEntity[];
  byKey: ReadonlyMap<string, WorkEntity>;
}

export interface WorkEntitySource {
  getSnapshot: () => WorkEntitySnapshot;
  getEntity: (ref: WorkEntityRef) => WorkEntity | undefined;
  getHistory: (ref: WorkEntityRef) => WorkEntityHistory;
  loadHistory: (ref: WorkEntityRef) => Promise<void>;
  subscribe: (listener: () => void) => () => void;
}
```

- 実装は `createWorkEntityStore()`（`src/lib/workEntityStore.ts`）です。React に依存せず、`useSyncExternalStore(store.subscribe, store.getSnapshot)` にそのまま渡せます。
- 入力は呼び出し側が `updateSessions`（quickSessions・epics・managedRunStates）、`updateChia`（`ChiaActivityState` と Chia の各 API 応答）、`updateChiaHistory`（Chia 画面が取得済みの会話・活動）で渡します。ストア自身はポーリングしません。
- 内容が変わらない限り、`getSnapshot` と `getHistory` は同じ参照を返し、通知もしません。セッションは入力の参照で比べます。Chia はポーリングのたびに新しいオブジェクトになるので、内容で比べます。そのとき、`deriveChiaActivityState` が現在時刻を入れる `activity.updatedAtEpoch` は比較から外します。
- Chia の会話と活動は、`loadHistory` で `/api/chia/chat`、`/api/chia/history`、`/api/chia/operations` をまとめて取得します。会話か操作の取得が `null` なら `error` にし、もう一度 `loadHistory` を呼べば取り直します。

## 3. Chia 固有の情報を共通モデルへ対応づける方法

アダプタは `src/lib/workEntityAdapters/` に置き、1ファイル1種別にします。どれも純粋関数とし、単体テストを付けます。

| アダプタ | 入力 | 出力 |
|---|---|---|
| `fromQuickSession` | `QuickStandaloneSession`、`managedRunStates` | `WorkEntity`（状態は既存の `resolveQuickSessionPlacement` → `resolveSessionStatusIndicator` の結果を使う） |
| `fromEpicSubItem` | `EpicSubItem`、`EpicGroup`、`managedRunStates` | 同上 |
| `fromChiaResident` | `ChiaActivityState`、`ChiaStatusResponse`、`ChiaOperationsResponse` | `WorkEntity` |
| `fromChiaBotTask` | `ChiaBotTask`、`ChiaBotInstance`、セッション ID から `WorkEntityRef` を引く索引（`buildSessionRefIndex`） | `WorkEntity`。`parent` は4.2節の規則で決める。親の参照には種別と `epicId` が要るので、ID の集合ではなく索引を渡す |
| `toConversationItem` | `ChiaChatMessage` | `ConversationItem` |
| `toActivityItems` | `ChiaHistoryEntry[]`、`ChiaOperationRecord[]`、セッションの索引 | `ActivityItem[]`（`lastTimestampEpoch ?? timestampEpoch` の降順）。札は既存の活動パネルと同じく、操作の記録は結果、巡回・判断は種類（`eventType`）から付ける |

### 3.1 状態の対応表（Chia 本体）

| `ChiaActivityPhase` | `tone` | `stopReason` | 補足 |
|---|---|---|---|
| `monitoring` | `idle` | `none` | 巡回中。動作はしているが、作業はしていない |
| `judging` | `running` | `none` | |
| `delegating` | `running` | `none` | |
| `executing` | `running` | `none` | |
| `waiting_human` | `attention` | `chia_approval_wait` | `attentionCount` は承認待ちの件数（`runtimeSummary.pendingApprovalCount`） |
| `completed` | `done` | `none` | `latestOutcome` が失敗なら `attention` / `error`（`chiaActivityPhaseToMood` の失敗判定、`src/components/ChiaAvatar.tsx:94` と同じ規則） |
| `paused` | `paused` | `chia_paused` | 新設の tone |
| `disabled` | `paused` | `chia_disabled` | ラベルで区別する（「未設定」など） |
| `disconnected` | `offline` | `disconnected` | 新設の tone |
| （どの phase でも）`llmError.authRequired` | `auth` | `auth_required` | phase より優先する。ただし今の画面と同じく、`paused` と `disabled` では LLM エラーを出さない（`resolveVisibleChiaLlmError`） |

### 3.2 状態の対応表（派生 Bot タスク）

`botTaskStatusToMood`（`src/components/ChiaAvatar.tsx:105`）の区分をもとにします。ただし、この関数は `failed` を既定の `paused` に入れていますが、共通モデルでは失敗を要対応として扱います。

| `ChiaBotTask.status` | `tone` | `stopReason` |
|---|---|---|
| `queued` | `idle` | `none` |
| `running` | `running` | `none` |
| `awaiting_approval`、`approval_wait` | `attention` | `chia_approval_wait` |
| `paused` | `paused` | `chia_paused` |
| `completed` | `done` | `none` |
| `failed` | `attention` | `error` |
| それ以外 | `idle` | `none`（ラベルに元の値を出す） |

### 3.3 項目の対応表

| 共通モデル | 単発セッション | Epic の子 | Chia 本体 | 派生 Bot タスク |
|---|---|---|---|---|
| `ref` | `quick_session` / `id` | `epic_sub_item` / `id` / `epicId` | `chia_resident` | `chia_bot_task` / `id` / `botId` / `projectId` / `sessionId` / `executionSessionId` / `attemptId` |
| `title` | `title` | `title` | 固定の「Chia」 | `objective` の1行目 |
| `parent` | なし | なし（Epic の見出しで束ねる） | なし | `originSessionId` が実在するセッションならそれ。実在しなければ `chia_resident` |
| `agent` | `agent` | `assignedAgent` | `modelSpec.agent` | `ChiaBotInstance.agent` |
| `status.label` | `badgeText` | `badgeText` | `ChiaActivityState.label` | 状態の日本語ラベル |
| `status.detail` | `summary` | `stateSummary` | `workSummary`（対象があれば `formatChiaTargetLabel` を前に付ける） | `resultSummary` / `errorMessage` |
| `status.failure` | 最新のエラーログ | 同左 | `activity.llmError` | なし |
| `status.updatedAtEpoch` | `lastAgentEventAt`（ミリ秒なので秒に直す） | 同左 | `activity.updatedAtEpoch` | `updatedAtEpoch` |
| 会話 | `session_logs`（`ChatTimeline` のまま） | 同左 | `ChiaChatMessage[]` → `ConversationItem` | 実行セッション（`executionSessionId`）の会話。取得経路は未決（8章） |
| 活動 | `unsupported` | `unsupported` | `ChiaHistoryEntry` ＋ `ChiaOperationRecord` | `unsupported` |
| 操作 | open / rename / pin / archive / stop_session（実行中） | open / rename / archive / stop_session（実行中） | open / pause_resident または resume_resident / retry_evaluate（LLM エラー時。今のポップオーバーと同じ） / open_settings / open_provider_login（認証エラー時） | open（依頼元へ） / pause_bot または resume_bot / interrupt_bot（実行中か承認待ちで `attemptId` があるとき） |
| 承認 | `pendingApproval`（0〜1件） | 同左 | `ChiaApprovalItem` の `pending`（複数件） | なし |

### 3.4 共通モデルに載せない Chia 固有の情報

次の情報は Chia にしかありません。`WorkEntityExtension` と Chia 画面のタブに残します。

- 外見（`ChiaAppearanceConfig`、`ChiaAvatar`）
- カルテ（`ChiaKarteResponse`、`ChiaKarteSection`）
- 操作別の許可（`ChiaPermissionsPanel`）
- 成長と方針の調整（`ChiaGrowthResponse`、要対応キューの `ChiaInsightsRow`）
- 新しいタスクの提案（`ChiaTaskProposal`、`ChiaProposalsPanel`）
- 巡回の統計（`ChiaRuntimeSummary`、`ChiaWorkspaceMetrics`）

## 4. 一覧

### 4.1 方針

- サイドバーの行は `WorkEntityRow` に統一します。今の `SidebarQuickRow` と `SidebarSubSessionTree` の行は中身を `WorkEntityRow` に置き換えます。ドラッグ、インライン名前変更、ホバーの操作ボタンはそのまま残します。
- Chia 本体はサイドバー上部に固定する1行（`WorkEntityRow` の `variant="pinned"`）にします。今の `ChiaDockCard` の大きさ（アバター 28px と2行の文字）はそのまま固定行の見た目に引き継ぎます。行末の状態表示は `SessionStatusMark` に揃えます。
- ヘッダーのピル（`compactHeader`）は、同じ `WorkEntity` を受け取る `WorkEntityStatusPill` に置き換えます。
- 画面ごとに同じ情報を3か所に出さないこと（UI ガードレール 1-4）を守るため、Chia の作業内容は固定行と Chia 画面のヘッダーにだけ出します。

### 4.2 派生 Bot タスクの出し方

実行セッションは `quickSessions` に入らないので、置き場所は依頼元（`originSessionId`）だけで決めます。

1. 依頼元が実在するセッションの場合は、その行の子として表示します。画面から選択中のセッションに依頼したものと、提案から自動着手したもの（先に作られた単発セッションが依頼元になる）がここに入ります。
2. 依頼元が `chia-chat-<projectId>`（会話からの依頼）や `chia-<projectId>`（何も選択せずに画面から依頼）のように実在しない場合は、Chia の固定行の子として折りたたんで表示します。
3. 今の Bot の表示3か所（1.2節の8）は、この子行と Chia 画面の会話の委任中の作業の欄にまとめます。要対応キューの `ChiaBotsStrip` とポップオーバーの `ChiaPopoverBotList` も同じ `WorkEntity` を描く表示に置き換えます。

## 5. 共通 UI コンポーネントの構成

```
LeftSidebar
├─ WorkEntityRow variant="pinned"        … Chia 本体（旧 ChiaDockCard）
│   └─ WorkEntityRow variant="child"     … 依頼元がない派生 Bot タスク
└─ セッション一覧
    ├─ SidebarEpicRow（Epic の見出しは現状維持）
    │   └─ WorkEntityRow variant="child" … Epic の子
    └─ WorkEntityRow                     … 単発セッション
        └─ WorkEntityRow variant="child" … 派生 Bot タスク

WorkEntityRow
├─ WorkEntityKindIcon                    … IconCodeSession / IconEpic / ChiaAvatar(size=20)
├─ タイトル（インライン編集は rename 操作がある場合のみ）
├─ WorkEntityActionBar mode="hover"
└─ SessionStatusMark                     … tone から点・鍵・件数・輪を描く（既存）

中央画面（Chia 画面とセッション画面で共通の骨組み）
WorkEntityStage
├─ WorkEntityHeader                      … アイコン・タイトル・WorkEntityStatusPill・WorkEntityActionBar mode="header"
├─ WorkFailureBanner                     … SessionFailureBanner を汎用化。Chia の LLM エラー表示2か所もこれにする
├─ タブ（Chia のみ: 会話 / 活動 / 提案 / 承認 / 許可 / カルテ）
│   ├─ 会話: セッションは ChatTimeline、Chia は ConversationView
│   ├─ 活動: ActivityList
│   └─ 承認: ApprovalCardShell × 種別ごとの中身
└─ 入力欄（セッションは PromptComposer、Chia は既存の簡易入力）
```

### 5.1 新しく作る部品

| 部品 | 置き場所 | 役割 | 元になる既存コード |
|---|---|---|---|
| `WorkEntityRow` | `src/components/WorkEntityRow.tsx` | 一覧の1行 | `SidebarQuickRow`、`ChiaDockCard` |
| `WorkEntityKindIcon` | 同上 | 種別のアイコン | `IconCodeSession`、`ChiaAvatar` |
| `WorkEntityStatusPill` | `src/components/WorkEntityStatusPill.tsx` | ヘッダーで使う、文字付きの状態表示 | `.chia-phase-pill`、`QuickSessionStage` のバッジ |
| `WorkEntityActionBar` | `src/components/WorkEntityActionBar.tsx` | `WorkEntityAction[]` からボタンを並べる（`hover` / `header` の2モード） | 行のホバーボタン、`ChiaWorkspaceHeader` のボタン |
| `WorkFailureBanner` | `src/components/SessionFailureBanner.tsx` を改名・汎用化 | LLM・プロバイダー失敗の表示 | `SessionFailureBanner`、`ChiaPopoverLlmError`、`ChiaSummaryLlmError` |
| `ConversationView` | `src/components/ConversationView.tsx` | `ConversationItem[]` の吹き出し表示 | `ChatTimeline` の `UserTurnBubble`、`ResponseGroupAssistantRow` |
| `ActivityList` | `src/components/ActivityList.tsx` | `ActivityItem[]` の時系列表示 | `ChiaHistoryPanel` |
| `ApprovalCardShell` | `src/components/ApprovalCardShell.tsx` | 承認カードの外枠 | `InteractiveApprovalCard`、`ChiaApprovalsPanel` のカード |

### 5.2 状態表示の見た目

- `SessionStatusMark` は形で状態を区別する方針（色だけに頼らない）なので、追加する2つの tone にも形を決めます。
  - `paused`: 中が空の輪に一時停止の2本線（`IconPause` 相当の 1.4px ストローク SVG）
  - `offline`: 破線の輪
- `.chia-phase-pill--*` の色は `WorkEntityStatusPill` の tone 別クラス（`.status-pill--running` など）に移し、`mini-health-dot` と同じ色の値を使います。
- `.chia-badge` の2重定義は1か所にまとめます。`style={{ outline: "none" }}` はクラス側の指定に移します。

### 5.3 `ChatTimeline` との関係

`ChatTimeline` は `React.memo` を保つべき重量部品です（`.agents/rules/maintainability-and-performance-guardrails.md` 2章）。Chia の会話を流し込むことはしません。吹き出しの部品だけを `src/components/conversation/` に切り出して、`ChatTimeline` と `ConversationView` の両方から使います。切り出しは描画の結果を変えない作業なので、既存のスナップショットや Playwright の画面確認で差がないことを確かめます。

## 6. 既存セッション機能への影響範囲

### 6.1 変更するもの

| ファイル | 変更内容 | 段階 |
|---|---|---|
| `src/lib/workEntity.ts`（新規） | 型、`workEntityKey`、取得と購読の口 | 1 |
| `src/lib/workEntityAdapters/*.ts`（新規） | 3章のアダプタと単体テスト | 1 |
| `src/lib/workEntityStore.ts`（新規） | `createWorkEntityStore`（2.7節） | 1 |
| `src/lib/chiaLabels.ts`（新規） | Chia の札・対象・LLM エラーの表示規則を部品から移す | 1 |
| `src/lib/sessionStatusIndicator.ts` | `resolveToneDotClass` の引数を `WorkEntityTone` に広げる | 2 |
| `src/components/SessionStatusMark.tsx` | `paused` / `offline` の描画 | 2 |
| `src/styles/01-base-sidebar-center.css`、`src/styles/13-chia-workspace.css` | tone 別クラスの追加、`.chia-badge` の統合、phase ピルの置き換え | 1〜2 |
| `src/components/SidebarSessionRows.tsx` | 行の中身を `WorkEntityRow` にする | 2 |
| `src/components/ChiaResidentPresence.tsx` | `ChiaDockCard` を固定行に置き換え、ヘッダーのピルを `WorkEntityStatusPill` にする。ポップオーバーは残し、中の `ChiaPopoverBotList` は Bot タスクの `WorkEntity` を描く表示にする | 2 |
| `src/components/AttentionQueuePanel.tsx` | `ChiaBotsStrip` を Bot タスクの `WorkEntity` を描く表示にする | 2 |
| `src/components/LeftSidebar.tsx` | 固定行の配置と、Bot タスクの子行を渡す | 2 |
| `src/lib/chia.ts` | `ChiaBotTask` に `executionSessionId` を足す（`/api/chia/bots` はすでに返している。`src-tauri/src/chia_bots.rs:404`, `:936`） | 1 |
| `src/lib/workEntity.ts` | `openWorkEntity` の遷移規則 | 4 |
| `src/components/ChatTimeline.tsx` | 吹き出し部品の切り出し（描画結果は変えない） | 3 |
| `src/components/ChiaWorkspace.tsx`、`src/components/ChiaActivityPanel.tsx` | 会話を `ConversationView`、活動を `ActivityList`、承認を `ApprovalCardShell` にする。ヘッダーを `WorkEntityHeader` にする | 3〜4 |
| `src/components/InteractiveApprovalCard.tsx` | 外枠を `ApprovalCardShell` にする | 4 |
| `src/components/SessionFailureBanner.tsx`、`src/components/AttentionQueuePanel.tsx` | `WorkFailureBanner` への統合 | 4 |
| `src/App.tsx` | `stopReason` の前方一致による振り分け（`:10865`）と、`onOpenSession`（`:10922`）を `openWorkEntity(ref, section)` の呼び出しに置き換える。`handleStopSession`（`:7710`）を `stop_session` の操作から呼べるように配線する。新しい判定は書かない | 4 |
| `src/lib/residentAgent.ts`、`src/lib/sessionSupervisor.ts` | 要対応の項目に `ref: WorkEntityRef` と `section` を足す。`chia_approval_*` などの文字列から決めるのは `residentAgent.ts` で応答を読み込む所（`toSupervisorStopReason` の呼び出し元、`src/lib/residentAgent.ts:244`, `:282`）だけにする | 4 |

### 6.2 変えないもの

- 保存データ: `.chiasma/workspace-state.json`、`.chiasma/sessions/<id>.json`、`~/.chiasma/chia-*.json` の形
- Rust 側の API: `src-tauri/src/server/resident_routes.rs:841` から `:947` の `/api/resident/*` と `/api/chia/*`。フロントが読む項目を1つ増やすだけ（`executionSessionId`）で、エンドポイントの追加はない。`bun run check:wiring` の対象も増えない
- 監督・自動再開・ボード配置・照合の判定（`sessionSupervisor.ts`、`sessionStatus.ts`、`workspaceSessionReconcile.ts`）
- `ChatTimeline` の機能（ツール呼び出し、サブエージェント、Orchestrator、Goal、遅延読込）
- Chia 固有のタブ（提案・許可・カルテ）の中身
- Engine と Provider の対等性: 表示層だけの変更なので、Direct / Orchestrator / Goal / Subagent と `claude_code` / `codex` / `antigravity` の扱いに差は生まれない

### 6.3 壊してはいけないもの

- 既存の `data-testid`: `chia-resident-dock`、`chia-dock-avatar`、`chia-dock-phase`、`chia-dock-work`、`chia-header-pill`、`chia-workspace`、`chia-ws-phase`、`chia-ws-pause-btn`、`chia-ws-settings-btn`、`chia-chat-panel`、`chia-chat-messages`、`chia-chat-llm-error`、`chia-history-panel`、`chia-history-empty`、`chia-approvals-panel`、`chia-approval-<id>`。置き換え後の部品でも同じ ID を出す
- `document.documentElement.dataset["chiaPhase"]`（`src/App.tsx:7013`）。`src/` と `scripts/` に参照箇所は見つからないが、外から参照されていても困らないように残す
- サイドバーの行の操作: ドラッグで Epic へ合流、ダブルクリックで名前変更、ピン留め、アーカイブ、IME 変換中の Enter を無視する処理
- `SessionStatusMark` の `aria-label` と `title`（状態の文言を読み上げる）
- 重量部品の `React.memo` と、プロパティの参照の安定性。アダプタの結果は `useMemo` でまとめ、行ごとに新しい配列を渡さない

## 7. 移行手順

段階ごとに単独でマージできる大きさにします。各段階で `bun run lint`、`bun run check:wiring`、`CHIASMA_DIST_DIR="$(mktemp -d)" bun run check` を通し、画面の変更がある段階では `bun run qa:bridge` で分離したブリッジに対して Playwright の画面確認を行います。

### 段階1: 型・アダプタ・取得と購読の口（実装済み）

既存の画面の挙動は変えません。

- `workEntity.ts`、アダプタ、`workEntityStore.ts` と単体テスト（`scripts/test-work-entity-adapters.test.ts`、`scripts/test-work-entity-store.test.ts`）を追加した。3章の対応表をそのままテストケースにしている
- `ChiaBotTask.executionSessionId` を読むようにした（参照に要るため、段階2から前倒し）
- アダプタから使うため、`formatChiaOutcomeLabel`、`formatChiaTargetLabel`、LLM エラーの表示規則を部品から `src/lib/chiaLabels.ts` に移した。表示の結果は変わらない
- 段階2に送ったもの: `resolveToneDotClass` の引数の拡張と、`SessionStatusMark` の `paused` / `offline` の描画。形が未決（8章の5）で、描画を足すと画面確認が要るため
- 戻し方: 追加だけなので、コミットを戻すだけで済む

### 段階2: 一覧（行と状態表示は実装済み。残りは段階2b）

実装したこと:

- `SessionStatusMark` に `paused`（2本線の輪、`IconPause`）と `offline`（破線の輪）を足した。文言を隣に出す `WorkEntityStatusPill` のために、読み上げを重ねない `decorative` も足した。`resolveToneDotClass` は広げていない。ボードの点は今もセッションの tone しか受け取らず、広げると戻り値の型だけが増えるため
- `WorkEntityRow`（`src/components/WorkEntityRow.tsx`）で、単発セッション・Epic の子・Chia 本体の行を描く。Epic の見出しの行は現状のまま
- セッションの行は置き換え前と同じマークアップになる（属性の順とクラスの空白を除いて一致することを確かめた）
- 行の操作ボタンは `entity.actions` から作らず、種別ごとのボタンをスロットで渡す。アダプタの操作の一覧と今の行のボタンが一致しないため（Epic の子には名前変更のボタンがない、ピン留めの文言が違う）。`WorkEntityActionBar` は段階4で入れる
- セッションの行はストアを購読せず、行の中でアダプタ（`fromQuickSession` / `fromEpicSubItem`）を `useMemo` で呼ぶ。ストアはエフェクトで更新するので行の `qs` より1描画遅れ、セッションが変わるたびに全件を組み直すため。アダプタには行ごとに解決済みの `managedStatus` を渡せるようにした
- Chia 本体は `ChiaDockCard` の代わりに `WorkEntityRow variant="pinned"` で描く。2行目に状態の文言と作業内容を出す（判断中・委任中・実行中は行末の形が同じなので、文言で区別する）。Chia 画面を開いているときは選択中にする
- ヘッダーのピル、ポップオーバーの見出し、Chia 画面のヘッダー（`chia-ws-phase`）、要対応キューの Chia の状態（`chia-banner-phase`）を `WorkEntityStatusPill` にした。`.chia-phase-pill` と旧カードの CSS は消した
- 行のアバターの表情を今と同じ規則で決めるため、`WorkEntityExtension` の Chia 本体に `phase`、派生 Bot タスクに `taskStatus` を足した
- 確認: 単体テスト `scripts/test-work-entity-row.test.tsx`（9つの phase と認証エラーの形、6.3節の `data-testid`）。分離したブリッジで、行の名前変更・ピン留め・Epic への合流・アーカイブ・ポップオーバー・Chia 画面の選択・一時停止・ヘッダーのピルを確かめ、9つの phase と認証エラーを撮影した

段階2bに分けたもの:

- 派生 Bot タスクの子行（4.2節）。App から `createWorkEntityStore` に入力を渡し、`useSyncExternalStore` で子の一覧を購読する配線が要る。ストアは今、セッションが変わるたびに Chia の実体も組み直すので、子の一覧の参照が変わらないようにキャッシュを足してから配線する。`ChiaPopoverBotList` と `ChiaBotsStrip` の置き換えも同じ段階で行う
- `refreshResidentState` の `setState` の抑制（1.2節の6）。Chia 画面の `useChiaWorkspaceData` は `chiaActivity.updatedAtEpoch` の変化で会話と活動を取り直している。この値は `deriveChiaActivityState` が現在時刻で埋めるので、ポーリングのたびに `setState` していることが再取得の契機になっている。抑制すると Chia 画面の15秒ごとの更新が止まるため、先に再取得の契機を明示的なポーリングの回数に分ける

当初の計画:

- `WorkEntityTone` の `paused` / `offline` を `resolveToneDotClass` と `SessionStatusMark` に足す
- App の `quickSessions`・`epics`・Chia の状態を `createWorkEntityStore` に渡し、行は `useSyncExternalStore` で購読する
- `WorkEntityRow` を作り、単発セッションと Epic の子の行を置き換える
- `ChiaDockCard` を固定行に、ヘッダーのピルを `WorkEntityStatusPill` に置き換える
- `ChiaBotTask.executionSessionId` を読み、4.2節の規則（依頼元で置き場所を決める）で子行を出す
- `refreshResidentState` で、応答が前回と同じなら `setState` しないようにする（1.2節の6）
- 確認: 6.3節の `data-testid` が残っていること。Chia の9つの phase と認証エラーの見た目をすべて撮影して確かめる
- 戻し方: 行の部品を差し替えただけなので、コミットを戻せば元の見た目に戻る

### 段階3: 履歴（実装済み）

実装したこと:

- `ChatTimeline` から吹き出しの外枠を `src/components/conversation/ConversationBubbles.tsx` に切り出した（`ConversationUserBubble`、`ConversationAssistantRow`、`ConversationCopyButton`）。返信の推敲（`useReplyPolish`）、画像、送信状態の中身は `ChatTimeline` に残したので、Chia の会話は推敲の流れに入らない。マークアップは切り出し前と同じ
- Chia の会話を `ConversationView`（`src/components/ConversationView.tsx`）で描く。`ChiaChatMessage` を `toConversationItem` で写し、セッションと同じ `.chat-msg-row` の吹き出しにした。改行は `MarkdownMessage` が `<br>` で保つ
- Chia の活動を `ActivityList`（`src/components/ActivityList.tsx`）で描く。巡回・判断と操作の記録を `toActivityItems` で新しい順の1本にした。操作の記録だけ、結果ごとの札の色を残している
- 時刻の書式を `src/lib/epochFormat.ts` の `formatEpochShort` に移し、会話・活動・巡回時刻で共有した
- `data-testid`（`chia-chat-messages`、`chia-chat-msg-<role>`、`chia-chat-llm-error`、`chia-chat-retry-btn`、`chia-history-panel`、`chia-history-empty`）は残した
- Chia 画面は、今のところストア（`getHistory`）を通さず、`useChiaWorkspaceData` が取得した値をアダプタで写している。ストアを App に配線するのは段階2bで、そのときに `getHistory` に置き換える
- 確認: 単体テスト `scripts/test-work-entity-actions.test.tsx`（会話と活動の描画）。分離したブリッジで、90件のログを持つセッションを開き、描画される行が48件に抑えられること、20フレームのスクロールが331ミリ秒で済むことを確かめた。Chia の会話（失敗と再試行を含む）と活動を撮影した

### 段階4: 操作と遷移（実装済み。失敗表示の統合は段階4b）

実装したこと:

- `WorkEntityActionBar`（`src/components/WorkEntityActionBar.tsx`）で、`WorkEntity.actions` からボタンを並べる。行のホバー（アイコン）と、ヘッダー・ポップオーバー・失敗表示（文字）の2つの形がある。使っている所は次のとおり
  - サイドバーのセッションの行（ピン留め・名前変更・アーカイブ）。Epic の子の行にも名前変更のボタンが出るようになった（対応表 3.3 のとおり）
  - セッションのヘッダー（実行中の停止）と Chia 画面のヘッダー（一時停止・再開・設定）。同じ `HEADER_ACTION_IDS` を使う
  - Chia のポップオーバー（開く・一時停止・再開・設定と、LLM エラーの認証設定・再評価）
  - Chia 画面の「動けない理由」の欄（再開・認証設定・再評価）
  - 要対応キューの Chia の欄（一時停止・再開と、LLM エラーの認証設定・再評価）
- 押したときの処理は `useWorkEntityDispatch`（`src/hooks/useWorkEntityDispatch.tsx`）の1か所に集めた（設定画面の一時停止を除く）。サイドバーの行も、行ごとのハンドラではなくこの入口を呼ぶ。要求の振り分けは `runWorkEntityAction`、開く先の決定は `resolveWorkEntityOpen`（どちらも `src/lib/workEntityActions.ts`）の純粋関数で、App は既存のハンドラを渡すだけにした。派生 Bot の一時停止・再開・中断も、`/api/chia/bots/control` と `/api/chia/bots/complete` に振り分けてある（画面に出すのは段階2bの子行から）
- 要対応キューの項目に `ref` と `section` を足した。Chia の承認待ち・本番反映の失敗は、`mergeResidentAttentionItems` が丸める前の `stopReason` から決める（`resolveResidentAttentionTarget`）。以前は `toSupervisorStopReason` で `needs_input` に丸めた後で前方一致を見ていたため、承認 ID をセッションとして開こうとしていた
- Chia 画面から開くセッションは、今のプロジェクトで Epic に合流していれば Epic の子として開く。別のプロジェクトのセッションは、切り替えるまで Epic を引けないので、参照の種別のとおりに開く
- 再評価と認証設定は、一時停止中や未設定で失敗の表示を隠しているときも、今の判断で起きた失敗（`activity.llmError`）があれば出す。状態の応答に残った古い失敗は、表示と同じく使わない
- Chia 画面のタブは `{ tab, seq }` で要求する。同じタブを続けて求められても切り替わる
- `ApprovalCardShell`（`src/components/ApprovalCardShell.tsx`）で、ツール実行の承認と Chia の操作の承認の外枠（見出し・本文・ボタン列と読み上げの名前）を揃えた。見た目は今のクラスを受け取るので変えていない
- `.chia-btn` に `outline: none` を移し、書き直したボタンからインラインの指定を外した
- 確認: 単体テスト `scripts/test-work-entity-actions.test.tsx`（実行できない操作が出ないこと、押せない操作と理由、確認を挟む操作、一時停止と再開の向き、派生 Bot の API の振り分け、開く先、要対応キューの読み込み）。分離したブリッジ（停止しない模擬の `claude`）で、行のボタン（ピン留め、単発と Epic の子の名前変更、アーカイブ）、ヘッダーからの停止（`/api/session/stop` を呼ぶ）、一時停止と再開の確認と `{"paused":true}` / `{"paused":false}` の送信、要対応キューから「Chia の承認待ち」「本番反映の失敗」「Epic の子セッション」「別のプロジェクトの単発セッション」（切り替えてから開く）を開けること、要対応キューの Chia の欄で一時停止と再開の確認が出て要求が送られること、LLM エラーの再評価と認証設定が動くことを確かめた

段階4bに分けたもの:

- `WorkFailureBanner` への統合。`SessionFailureBanner`、ポップオーバーの LLM エラー、要対応キューの `ChiaSummaryLlmError` の見た目を1つにする。ボタンはすでに共通の操作を通している
- 設定画面の一時停止は、まだ `handleToggleResidentPause`（今の状態の反転）を呼んでいる。設定画面は Chia の操作の一覧を持たないので、共通の操作に置き換えるかは設定画面の作り直しと合わせて決める
- 別のプロジェクトの単発セッションが Epic に合流していた場合に、切り替え後に引き直す

## 8. 未決事項

1. 派生 Bot タスクの子行を初期状態で開いておくか、折りたたむか。件数が多い場合のために、折りたたみを初期値にする案が有力です。段階2bで決めます。
2. （決定）Chia の固定行は、今のカードと同じ位置（プロジェクトの見出しの外、`LeftSidebar.tsx` の検索ボタンの下）に置きます。Chia はプロジェクトをまたぐためです。ポップオーバーは `position: absolute` なので、スクロールする一覧の中に入れると切れることも理由です。
3. セッションにも活動の系統（PR の自動対応、自動再開の記録など）を持たせるか。持たせる場合は `ActivityList` をそのまま使えますが、記録元の API が必要です。
4. Chia の会話を、セッションと同じく `.chiasma/sessions/` の形式で外部化するか。今は全件取得なので、件数が増えると重くなります。
5. （決定）`paused` は2本線の輪、`offline` は破線の輪にしました。どちらも灰色で、色ではなく形で区別します。
6. 派生 Bot タスクの実行セッション（`<originSessionId>--<taskId>`）の会話を、フロントからどの API で読むか。実行セッションは `quickSessions` に入らないため、今の画面には開く先がありません。既存のセッションのログ取得の経路で読めるかを確かめ、読めなければ取得の API を足すかどうかを決めます。決まるまでは Bot タスクの `open` は依頼元を開きます。
