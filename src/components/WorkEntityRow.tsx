import React from "react";
import type { WorkEntity } from "../lib/workEntity";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  chiaActivityPhaseToMood,
  deriveBotAvatarConfig,
  toBotRoleSafe,
} from "./ChiaAvatar";
import { IconCodeSession } from "./Icons";
import { SessionStatusMark } from "./SessionStatusMark";

/**
 * 一覧の1行。セッション（単発・Epic の子）、Chia 本体、派生 Bot タスクを同じ骨組みで描く。
 * - `default`: 単発セッション
 * - `child`: Epic の子・派生 Bot タスク（字を少し小さく、余白を詰める）
 * - `pinned`: Chia 本体（アバターを大きくし、2行目に状態と作業内容を出す）
 * 行の操作ボタンは種別ごとに違うので `actions` で受け取り、この部品は中身を解釈しない。
 */
export type WorkEntityRowVariant = "default" | "child" | "pinned";

type RootAttributes = Pick<
  React.HTMLAttributes<HTMLDivElement>,
  "title" | "draggable" | "onDragStart" | "onDragEnd"
> & { "data-testid"?: string | undefined };

type TriggerAttributes = Pick<
  React.ButtonHTMLAttributes<HTMLButtonElement>,
  "onClick" | "onDoubleClick" | "aria-expanded"
> & { "data-testid"?: string | undefined };

export interface WorkEntityRowProps {
  entity: WorkEntity;
  variant?: WorkEntityRowVariant | undefined;
  selected?: boolean | undefined;
  /** 種別のアイコン。省略すると `WorkEntityKindIcon` の既定を使う。出さない場合は null。 */
  icon?: React.ReactNode;
  /** タイトルの下に出す2行目（`pinned` と Bot タスクの子行で使う）。 */
  detail?: React.ReactNode;
  /** 名前の変更中に、ボタンの代わりに出す入力欄。渡すと操作ボタンも隠す。 */
  editor?: React.ReactNode;
  actions?: React.ReactNode;
  actionsClassName?: string | undefined;
  /** 行末の件数表示。省略すると状態の `attentionCount` を使う。 */
  attentionCount?: number | undefined;
  rootProps?: RootAttributes | undefined;
  triggerProps?: TriggerAttributes | undefined;
}

const VARIANT_CLASS: Record<WorkEntityRowVariant, string> = {
  default: "",
  child: "sub-session-item",
  pinned: "work-entity-row--pinned",
};

function joinClasses(...names: readonly (string | false | undefined)[]): string {
  return names.filter(Boolean).join(" ");
}

export const WorkEntityKindIcon = React.memo<{ entity: WorkEntity; size?: number | undefined; testId?: string | undefined }>(
  ({ entity, size, testId }) => {
    const ext = entity.extension;
    switch (ext.kind) {
      case "quick_session":
        return (
          <span className="quick-kind-icon" title="単発セッション">
            <IconCodeSession />
          </span>
        );
      case "epic_sub_item":
        return null;
      case "chia_resident":
        return (
          <span className="work-entity-kind-icon">
            <ChiaAvatar
              config={ext.appearance}
              mood={chiaActivityPhaseToMood(ext.phase)}
              size={size ?? 20}
              testId={testId}
            />
          </span>
        );
      case "chia_bot_task":
        return (
          <span className="work-entity-kind-icon">
            <ChiaAvatar
              config={deriveBotAvatarConfig(toBotRoleSafe(ext.role))}
              mood={botTaskStatusToMood(ext.taskStatus)}
              size={size ?? 16}
              testId={testId}
            />
          </span>
        );
    }
  }
);

function RowLabel(props: { title: string; detail: React.ReactNode }) {
  if (props.detail === undefined || props.detail === null) {
    return <span className="session-text">{props.title}</span>;
  }
  return (
    <span className="work-entity-row-text">
      <span className="session-text">{props.title}</span>
      <span className="work-entity-row-detail">{props.detail}</span>
    </span>
  );
}

export const WorkEntityRow = React.memo<WorkEntityRowProps>((props) => {
  const { entity, variant = "default", editor } = props;
  const { title, status } = entity;
  const icon = props.icon === undefined ? <WorkEntityKindIcon entity={entity} /> : props.icon;
  const editing = editor !== undefined && editor !== null;
  return (
    <div
      className={joinClasses("session-item-btn", VARIANT_CLASS[variant], props.selected && "selected")}
      {...props.rootProps}
    >
      {editing ? (
        editor
      ) : (
        <button
          type="button"
          className="session-item-trigger"
          aria-label={`${title}（${status.label}）`}
          title={`${status.label}: ${title}`}
          {...props.triggerProps}
        >
          {icon}
          <RowLabel title={title} detail={props.detail} />
        </button>
      )}
      {!editing && props.actions !== undefined && (
        <div className={joinClasses("session-item-actions", props.actionsClassName)}>{props.actions}</div>
      )}
      <SessionStatusMark indicator={status} attentionCount={props.attentionCount ?? status.attentionCount} />
    </div>
  );
});
