import React, { useCallback, useMemo, useRef, useState } from "react";
import type { WorkEntity, WorkEntityAction, WorkEntityRef } from "../lib/workEntity";
import {
  describeActionConfirmation,
  pickWorkEntityActions,
  type WorkEntityActionConfirmation,
  type WorkEntityActionId,
} from "../lib/workEntityActions";
import { ConfirmDialog } from "./ConfirmDialog";
import { IconClose, IconEdit, IconPin } from "./Icons";

export type WorkEntityActionHandler = (
  entity: WorkEntity,
  action: WorkEntityAction,
  event: React.MouseEvent<HTMLButtonElement>
) => void;

/**
 * - `row`: 一覧の行のホバーに出すアイコンボタン
 * - `text`: ヘッダー・ポップオーバー・失敗表示に出す文字のボタン（見た目は `buttonClassName` で決める）
 */
export type WorkEntityActionBarMode = "row" | "text";

export interface WorkEntityActionBarProps {
  entity: WorkEntity;
  /** 出す操作とその順。実体が持たない操作は出さない。 */
  ids: readonly WorkEntityActionId[];
  mode: WorkEntityActionBarMode;
  onAction: WorkEntityActionHandler;
  buttonClassName?: string | undefined;
  /** `tone: "primary"` の操作に足すクラス。 */
  primaryClassName?: string | undefined;
  /** `tone: "primary"` 以外の操作に足すクラス。 */
  secondaryClassName?: string | undefined;
  testIds?: Partial<Record<WorkEntityActionId, string>> | undefined;
}

const ROW_ICONS: Partial<Record<WorkEntityActionId, { icon: React.ReactNode; className: string }>> = {
  pin: { icon: <IconPin />, className: "row-hover-pin-btn" },
  rename: { icon: <IconEdit />, className: "row-hover-edit-btn" },
  archive: { icon: <IconClose />, className: "row-hover-delete-btn" },
};

function joinClasses(...names: readonly (string | false | undefined)[]): string {
  return names.filter(Boolean).join(" ");
}

function ActionButton(props: {
  entity: WorkEntity;
  action: WorkEntityAction;
  mode: WorkEntityActionBarMode;
  onAction: WorkEntityActionHandler;
  buttonClassName?: string | undefined;
  primaryClassName?: string | undefined;
  secondaryClassName?: string | undefined;
  testId?: string | undefined;
}) {
  const { entity, action, mode } = props;
  const id = action.request.id;
  const rowIcon = mode === "row" ? ROW_ICONS[id] : undefined;
  const className = rowIcon
    ? joinClasses(rowIcon.className, action.active && "pinned")
    : joinClasses(
        props.buttonClassName,
        action.tone === "primary" ? props.primaryClassName : props.secondaryClassName
      );
  return (
    <button
      type="button"
      className={className}
      title={action.disabledReason ?? action.label}
      aria-label={action.ariaLabel ?? action.label}
      aria-pressed={action.active}
      disabled={action.disabledReason !== undefined}
      data-action={id}
      data-tone={action.tone}
      data-testid={props.testId}
      onClick={(event) => props.onAction(entity, action, event)}
    >
      {rowIcon ? rowIcon.icon : action.label}
    </button>
  );
}

/**
 * `WorkEntity.actions` からボタンを並べる。Chia とセッションで同じ部品を使い、種別では分岐しない。
 * 押せるかどうかは `disabledReason` だけで決める。
 */
export const WorkEntityActionBar = React.memo<WorkEntityActionBarProps>((props) => {
  const { entity, ids, mode, onAction, buttonClassName, primaryClassName, secondaryClassName, testIds } = props;
  const actions = useMemo(() => pickWorkEntityActions(entity, ids), [entity, ids]);
  return (
    <>
      {actions.map((action) => (
        <ActionButton
          key={action.request.id}
          entity={entity}
          action={action}
          mode={mode}
          onAction={onAction}
          buttonClassName={buttonClassName}
          primaryClassName={primaryClassName}
          secondaryClassName={secondaryClassName}
          testId={testIds?.[action.request.id]}
        />
      ))}
    </>
  );
});

interface PendingConfirmation {
  ref: WorkEntityRef;
  action: WorkEntityAction;
  copy: WorkEntityActionConfirmation;
}

/**
 * 操作の実行口。`scope: "global"` の操作は確認を挟んでから `execute` を呼ぶ。
 * 返す `onAction` の参照は変わらないので、メモ化した部品にそのまま渡せる。
 */
export function useWorkEntityActionRunner(
  execute: (ref: WorkEntityRef, action: WorkEntityAction) => void
): { onAction: WorkEntityActionHandler; dialog: React.ReactNode } {
  const executeRef = useRef(execute);
  executeRef.current = execute;
  const [pending, setPending] = useState<PendingConfirmation | null>(null);

  const onAction = useCallback<WorkEntityActionHandler>((entity, action, event) => {
    event.stopPropagation();
    const copy = describeActionConfirmation(entity, action);
    if (copy) {
      setPending({ ref: entity.ref, action, copy });
      return;
    }
    executeRef.current(entity.ref, action);
  }, []);

  const cancel = useCallback(() => setPending(null), []);
  const confirm = useCallback(() => {
    setPending(null);
    if (pending) executeRef.current(pending.ref, pending.action);
  }, [pending]);

  const dialog = (
    <ConfirmDialog
      open={pending !== null}
      title={pending?.copy.title ?? ""}
      message={pending?.copy.message ?? ""}
      confirmLabel={pending?.copy.confirmLabel}
      onConfirm={confirm}
      onCancel={cancel}
    />
  );
  return { onAction, dialog };
}
