import React, { useState } from "react";
import {
  updateChiaOperationSettings,
  type ChiaOperationSettingsPatch,
} from "../lib/chia";
import {
  type ChiaActionPermission,
  type ChiaOperationPermissions,
  type ResidentPermission,
  type ResidentProjectStatus,
} from "../lib/residentAgent";
import { isImeComposingEvent } from "../lib/ime";

export interface ChiaPermissionsPanelProps {
  projects: readonly ResidentProjectStatus[];
  onRefresh: () => Promise<void>;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<boolean>)
    | undefined;
}

type OpKey = keyof ChiaOperationPermissions;

interface OpMeta {
  key: OpKey;
  label: string;
  description: string;
  highImpact: boolean;
  autoImpactNote: string;
}

const OPERATION_METADATA: readonly OpMeta[] = [
  {
    key: "prMerge",
    label: "PRマージ",
    description: "CI成功・競合なし・レビュー完了・SHA一致を確認してPRをマージ",
    highImpact: true,
    autoImpactNote: "条件を満たした PR を人間の確認なしで自動マージします。",
  },
  {
    key: "issueClose",
    label: "Issueクローズ",
    description: "対応 PR のマージが確認できた Issue のみを完了としてクローズ",
    highImpact: true,
    autoImpactNote: "対応 PR のマージ確認後、対象 Issue を自動でクローズします。",
  },
  {
    key: "productionDeploy",
    label: "本番反映",
    description: "このプロジェクトに登録された本番反映コマンドのみを実行",
    highImpact: true,
    autoImpactNote: "PR マージ後に登録済みの本番反映コマンドを自動実行します。",
  },
  {
    key: "proposeNewTask",
    label: "新規タスクの提案",
    description: "未着手 Issue などの根拠を付けて新しい作業を提案",
    highImpact: false,
    autoImpactNote: "",
  },
  {
    key: "autoStartNewTask",
    label: "新規タスクの自動着手",
    description: "根拠のある未着手タスクのセッションを自動起動（上限・重複防止あり）",
    highImpact: false,
    autoImpactNote: "",
  },
];

const PERM_CHOICES: readonly { id: ChiaActionPermission; label: string }[] = [
  { id: "deny", label: "不許可" },
  { id: "ask", label: "毎回承認" },
  { id: "auto", label: "自動" },
];

const BASE_PERM_CHOICES: readonly { id: ResidentPermission; label: string }[] = [
  { id: "observe", label: "監視のみ" },
  { id: "auto_resume", label: "自動再開" },
  { id: "auto_fix", label: "CI・レビュー自動修正" },
];

interface PendingAutoConfirm {
  projectId: string;
  projectName: string;
  opKey: OpKey;
  opLabel: string;
  impactNote: string;
}

