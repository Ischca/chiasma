import { describe, expect, it } from "bun:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { ChiaActivityPhase } from "../src/lib/chia";
import { fromChiaBotTask } from "../src/lib/workEntityAdapters/chiaBotTask";
import { fromChiaResident } from "../src/lib/workEntityAdapters/chiaResident";
import { fromEpicSubItem, fromQuickSession } from "../src/lib/workEntityAdapters/session";
import { ChiaResidentPresence } from "../src/components/ChiaResidentPresence";
import { SessionStatusMark } from "../src/components/SessionStatusMark";
import { WorkEntityRow } from "../src/components/WorkEntityRow";
import { WorkEntityStatusPill } from "../src/components/WorkEntityStatusPill";
import {
  makeActivity,
  makeBot,
  makeBotTask,
  makeChiaStatus,
  makeEpic,
  makeLlmError,
  makeQuick,
  makeSub,
} from "./work-entity-fixtures";

const ALL_PHASES: readonly ChiaActivityPhase[] = [
  "monitoring",
  "judging",
  "delegating",
  "executing",
  "waiting_human",
  "completed",
  "paused",
  "disabled",
  "disconnected",
];

const noop = () => {};

function residentEntity(phase: ChiaActivityPhase) {
  return fromChiaResident({ activity: makeActivity(phase), status: makeChiaStatus(), operations: null });
}

/** 行の骨組み（ルートのクラス・トリガー・行末の状態表示）だけを取り出す。 */
function rowSkeleton(html: string): string[] {
  return [...html.matchAll(/class="(session-item-btn[^"]*|session-item-trigger|attention-dot[^"]*|mini-[a-z]+-dot[^"]*|status-mark-paused)"/g)].map(
    (m) => (m[1] ?? "").split(" ")[0] ?? ""
  );
}

describe("SessionStatusMark の追加の形", () => {
  it("一時停止は2本線の輪、未接続は破線の輪で描き、文言を読み上げる", () => {
    const paused = renderToStaticMarkup(<SessionStatusMark indicator={{ tone: "paused", label: "一時停止中" }} />);
    expect(paused).toContain('class="status-mark-paused"');
    expect(paused).toContain('aria-label="一時停止中"');
    expect(paused).toContain("<svg");
    const offline = renderToStaticMarkup(<SessionStatusMark indicator={{ tone: "offline", label: "未接続" }} />);
    expect(offline).toContain('class="mini-health-dot offline"');
    expect(offline).toContain('aria-label="未接続"');
  });

  it("文言を隣に出すときは読み上げを重ねない", () => {
    const html = renderToStaticMarkup(
      <SessionStatusMark indicator={{ tone: "running", label: "実行中" }} decorative />
    );
    expect(html).toContain('aria-hidden="true"');
    expect(html).not.toContain("aria-label");
    expect(html).not.toContain("title=");
  });

  it("既存の tone の描画は変えない", () => {
    expect(renderToStaticMarkup(<SessionStatusMark indicator={{ tone: "idle", label: "待機" }} />)).toBe(
      '<span class="mini-health-dot todo" title="待機" aria-label="待機" role="img"></span>'
    );
    expect(renderToStaticMarkup(<SessionStatusMark indicator={{ tone: "attention", label: "要対応" }} attentionCount={3} />)).toBe(
      '<span class="attention-dot" title="要対応" aria-label="要対応">3</span>'
    );
  });
});

