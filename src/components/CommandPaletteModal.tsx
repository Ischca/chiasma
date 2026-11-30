import React, { useEffect, useRef } from "react";
import { isImeComposingEvent } from "../lib/ime";
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  QuickStandaloneSession,
} from "../types/kanban";
import { fuzzyMatchScore } from "./ComposerAutocompletePopover";
import {
  IconArchive,
  IconBoard,
  IconCodeSession,
  IconEpic,
  IconFile,
  IconPlus,
  IconSearch,
  IconSettings,
  IconSidebarLeft,
  IconSidebarRight,
  IconSubTree,
  IconSync,
} from "./Icons";

export interface CommandPaletteModalProps {
  open: boolean;
  query: string;
  activeIndex: number;
  mode?: "all" | "files" | undefined;
  repoFiles?: string[] | undefined;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  compressedCapsules: CompressedSessionCapsuleItem[];
  onClose: () => void;
  onChangeQuery: (query: string) => void;
  onChangeActiveIndex: (index: number) => void;
  onCreateNewQuickSession: () => void;
  onCreateNewEpic: () => void;
  onShowOverviewBoard: () => void;
  onSyncAllWorktreesAndPrs: () => void;
  onOpenHarnessSettings: () => void;
  onToggleLeftSidebar: () => void;
  onToggleRightPanel: () => void;
  onSelectEpic: (epicId: string) => void;
  onSelectSubItem: (epicId: string, subItemId: string) => void;
  onSelectQuickSession: (quickId: string) => void;
  onHydrateCapsule: (capsule: CompressedSessionCapsuleItem) => void;
  onOpenFile?: ((relPath: string) => void) | undefined;
  onOpenArchive?: (() => void) | undefined;
  onArchiveCurrent?: (() => void) | undefined;
}

type PaletteGroup =
  | "アクション"
  | "Epics"
  | "セッション"
  | "単発セッション"
  | "アーカイブ"
  | "ファイル";

interface PaletteEntry {
  id: string;
  group: PaletteGroup;
  label: string;
  sub: string;
  badge?: string | undefined;
  kbd?: string | undefined;
  icon?: React.ReactNode;
  run: () => void;
}

