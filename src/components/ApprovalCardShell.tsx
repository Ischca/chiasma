import React from "react";

export interface ApprovalCardShellClassNames {
  root: string;
  head: string;
  actions: string;
}

/**
 * 承認カードの外枠（見出し・本文・ボタン列）。セッションのツール実行の承認と、Chia の操作の承認で共有する。
 * 承認の処理と固有の入力（ハーネスへの恒久登録、却下理由）は呼び出し側に残す（設計書 2.5節）。
 * 見た目は今のクラスを `classNames` で受け取り、外枠を揃えても描画を変えない。
 */
export function ApprovalCardShell(props: {
  /** 読み上げで、何の承認かを伝える名前。 */
  label: string;
  classNames: ApprovalCardShellClassNames;
  head: React.ReactNode;
  children: React.ReactNode;
  actions: React.ReactNode;
  testId?: string | undefined;
}) {
  const { classNames } = props;
  return (
    <div className={classNames.root} role="group" aria-label={props.label} data-testid={props.testId}>
      <div className={classNames.head}>{props.head}</div>
      {props.children}
      <div className={classNames.actions}>{props.actions}</div>
    </div>
  );
}