describe("WorkEntityRow は Chia とセッションを同じ骨組みで描く", () => {
  it("単発セッション・Epic の子・Chia 本体・派生 Bot タスクの行が同じ骨組みになる", () => {
    const quick = fromQuickSession(makeQuick());
    const sub = fromEpicSubItem(makeSub(), makeEpic([makeSub()]));
    const chia = residentEntity("monitoring");
    const bot = fromChiaBotTask(makeBotTask(), makeBot(), new Map());
    const skeletons = [quick, sub, chia, bot].map((entity) =>
      rowSkeleton(renderToStaticMarkup(<WorkEntityRow entity={entity} />))
    );
    for (const skeleton of skeletons) {
      expect(skeleton[0]).toBe("session-item-btn");
      expect(skeleton[1]).toBe("session-item-trigger");
      expect(skeleton).toHaveLength(3);
    }
  });

  it("Chia の9つの phase をすべて行末の状態表示で描き分ける", () => {
    const marks = ALL_PHASES.map((phase) => {
      const html = renderToStaticMarkup(<WorkEntityRow entity={residentEntity(phase)} variant="pinned" />);
      return rowSkeleton(html).slice(2).join(" ") + (html.match(/mini-health-dot ([a-z_]+)/)?.[1] ?? "");
    });
    expect(marks).toEqual([
      "mini-health-dottodo",
      "mini-status-dot",
      "mini-status-dot",
      "mini-status-dot",
      "attention-dot",
      "mini-health-dotmerged_unreleased",
      "status-mark-paused",
      "status-mark-paused",
      "mini-health-dotoffline",
    ]);
  });

  it("承認待ちの件数を行末に出す", () => {
    const entity = fromChiaResident({
      activity: makeActivity("waiting_human"),
      status: makeChiaStatus({
        runtimeSummary: {
          enabledProjectCount: 1,
          inactiveReasons: [],
          inactiveReasonLabels: [],
          pendingApprovalCount: 2,
        },
      } as never),
      operations: null,
    });
    expect(renderToStaticMarkup(<WorkEntityRow entity={entity} />)).toContain(">2</span>");
  });

  it("認証エラーは phase より優先して鍵で描く", () => {
    const entity = fromChiaResident({
      activity: makeActivity("judging", { llmError: makeLlmError() }),
      status: makeChiaStatus(),
      operations: null,
    });
    expect(renderToStaticMarkup(<WorkEntityRow entity={entity} />)).toContain('class="attention-dot auth"');
  });
});

describe("WorkEntityStatusPill", () => {
  it("行末と同じ形に文言を添え、tone をクラスに出す", () => {
    const html = renderToStaticMarkup(<WorkEntityStatusPill entity={residentEntity("executing")} testId="pill" />);
    expect(html).toContain('class="work-entity-status-pill work-entity-status-pill--running"');
    expect(html).toContain('data-testid="pill"');
    expect(html).toContain('class="mini-status-dot running" aria-hidden="true"');
    expect(html).toContain("label:executing");
  });
});

describe("ChiaResidentPresence", () => {
  const handlers = { onToggleResidentPause: noop, onOpenAttentionQueue: noop };

  it("固定行に既存の data-testid を残す", () => {
    const html = renderToStaticMarkup(
      <ChiaResidentPresence chiaStatus={makeChiaStatus()} chiaActivity={makeActivity("executing")} {...handlers} />
    );
    for (const id of ["chia-resident-dock-wrap", "chia-resident-dock", "chia-dock-avatar", "chia-dock-phase", "chia-dock-work"]) {
      expect(html).toContain(`data-testid="${id}"`);
    }
    expect(html).toContain('class="session-item-btn work-entity-row--pinned"');
    expect(html).toContain('aria-expanded="false"');
  });

  it("Chia 画面を開いているときは選択中にする", () => {
    const html = renderToStaticMarkup(
      <ChiaResidentPresence chiaStatus={makeChiaStatus()} chiaActivity={makeActivity("monitoring")} selected {...handlers} />
    );
    expect(html).toContain('class="session-item-btn work-entity-row--pinned selected"');
  });

  it("ヘッダーのピルも同じ状態表示を使う", () => {
    const html = renderToStaticMarkup(
      <ChiaResidentPresence compactHeader chiaStatus={makeChiaStatus()} chiaActivity={makeActivity("paused")} {...handlers} />
    );
    expect(html).toContain('data-testid="chia-header-pill"');
    expect(html).toContain("work-entity-status-pill--paused");
    expect(html).toContain('class="status-mark-paused"');
  });
});
