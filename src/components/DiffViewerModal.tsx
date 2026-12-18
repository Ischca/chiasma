import React, { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { apiFetch, BRIDGE_BASE_URL } from "../lib/api";
import { isImeComposingEvent } from "../lib/ime";
import { useDialogFocus } from "../lib/useDialogFocus";
import type { DiffModalState } from "../types/kanban";
import {
  IconAlertTriangle,
  IconBolt,
  IconBranch,
  IconClose,
  IconCommit,
  IconExternalIde,
  IconMerge,
  IconSparkles,
} from "./Icons";

type VerifyResult = boolean | { passed?: boolean | undefined } | undefined;

export interface DiffViewerModalProps {
  diffModalState: DiffModalState | null;
  verificationStatus?: "passed" | "failed" | "running" | null | undefined;
  sessionId?: string | undefined;
  epicId?: string | undefined;
  onClose: () => void;
  onVerifyWorktreeWithHarness: (params: {
    worktreePath: string;
    branch: string;
    title: string;
  }) => VerifyResult | Promise<VerifyResult>;
  onCommitWorktree: (
    worktreePath: string,
    branch: string,
    title: string,
    message?: string
  ) => void | Promise<void>;
  onCreatePrFromWorktree: (
    worktreePath: string,
    branch: string,
    title: string
  ) => void | Promise<void>;
  onMergeWorktreeToBase: (
    branch: string,
    sessionId?: string,
    epicId?: string
  ) => void | Promise<void>;
  onOpenInExternalApp: (
    app: "antigravity" | "cursor" | "vscode" | "terminal" | "finder",
    worktreePath: string,
    branch: string
  ) => void;
}

type RefreshedDiffState = Pick<
  DiffModalState,
  "loading" | "diffText" | "additions" | "deletions" | "modifiedFiles"
>;

interface ModalSplitRow {
  kind: "hunk" | "pair";
  hunkText?: string | undefined;
  left?: { kind: "del" | "ctx" | "empty"; text: string } | undefined;
  right?: { kind: "add" | "ctx" | "empty"; text: string } | undefined;
}

function isDiffHeaderLine(ln: string): boolean {
  return (
    ln.startsWith("diff --git") ||
    ln.startsWith("index ") ||
    ln.startsWith("---") ||
    ln.startsWith("+++")
  );
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function parseWorktreeDiffResponse(raw: unknown): RefreshedDiffState {
  const data = isRecord(raw) ? raw : {};
  const diff = typeof data["diff"] === "string" && data["diff"].trim()
    ? data["diff"]
    : "（差分はありません — Working tree clean）";
  const additions = typeof data["additions"] === "number" ? data["additions"] : 0;
  const deletions = typeof data["deletions"] === "number" ? data["deletions"] : 0;
  const modifiedRaw = data["modified_files"];
  const modifiedFiles = Array.isArray(modifiedRaw)
    ? modifiedRaw.filter((item): item is string => typeof item === "string")
    : [];
  return { loading: false, diffText: diff, additions, deletions, modifiedFiles };
}

function collectModalDiffRun(
  lines: string[],
  startIndex: number,
  prefix: "-" | "+",
  headerPrefix: "---" | "+++"
): { collected: string[]; nextIndex: number } {
  const collected: string[] = [];
  let i = startIndex;
  while (i < lines.length) {
    const cur = lines[i];
    if (!cur || !cur.startsWith(prefix) || cur.startsWith(headerPrefix)) break;
    collected.push(cur.slice(1));
    i++;
  }
  return { collected, nextIndex: i };
}

function buildModalSplitRows(lines: string[]): ModalSplitRow[] {
  const out: ModalSplitRow[] = [];
  let i = 0;
  while (i < lines.length) {
    const ln = lines[i];
    if (ln === undefined || isDiffHeaderLine(ln)) {
      i++;
      continue;
    }
    if (ln.startsWith("@@")) {
      out.push({ kind: "hunk", hunkText: ln });
      i++;
      continue;
    }
    if (!ln.startsWith("+") && !ln.startsWith("-")) {
      const ctx = ln.startsWith(" ") ? ln.slice(1) : ln;
      out.push({
        kind: "pair",
        left: { kind: "ctx", text: ctx },
        right: { kind: "ctx", text: ctx },
      });
      i++;
      continue;
    }
    const delRun = collectModalDiffRun(lines, i, "-", "---");
    const addRun = collectModalDiffRun(lines, delRun.nextIndex, "+", "+++");
    i = addRun.nextIndex;
    const maxLen = Math.max(delRun.collected.length, addRun.collected.length);
    for (let j = 0; j < maxLen; j++) {
      const delLine = delRun.collected[j];
      const addLine = addRun.collected[j];
      out.push({
        kind: "pair",
        left: delLine !== undefined ? { kind: "del", text: delLine } : { kind: "empty", text: "" },
        right: addLine !== undefined ? { kind: "add", text: addLine } : { kind: "empty", text: "" },
      });
    }
  }
  return out;
}

export const DiffViewerModal: React.FC<DiffViewerModalProps> = ({
  diffModalState,
  verificationStatus = null,
  sessionId,
  epicId,
  onClose,
  onVerifyWorktreeWithHarness,
  onCommitWorktree,
  onCreatePrFromWorktree,
  onMergeWorktreeToBase,
  onOpenInExternalApp,
// eslint-disable-next-line complexity -- 大規模既存モーダルコンポーネントのため段階的に分割予定
}) => {
  const isOpen = Boolean(diffModalState?.open);
  const titleId = useId();
  useDialogFocus(isOpen, ".diff-modal-card");

  const [busyAction, setBusyAction] = useState<
    "verify" | "commit" | "pr" | "merge" | null
  >(null);
  const [localVerificationStatus, setLocalVerificationStatus] = useState<
    "passed" | "failed" | "running" | null
  >(null);
  const [refreshedDiff, setRefreshedDiff] =
    useState<RefreshedDiffState | null>(null);
  const [commitMessage, setCommitMessage] = useState("");
  const [generatingCommitMsg, setGeneratingCommitMsg] = useState(false);
  const [mergeConflictFiles, setMergeConflictFiles] = useState<string[]>([]);
  const [mergeCheckError, setMergeCheckError] = useState<string | null>(null);
  const [viewMode, setViewMode] = useState<"unified" | "split">("unified");
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const fileBlockRefs = useRef<Record<string, HTMLDivElement | null>>({});

  useEffect(() => {
    setBusyAction(null);
    setLocalVerificationStatus(null);
    setRefreshedDiff(null);
    setSelectedFile(null);
    setMergeConflictFiles([]);
    setMergeCheckError(null);
  }, [
    diffModalState?.open,
    diffModalState?.branch,
    diffModalState?.worktreePath,
    diffModalState?.diffText,
  ]);

  useEffect(() => {
    if (!isOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposingEvent(e)) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [isOpen, onClose]);

  const refreshDiffState = useCallback(async () => {
    if (!diffModalState?.open) return;
    const { worktreePath, branch } = diffModalState;
    setRefreshedDiff((prev) => ({
      loading: true,
      diffText: prev?.diffText ?? diffModalState.diffText,
      additions: prev?.additions ?? diffModalState.additions,
      deletions: prev?.deletions ?? diffModalState.deletions,
      modifiedFiles: prev?.modifiedFiles ?? diffModalState.modifiedFiles,
    }));
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/diff`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: worktreePath,
          branch,
        }),
      });
      const raw: unknown = await res.json();
      setRefreshedDiff(parseWorktreeDiffResponse(raw));
    } catch {
      setRefreshedDiff((prev) =>
        prev ? { ...prev, loading: false } : null
      );
    }
  }, [diffModalState]);

  const activeDiffText = refreshedDiff?.diffText ?? diffModalState?.diffText ?? "";
  const fileSections = useMemo(() => {
    if (!activeDiffText.trim()) return [];
    const blocks = activeDiffText.split(/(?=^diff --git )/m).filter(Boolean);
    return blocks.map((block, idx) => {
      const headerMatch = block.match(/^diff --git a\/(.+?) b\/(.+?)(?:\n|$)/);
      const filePath = headerMatch?.[2] ?? `section-${idx}`;
      return { filePath, block };
    });
  }, [activeDiffText]);

  if (!diffModalState?.open) return null;

  const activeDiff: DiffModalState = refreshedDiff
    ? { ...diffModalState, ...refreshedDiff }
    : diffModalState;
  const effectiveVerificationStatus =
    verificationStatus ?? localVerificationStatus;
  const actionsDisabled = busyAction !== null || activeDiff.loading;

  const handleVerify = async () => {
    if (actionsDisabled) return;
    setBusyAction("verify");
    setLocalVerificationStatus("running");
    try {
      const result = await onVerifyWorktreeWithHarness({
        worktreePath: activeDiff.worktreePath,
        branch: activeDiff.branch,
        title: activeDiff.title,
      });
      if (typeof result === "boolean") {
        setLocalVerificationStatus(result ? "passed" : "failed");
      } else if (
        result &&
        typeof result === "object" &&
        typeof result.passed === "boolean"
      ) {
        setLocalVerificationStatus(result.passed ? "passed" : "failed");
      } else {
        setLocalVerificationStatus(null);
      }
      await refreshDiffState();
    } catch {
      setLocalVerificationStatus("failed");
    } finally {
      setBusyAction(null);
    }
  };

  const handleCommit = async () => {
    if (actionsDisabled) return;
    setBusyAction("commit");
    try {
      await onCommitWorktree(
        activeDiff.worktreePath,
        activeDiff.branch,
        activeDiff.title,
        commitMessage.trim() || undefined
      );
      setCommitMessage("");
      await refreshDiffState();
    } finally {
      setBusyAction(null);
    }
  };

  const handleCreatePr = async () => {
    if (actionsDisabled) return;
    setBusyAction("pr");
    try {
      await onCreatePrFromWorktree(
        activeDiff.worktreePath,
        activeDiff.branch,
        activeDiff.title
      );
      await refreshDiffState();
    } finally {
      setBusyAction(null);
    }
  };

  const handleGenerateCommitMessage = async () => {
    if (actionsDisabled || generatingCommitMsg || !activeDiff.worktreePath) return;
    setGeneratingCommitMsg(true);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/commit-message`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: activeDiff.worktreePath,
        }),
      });
      const raw: unknown = await res.json();
      if (isRecord(raw) && raw["status"] === "ok" && typeof raw["message"] === "string" && raw["message"].trim()) {
        setCommitMessage(raw["message"].trim());
      }
    } catch {
      // ignore transient error
    } finally {
      setGeneratingCommitMsg(false);
    }
  };

  const handleMerge = async () => {
    if (actionsDisabled) return;
    setBusyAction("merge");
    setMergeConflictFiles([]);
    setMergeCheckError(null);
    try {
      const checkRes = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/merge-check`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          branch: activeDiff.branch,
        }),
      });
      const rawCheck: unknown = await checkRes.json();
      if (isRecord(rawCheck)) {
        const conflictsRaw = rawCheck["conflicts"];
        const conflicts = Array.isArray(conflictsRaw)
          ? conflictsRaw.filter((c): c is string => typeof c === "string")
          : [];
        if (Boolean(rawCheck["has_conflicts"]) && conflicts.length > 0) {
          setMergeConflictFiles(conflicts);
          return;
        }
        if (rawCheck["status"] === "error") {
          setMergeCheckError(
            typeof rawCheck["error"] === "string" && rawCheck["error"]
              ? rawCheck["error"]
              : "マージコンフリクトの確認に失敗しました"
          );
          return;
        }
      }
      await onMergeWorktreeToBase(activeDiff.branch, sessionId, epicId);
      await refreshDiffState();
    } catch {
      setMergeCheckError("マージコンフリクトの確認に失敗しました");
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div className="settings-modal-backdrop" onClick={onClose}>
      <div
        className="diff-modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="diff-modal-header">
          <div style={{ minWidth: 0, flex: 1 }}>
            <strong id={titleId} style={{ fontSize: 14, color: "#f4f4f6" }}>
              Worktree 差分: {activeDiff.title}
            </strong>
            <div style={{ fontSize: 11.5, color: "#a1a1aa", marginTop: 2, overflowWrap: "anywhere" }}>
              ブランチ: <code>{activeDiff.branch}</code> · パス:{" "}
              <code>{activeDiff.worktreePath}</code> ·{" "}
              <span className="diff-plus">+{activeDiff.additions}</span>{" "}
              <span className="diff-minus">-{activeDiff.deletions}</span>
            </div>
          </div>
          <div style={{ display: "flex", gap: 6, flexWrap: "nowrap", alignItems: "center", flexShrink: 0 }}>
            <button
              type="button"
              className="header-ghost-icon-btn"
              onClick={() =>
                onOpenInExternalApp(
                  "antigravity",
                  activeDiff.worktreePath,
                  activeDiff.branch
                )
              }
            >
              <IconExternalIde />
              <span>IDEで開く</span>
            </button>
            <button
              type="button"
              className="header-ghost-icon-btn"
              onClick={onClose}
              aria-label="閉じる"
            >
              <span>閉じる</span>
              <IconClose />
            </button>
          </div>
        </div>

        <div className="diff-modal-change-actions" data-testid="diff-modal-change-actions">
          <div className="diff-modal-change-buttons">
            <button
              type="button"
              className="btn-secondary-sm"
              disabled={actionsDisabled}
              onClick={() => void handleVerify()}
              title="Harness² Scripts & Guardrails + git diff --check による自動検証"
            >
              <IconBolt />
              <span>{busyAction === "verify" ? "検証中..." : "Harness² 検証"}</span>
            </button>
            <button
              type="button"
              className="btn-secondary-sm"
              disabled={actionsDisabled}
              onClick={() => void handleCommit()}
            >
              <IconCommit />
              <span>{busyAction === "commit" ? "コミット中..." : "コミット"}</span>
            </button>
            <button
              type="button"
              className="btn-primary-sm"
              disabled={actionsDisabled}
              onClick={() => void handleCreatePr()}
            >
              <IconBranch />
              <span>{busyAction === "pr" ? "作成中..." : "PR作成"}</span>
            </button>
            <button
              type="button"
              className="btn-secondary-sm"
              disabled={actionsDisabled}
              onClick={() => void handleMerge()}
            >
              <IconMerge />
              <span>{busyAction === "merge" ? "マージ中..." : "Baseへマージ"}</span>
            </button>
          </div>
          {actionsDisabled && (
            <span className="diff-modal-disabled-reason">
              {activeDiff.loading ? "差分読み込み中は変更操作できません" : "操作を実行中です"}
            </span>
          )}
        </div>

        <div className="diff-modal-body">
          {!activeDiff.loading && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                fontSize: 11.5,
                color: "#a1a1aa",
                paddingBottom: 8,
                marginBottom: 8,
                borderBottom: "1px solid rgba(255,255,255,0.06)",
              }}
            >
              <span>
                影響範囲:{" "}
                <strong style={{ color: "#e4e4e7" }}>
                  {/(^\+.*(pub\s+fn|export\s+(interface|type|function)))/m.test(
                    activeDiff.diffText
                  )
                    ? "公開インターフェース変更あり"
                    : "内部実装のみ（破壊的API変更なし）"}
                </strong>{" "}
                · コア{" "}
                {
                  activeDiff.modifiedFiles.filter(
                    (f) => !/test|spec|\.md$|\.json$/i.test(f)
                  ).length
                }{" "}
                件 / テスト・設定{" "}
                {
                  activeDiff.modifiedFiles.filter((f) =>
                    /test|spec|\.md$|\.json$/i.test(f)
                  ).length
                }{" "}
                件
              </span>
              {effectiveVerificationStatus === "passed" ? (
                <span style={{ color: "#6ee7b7" }}>検証チェック通過</span>
              ) : effectiveVerificationStatus === "failed" ? (
                <span style={{ color: "#fca5a5" }}>検証エラーあり</span>
              ) : effectiveVerificationStatus === "running" ? (
                <span style={{ color: "#9ca3af" }}>検証中...</span>
              ) : (
                <span style={{ color: "#9ca3af" }}>未検証</span>
              )}
            </div>
          )}

          {!activeDiff.loading && (
            <div className="diff-modal-toolbar">
              <input
                type="text"
                className="codex-changes-commit-input diff-modal-commit-input"
                placeholder="コミットメッセージ"
                value={commitMessage}
                onChange={(e) => setCommitMessage(e.target.value)}
                disabled={actionsDisabled}
              />
              <button
                type="button"
                className="header-ghost-icon-btn"
                disabled={actionsDisabled || generatingCommitMsg}
                onClick={() => void handleGenerateCommitMessage()}
                title="AIでコミットメッセージを生成"
              >
                <IconSparkles />
                <span>{generatingCommitMsg ? "生成中..." : "AI生成"}</span>
              </button>
              <div className="codex-diff-mode-toggle" role="group" aria-label="差分表示形式">
                <button
                  type="button"
                  className={`codex-diff-mini-btn ${viewMode === "unified" ? "active" : ""}`}
                  onClick={() => setViewMode("unified")}
                >
                  Unified
                </button>
                <button
                  type="button"
                  className={`codex-diff-mini-btn ${viewMode === "split" ? "active" : ""}`}
                  onClick={() => setViewMode("split")}
                >
                  Split
                </button>
              </div>
            </div>
          )}

          {(mergeConflictFiles.length > 0 || mergeCheckError) && (
            <div
              role="alert"
              style={{
                marginBottom: 10,
                padding: "8px 12px",
                borderRadius: 8,
                border: "1px solid rgba(248, 113, 113, 0.35)",
                background: "rgba(248, 113, 113, 0.08)",
                color: "#fca5a5",
                fontSize: 12,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                  <IconAlertTriangle />
                  {mergeCheckError
                    ? mergeCheckError
                    : `マージコンフリクトが検出されました (${mergeConflictFiles.length}件)`}
                </span>
                <button
                  type="button"
                  className="codex-context-chip-remove"
                  aria-label="コンフリクト警告を閉じる"
                  onClick={() => {
                    setMergeConflictFiles([]);
                    setMergeCheckError(null);
                  }}
                >
                  <IconClose />
                </button>
              </div>
              {mergeConflictFiles.length > 0 && (
                <ul style={{ margin: "6px 0 0", paddingLeft: 18, color: "#fecaca" }}>
                  {mergeConflictFiles.map((f) => (
                    <li key={f}>{f}</li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {activeDiff.modifiedFiles.length > 0 && (
            <div className="diff-file-index-sticky" data-testid="diff-file-index-sticky">
              <div className="diff-file-nav-bar">
                <span className="diff-file-nav-current">
                  ファイル目次 ({activeDiff.modifiedFiles.length}件)
                  {selectedFile ? `: ${selectedFile}` : ""}
                </span>
                <div className="diff-file-nav-buttons">
                  <button
                    type="button"
                    className="btn-secondary-sm"
                    disabled={activeDiff.modifiedFiles.length <= 1}
                    onClick={() => {
                      const idx = selectedFile ? activeDiff.modifiedFiles.indexOf(selectedFile) : 0;
                      const prevIdx = idx > 0 ? idx - 1 : activeDiff.modifiedFiles.length - 1;
                      const targetFile = activeDiff.modifiedFiles[prevIdx];
                      if (!targetFile) return;
                      setSelectedFile(targetFile);
                      fileBlockRefs.current[targetFile]?.scrollIntoView({ behavior: "smooth", block: "start" });
                    }}
                  >
                    前へ
                  </button>
                  <button
                    type="button"
                    className="btn-secondary-sm"
                    disabled={activeDiff.modifiedFiles.length <= 1}
                    onClick={() => {
                      const idx = selectedFile ? activeDiff.modifiedFiles.indexOf(selectedFile) : -1;
                      const nextIdx = (idx + 1) % activeDiff.modifiedFiles.length;
                      const targetFile = activeDiff.modifiedFiles[nextIdx];
                      if (!targetFile) return;
                      setSelectedFile(targetFile);
                      fileBlockRefs.current[targetFile]?.scrollIntoView({ behavior: "smooth", block: "start" });
                    }}
                  >
                    次へ
                  </button>
                </div>
              </div>
              <div className="diff-file-pills">
                {activeDiff.modifiedFiles.map((f) => (
                  <button
                    key={f}
                    type="button"
                    className={`diff-file-pill ${selectedFile === f ? "active" : ""}`}
                    onClick={() => {
                      setSelectedFile(f);
                      const target = fileBlockRefs.current[f];
                      target?.scrollIntoView({ behavior: "smooth", block: "start" });
                    }}
                  >
                    {f}
                  </button>
                ))}
              </div>
            </div>
          )}

          {activeDiff.loading ? (
            <p style={{ color: "#9ca3af" }}>git diff HEAD を取得中...</p>
          ) : (
            <div className="diff-modal-sections">
              {fileSections.map(({ filePath, block }, secIdx) => {
                const blockLines = block.split("\n");
                return (
                  <div
                    key={`${filePath}-${secIdx}`}
                    ref={(el) => {
                      fileBlockRefs.current[filePath] = el;
                    }}
                    className="diff-modal-file-block"
                  >
                    {viewMode === "split" ? (
                      <div className="codex-diff-split-grid">
                        <div className="diff-line hunk">{filePath}</div>
                        {buildModalSplitRows(blockLines).map((row, rIdx) =>
                          row.kind === "hunk" ? (
                            <div key={rIdx} className="diff-line hunk">
                              {row.hunkText}
                            </div>
                          ) : (
                            <div key={rIdx} className="codex-diff-split-row">
                              <div className={`codex-diff-split-cell kind-${row.left?.kind ?? "empty"}`}>
                                <span className="codex-diff-code">{row.left?.text || " "}</span>
                              </div>
                              <div className={`codex-diff-split-cell kind-${row.right?.kind ?? "empty"}`}>
                                <span className="codex-diff-code">{row.right?.text || " "}</span>
                              </div>
                            </div>
                          )
                        )}
                      </div>
                    ) : (
                      <pre className="diff-code-pre">
                        {blockLines.map((line, idx) => {
                          const cls =
                            line.startsWith("+") && !line.startsWith("+++")
                              ? "add"
                              : line.startsWith("-") && !line.startsWith("---")
                              ? "del"
                              : line.startsWith("@@")
                              ? "hunk"
                              : "";
                          return (
                            <div key={idx} className={`diff-line ${cls}`}>
                              {line}
                            </div>
                          );
                        })}
                      </pre>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