function ProjectPermissionCard(props: {
  proj: ResidentProjectStatus;
  savingId: string | null;
  onPatch: (projectId: string, patch: Omit<ChiaOperationSettingsPatch, "projectId">) => Promise<void>;
  onRequestAutoConfirm: (confirm: PendingAutoConfirm) => void;
}) {
  const { proj, savingId, onPatch, onRequestAutoConfirm } = props;
  const [deployCmd, setDeployCmd] = useState(proj.productionDeployCommand ?? "");
  const [maxStarts, setMaxStarts] = useState(String(proj.maxConcurrentAutoStarts));
  const perms = proj.operationPermissions;
  const isSaving = savingId === proj.projectId;

  return (
    <div className="chia-perm-card" data-testid={`chia-perm-card-${proj.projectId}`}>
      <div className="chia-perm-card-head">
        <div className="chia-perm-card-title-wrap">
          <span className="chia-perm-card-title">{proj.projectName}</span>
          <span className={`chia-status-chip ${proj.enabled ? "is-on" : "is-off"}`}>
            {proj.enabled ? "監視有効" : "無効"}
          </span>
        </div>
        <button
          type="button"
          style={{ outline: "none" }}
          className={`chia-btn ${proj.enabled ? "chia-btn--subtle" : "chia-btn--primary"}`}
          data-testid={`chia-perm-toggle-${proj.projectId}`}
          disabled={isSaving}
          onClick={() => void onPatch(proj.projectId, { enabled: !proj.enabled })}
        >
          {proj.enabled ? "無効にする" : "有効にする"}
        </button>
      </div>

      <div className="chia-perm-section">
        <div className="chia-perm-section-label">基本の常駐権限（セッション復旧・PR修正）</div>
        <div className="chia-seg-group">
          {BASE_PERM_CHOICES.map((choice) => (
            <button
              key={choice.id}
              type="button"
              style={{ outline: "none" }}
              className={`chia-seg-btn ${proj.permission === choice.id ? "is-active" : ""}`}
              data-testid={`chia-base-perm-${proj.projectId}-${choice.id}`}
              disabled={isSaving}
              onClick={() => void onPatch(proj.projectId, { permission: choice.id })}
            >
              {choice.label}
            </button>
          ))}
        </div>
      </div>

      <div className="chia-perm-section">
        <div className="chia-perm-section-label">操作別の許可設定</div>
        <div className="chia-op-list">
          {OPERATION_METADATA.map((meta) => {
            const current = perms[meta.key];
            return (
              <div key={meta.key} className="chia-op-row" data-testid={`chia-op-row-${proj.projectId}-${meta.key}`}>
                <div className="chia-op-info">
                  <div className="chia-op-name">{meta.label}</div>
                  <div className="chia-op-desc">{meta.description}</div>
                </div>
                <div className="chia-seg-group">
                  {PERM_CHOICES.map((choice) => (
                    <button
                      key={choice.id}
                      type="button"
                      style={{ outline: "none" }}
                      className={`chia-seg-btn ${current === choice.id ? "is-active" : ""}`}
                      data-testid={`chia-op-${proj.projectId}-${meta.key}-${choice.id}`}
                      disabled={isSaving}
                      onClick={() => {
                        if (choice.id === "auto" && meta.highImpact && current !== "auto") {
                          onRequestAutoConfirm({
                            projectId: proj.projectId,
                            projectName: proj.projectName,
                            opKey: meta.key,
                            opLabel: meta.label,
                            impactNote: meta.autoImpactNote,
                          });
                          return;
                        }
                        void onPatch(proj.projectId, {
                          operationPermissions: { [meta.key]: choice.id },
                        });
                      }}
                    >
                      {choice.label}
                    </button>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <div className="chia-perm-extras">
        <div className="chia-perm-extra-field">
          <label className="chia-perm-section-label" htmlFor={`deploy-cmd-${proj.projectId}`}>
            本番反映コマンド（未登録なら実行不可）
          </label>
          <div className="chia-inline-form">
            <input
              id={`deploy-cmd-${proj.projectId}`}
              type="text"
              className="chia-input"
              placeholder="例: bun run deploy:prod"
              value={deployCmd}
              onChange={(e) => setDeployCmd(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposingEvent(e)) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void onPatch(proj.projectId, {
                    productionDeployCommand: deployCmd.trim() || null,
                  });
                }
              }}
            />
            <button
              type="button"
              style={{ outline: "none" }}
              className="chia-btn chia-btn--subtle"
              disabled={isSaving}
              onClick={() =>
                void onPatch(proj.projectId, {
                  productionDeployCommand: deployCmd.trim() || null,
                })
              }
            >
              保存
            </button>
          </div>
        </div>
        <div className="chia-perm-extra-field chia-perm-extra-field--small">
          <label className="chia-perm-section-label" htmlFor={`max-starts-${proj.projectId}`}>
            自動着手の同時上限 (1-5)
          </label>
          <div className="chia-inline-form">
            <input
              id={`max-starts-${proj.projectId}`}
              type="number"
              min={1}
              max={5}
              className="chia-input"
              value={maxStarts}
              onChange={(e) => setMaxStarts(e.target.value)}
            />
            <button
              type="button"
              style={{ outline: "none" }}
              className="chia-btn chia-btn--subtle"
              disabled={isSaving}
              onClick={() => {
                const parsed = Number.parseInt(maxStarts, 10);
                if (!Number.isNaN(parsed) && parsed >= 1 && parsed <= 5) {
                  void onPatch(proj.projectId, { maxConcurrentAutoStarts: parsed });
                }
              }}
            >
              更新
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

export const ChiaPermissionsPanel = React.memo<ChiaPermissionsPanelProps>((props) => {
  const { projects, onRefresh, onUpdateProjectResident } = props;
  const [savingId, setSavingId] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<PendingAutoConfirm | null>(null);

  const handlePatch = async (
    projectId: string,
    patch: Omit<ChiaOperationSettingsPatch, "projectId">
  ) => {
    setSavingId(projectId);
    setErrorMsg(null);
    try {
      const updated = await updateChiaOperationSettings({ projectId, ...patch });
      if (!updated) {
        setErrorMsg("許可設定の保存に失敗しました");
      } else {
        if (onUpdateProjectResident && (patch.enabled !== undefined || patch.permission !== undefined)) {
          await onUpdateProjectResident(projectId, {
            enabled: updated.enabled,
            permission: updated.permission,
          });
        }
        await onRefresh();
      }
    } finally {
      setSavingId(null);
    }
  };

  return (
    <div className="chia-perm-panel" data-testid="chia-permissions-panel">
      {errorMsg && <div className="chia-inline-error">{errorMsg}</div>}
      {pendingConfirm && (
        <div className="chia-confirm-banner" data-testid="chia-auto-confirm-banner">
          <div className="chia-confirm-title">
            「{pendingConfirm.projectName}」の「{pendingConfirm.opLabel}」を自動にしますか？
          </div>
          <div className="chia-confirm-body">{pendingConfirm.impactNote}</div>
          <div className="chia-confirm-actions">
            <button
              type="button"
              style={{ outline: "none" }}
              className="chia-btn chia-btn--danger"
              data-testid="chia-auto-confirm-accept"
              onClick={() => {
                const target = pendingConfirm;
                setPendingConfirm(null);
                void handlePatch(target.projectId, {
                  operationPermissions: { [target.opKey]: "auto" },
                });
              }}
            >
              影響を確認して自動にする
            </button>
            <button
              type="button"
              style={{ outline: "none" }}
              className="chia-btn chia-btn--subtle"
              data-testid="chia-auto-confirm-cancel"
              onClick={() => setPendingConfirm(null)}
            >
              キャンセル
            </button>
          </div>
        </div>
      )}
      {projects.length === 0 ? (
        <div className="chia-empty-state">表示できるプロジェクトがありません。</div>
      ) : (
        <div className="chia-perm-grid">
          {projects.map((proj) => (
            <ProjectPermissionCard
              key={proj.projectId}
              proj={proj}
              savingId={savingId}
              onPatch={handlePatch}
              onRequestAutoConfirm={(c) => setPendingConfirm(c)}
            />
          ))}
        </div>
      )}
    </div>
  );
});