export const CommandPaletteModal: React.FC<CommandPaletteModalProps> = ({
  open,
  query,
  activeIndex,
  mode = "all",
  repoFiles = [],
  epics,
  quickSessions,
  compressedCapsules,
  onClose,
  onChangeQuery,
  onChangeActiveIndex,
  onCreateNewQuickSession,
  onCreateNewEpic,
  onShowOverviewBoard,
  onSyncAllWorktreesAndPrs,
  onOpenHarnessSettings,
  onToggleLeftSidebar,
  onToggleRightPanel,
  onSelectEpic,
  onSelectSubItem,
  onSelectQuickSession,
  onHydrateCapsule,
  onOpenFile,
  onOpenArchive,
  onArchiveCurrent,
// eslint-disable-next-line complexity -- 大規模既存コマンドパレットコンポーネントのため段階的に分割予定
}) => {
  const listboxId = React.useId();
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const activeItemRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (isImeComposingEvent(e)) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        onCloseRef.current();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open]);

  const q = query.trim().toLowerCase();
  const matchQ = (text: string) => !q || text.toLowerCase().includes(q);
  const isFilesMode = mode === "files";

  const baseQuickActions: PaletteEntry[] = [
          {
            id: "cmd-new-session",
            group: "アクション",
            label: "新しいセッションを作成",
            sub: "New Session",
            kbd: "⌘N",
            icon: <IconPlus />,
            run: () => {
              onClose();
              onCreateNewQuickSession();
            },
          },
          {
            id: "cmd-new-epic",
            group: "アクション",
            label: "新しいEpicを作成",
            sub: "New Epic",
            icon: <IconEpic />,
            run: () => {
              onClose();
              onCreateNewEpic();
            },
          },
          {
            id: "cmd-overview",
            group: "アクション",
            label: "全Epic統括ボードを表示",
            sub: "Overview Board",
            icon: <IconBoard />,
            run: () => {
              onClose();
              onShowOverviewBoard();
            },
          },
          {
            id: "cmd-sync-git",
            group: "アクション",
            label: "Git Worktree・PRを同期",
            sub: "git worktree sync",
            icon: <IconSync />,
            run: () => {
              onClose();
              onSyncAllWorktreesAndPrs();
            },
          },
          {
            id: "cmd-harness",
            group: "アクション",
            label: "設定: ハーネス管理を開く",
            sub: "Settings > Harness",
            icon: <IconSettings />,
            run: () => {
              onClose();
              onOpenHarnessSettings();
            },
          },
          {
            id: "cmd-toggle-left",
            group: "アクション",
            label: "左サイドバーを開閉",
            sub: "Toggle Left Sidebar",
            kbd: "⌘B",
            icon: <IconSidebarLeft />,
            run: () => {
              onClose();
              onToggleLeftSidebar();
            },
          },
          {
            id: "cmd-toggle-right",
            group: "アクション",
            label: "右サイドパネルを開閉",
            sub: "Toggle Right Panel",
            kbd: "⌘J",
            icon: <IconSidebarRight />,
            run: () => {
              onClose();
              onToggleRightPanel();
            },
          },
          ...(onOpenArchive
            ? [
                {
                  id: "cmd-open-archive",
                  group: "アクション" as const,
                  label: "アーカイブを開く",
                  sub: "Open Archive",
                  icon: <IconArchive />,
                  run: () => {
                    onClose();
                    onOpenArchive();
                  },
                },
              ]
            : []),
          ...(onArchiveCurrent
            ? [
                {
                  id: "cmd-archive-current",
                  group: "アクション" as const,
                  label: "現在のセッションをアーカイブ",
                  sub: "Archive Current",
                  icon: <IconArchive />,
                  run: () => {
                    onClose();
                    onArchiveCurrent();
                  },
                },
              ]
            : []),
        ];
  const quickActions: PaletteEntry[] = isFilesMode
    ? []
    : baseQuickActions.filter((c) => matchQ(c.label) || matchQ(c.sub));

  const epicEntries: PaletteEntry[] = isFilesMode
    ? []
    : epics
        .filter((ep) => matchQ(ep.name) || matchQ(ep.epicBranch))
        .map((ep) => ({
          id: `ep-${ep.id}`,
          group: "Epics",
          label: ep.name,
          sub: `${ep.items.length} セッション`,
          icon: <IconEpic />,
          run: () => {
            onClose();
            onSelectEpic(ep.id);
          },
        }));

  const subEntries: PaletteEntry[] = isFilesMode
    ? []
    : epics.flatMap((ep) =>
        ep.items
          .filter(
            (it) =>
              matchQ(it.title) || matchQ(it.worktreeBranch) || matchQ(ep.name)
          )
          .map((it) => ({
            id: `sub-${it.id}`,
            group: "セッション",
            label: `${ep.name} / ${it.title}`,
            sub: it.worktreeBranch,
            icon: <IconSubTree />,
            run: () => {
              onClose();
              onSelectSubItem(ep.id, it.id);
            },
          }))
      );

  const quickEntries: PaletteEntry[] = isFilesMode
    ? []
    : quickSessions
        .filter((qs) => matchQ(qs.title) || matchQ(qs.worktreeBranch))
        .map((qs) => ({
          id: `qs-${qs.id}`,
          group: "単発セッション",
          label: qs.title,
          sub: qs.worktreeBranch,
          icon: <IconCodeSession />,
          run: () => {
            onClose();
            onSelectQuickSession(qs.id);
          },
        }));

  const capsuleEntries: PaletteEntry[] = isFilesMode
    ? []
    : compressedCapsules
        .filter(
          (cap) =>
            matchQ(cap.title) ||
            matchQ(cap.worktreeBranch) ||
            (cap.epicName ? matchQ(cap.epicName) : false) ||
            cap.conclusionLines.some((l) => matchQ(l))
        )
        .map((cap) => {
          const isEpic = cap.kind === "epic";
          const label =
            isEpic && typeof cap.subItemCount === "number"
              ? `${cap.title} (${cap.subItemCount}件)`
              : cap.title;
          return {
            id: `cap-${cap.sessionId}`,
            group: "アーカイブ",
            label,
            sub: cap.worktreeBranch,
            badge: "アーカイブから復元",
            icon: isEpic ? <IconEpic /> : <IconArchive />,
            run: () => {
              onClose();
              onHydrateCapsule(cap);
            },
          };
        });

  const fileEntries: PaletteEntry[] =
    repoFiles.length > 0 && onOpenFile && (isFilesMode || q.length > 0)
      ? repoFiles
          .map((relPath) => ({ relPath, score: fuzzyMatchScore(q, relPath) }))
          .filter((x) => x.score > 0)
          .sort(
            (a, b) =>
              b.score - a.score ||
              a.relPath.length - b.relPath.length ||
              a.relPath.localeCompare(b.relPath)
          )
          .slice(0, isFilesMode ? 40 : 12)
          .map(({ relPath }) => {
            const lastSlash = relPath.lastIndexOf("/");
            const fileName =
              lastSlash >= 0 ? relPath.slice(lastSlash + 1) : relPath;
            const dirName = lastSlash >= 0 ? relPath.slice(0, lastSlash) : "";
            return {
              id: `file-${relPath}`,
              group: "ファイル" as const,
              label: fileName,
              sub: dirName,
              kbd: isFilesMode ? "Enter" : undefined,
              icon: <IconFile />,
              run: () => {
                onClose();
                onOpenFile(relPath);
              },
            };
          })
      : [];

  const allEntries: PaletteEntry[] = isFilesMode
    ? fileEntries
    : [
        ...quickActions,
        ...epicEntries,
        ...subEntries,
        ...quickEntries,
        ...capsuleEntries,
        ...fileEntries,
      ];

  const safeActiveIdx =
    allEntries.length > 0 ? Math.min(activeIndex, allEntries.length - 1) : 0;
  const activeEntry = allEntries[safeActiveIdx];

  useEffect(() => {
    if (!open) return;
    activeItemRef.current?.scrollIntoView({ block: "nearest" });
  }, [open, safeActiveIdx, activeEntry?.id]);

  if (!open) return null;

  let flatCursor = 0;
  const groupOrder: readonly PaletteGroup[] = isFilesMode
    ? ["ファイル"]
    : [
        "アクション",
        "Epics",
        "セッション",
        "単発セッション",
        "アーカイブ",
        "ファイル",
      ];

  const groupedSections = groupOrder
    .map((grp) => ({
      grp,
      items: allEntries.filter((e) => e.group === grp),
    }))
    .filter((s) => s.items.length > 0);

  const activeDescendantId = activeEntry
    ? `cmd-palette-item-${activeEntry.id}`
    : undefined;

  return (
    <div className="settings-modal-backdrop" onClick={onClose}>
      <div
        className="command-palette-card"
        role="dialog"
        aria-modal="true"
        aria-label={isFilesMode ? "ファイルを開く" : "コマンドパレット"}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="command-palette-search-row">
          <IconSearch />
          <input
            type="text"
            className="command-palette-input"
            autoFocus
            role="combobox"
            aria-expanded={allEntries.length > 0}
            aria-controls={listboxId}
            aria-activedescendant={activeDescendantId}
            aria-autocomplete="list"
            placeholder={
              isFilesMode ? "ファイル名で開く" : "コマンド・セッション検索"
            }
            value={query}
            onChange={(e) => {
              onChangeQuery(e.target.value);
              onChangeActiveIndex(0);
            }}
            onKeyDown={(e) => {
              if (isImeComposingEvent(e)) return;
              if (e.key === "ArrowDown") {
                e.preventDefault();
                if (allEntries.length > 0) {
                  onChangeActiveIndex((safeActiveIdx + 1) % allEntries.length);
                }
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                if (allEntries.length > 0) {
                  onChangeActiveIndex(
                    (safeActiveIdx - 1 + allEntries.length) % allEntries.length
                  );
                }
              } else if (e.key === "Enter") {
                if (allEntries[safeActiveIdx]) {
                  e.preventDefault();
                  allEntries[safeActiveIdx].run();
                }
              } else if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                onClose();
              }
            }}
          />
          <kbd className="command-palette-kbd">ESC</kbd>
        </div>

        <div
          id={listboxId}
          role="listbox"
          aria-label={
            isFilesMode ? "ファイル候補" : "コマンド・セッション候補"
          }
          className="command-palette-list"
        >
          {groupedSections.length === 0 ? (
            <div
              className="codex-popover-option-sub"
              style={{ padding: "16px 12px", textAlign: "center" }}
            >
              一致する項目がありません
            </div>
          ) : (
            groupedSections.map((sec, secIdx) => (
              <React.Fragment key={sec.grp}>
                {secIdx > 0 && <div className="codex-menu-divider" />}
                <div className="codex-popover-section-label">{sec.grp}</div>
                {sec.items.map((item) => {
                  const myIdx = flatCursor++;
                  const isActive = myIdx === safeActiveIdx;
                  return (
                    <button
                      key={item.id}
                      ref={isActive ? activeItemRef : undefined}
                      id={`cmd-palette-item-${item.id}`}
                      type="button"
                      role="option"
                      aria-selected={isActive}
                      className={`command-palette-item ${
                        isActive ? "is-active" : ""
                      }`}
                      style={{ outline: "none" }}
                      onMouseEnter={() => onChangeActiveIndex(myIdx)}
                      onClick={item.run}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                          minWidth: 0,
                          flex: 1,
                        }}
                      >
                        <span
                          style={{
                            flexShrink: 0,
                            display: "inline-flex",
                            opacity: 0.85,
                          }}
                        >
                          {item.icon}
                        </span>
                        <span
                          style={{
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {item.label}
                        </span>
                      </span>
                      <span
                        className="codex-popover-option-sub"
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                          flexShrink: 0,
                        }}
                      >
                        {item.sub && <span>{item.sub}</span>}
                        {item.badge && (
                          <span className="settings-scope-tag">{item.badge}</span>
                        )}
                        {item.kbd && (
                          <kbd className="command-palette-kbd">{item.kbd}</kbd>
                        )}
                      </span>
                    </button>
                  );
                })}
              </React.Fragment>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
