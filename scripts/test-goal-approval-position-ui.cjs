#!/usr/bin/env node
// UI regression: continuous goal pending approval requests (.goal-approval-actions) must render
// at the trailing end of ChatTimeline (visible from the latest conversation position even after
// long turns or when GoalPanel <details> is collapsed), without duplicating inside GoalPanel,
// and both approve ("許可する") and reject ("拒否") actions must post to /api/session/approval.
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-goal-approval-position-ui.cjs
// (CHIASMA_TEST_SCREENSHOT_DIR=<dir> keeps screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const QUICK_SESSION_ID = 'quick-goal-pos';
const QUICK_GOAL_TURN_ID = 'quick-goal-pos-goal-1';
const EPIC_ID = 'qa-epic-goal-pos';
const EPIC_NAME = 'QA Epic ゴール承認位置';
const SUB_SESSION_ID = 'sub-goal-pos';
const SUB_TITLE = 'QA Epic サブセッション確認依頼';
const SUB_GOAL_TURN_ID = 'sub-goal-pos-goal-1';

async function waitFor(label, check, timeoutMs = 15_000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(100);
  }
  throw new Error('Timed out waiting for ' + label);
}

function provider(id, display_name) {
  return {
    id,
    display_name,
    available: true,
    logged_in: true,
    auth_method: 'oauth',
    usage_summary: 'ログイン済み (fixture)',
    login_command_hint: id,
  };
}

function makeLongLogs(goalTurnId, prefix) {
  const logs = [
    {
      id: goalTurnId,
      role: 'user',
      content: '継続ゴールを開始します。テストとビルドをすべて通して問題を修正してください。',
      timestamp: '10:00:00',
      managedRun: true,
    },
    {
      id: `${prefix}-assistant-0`,
      role: 'assistant',
      eventKind: 'agent_message',
      turnId: goalTurnId,
      content: '継続ゴールを開始します。達成条件を整理して順番に進めます。',
      timestamp: '10:00:05',
    },
  ];
  for (let i = 1; i <= 10; i++) {
    const turnId = `${prefix}-turn-${i}`;
    logs.push({
      id: turnId,
      role: 'user',
      content: `追加確認 #${i}: モジュール ${i} の挙動とログ出力の詳細を確認してレポートしてください。`,
      timestamp: `10:${String(i).padStart(2, '0')}:00`,
    });
    logs.push({
      id: `${prefix}-reply-${i}`,
      role: 'assistant',
      eventKind: 'agent_message',
      turnId,
      content: [
        `モジュール ${i} の調査結果です。`,
        '',
        `- ビルド設定と依存関係を確認しました（項目 ${i}-1）。`,
        `- 境界値ケースとエラーハンドリングを検証しました（項目 ${i}-2）。`,
        `- 関連する UI コンポーネントのレンダリング順序を確認しました（項目 ${i}-3）。`,
      ].join('\n'),
      timestamp: `10:${String(i).padStart(2, '0')}:30`,
    });
  }
  return logs;
}

function seedState() {
  const now = Date.now();
  return {
    epics: [
      {
        id: EPIC_ID,
        name: EPIC_NAME,
        stage: 'in_progress',
        epicBranch: 'main',
        executedCommandsCount: 0,
        lastCommandPreview: '',
        updatedAtRank: now,
        createdAtRank: now,
        mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
        artifacts: [],
        changes: [],
        items: [
          {
            id: SUB_SESSION_ID,
            prOrIssueCode: '#139',
            title: SUB_TITLE,
            repo: 'repo',
            stage: 'in_progress',
            stateSummary: '',
            nextActionText: '',
            health: 'healthy',
            worktreeBranch: 'main',
            additions: 0,
            deletions: 0,
            assignedAgent: 'claude_code',
            pulseDigest: { conclusionLines: [], blockerReason: '', options: [] },
            sessionLogs: makeLongLogs(SUB_GOAL_TURN_ID, 'sub'),
            logsLoaded: true,
          },
        ],
      },
    ],
    quickSessions: [
      {
        id: QUICK_SESSION_ID,
        title: '長いゴール確認依頼テスト',
        repo: 'repo',
        agent: 'claude_code',
        modelId: 'claude-opus-4-6',
        worktreeBranch: 'main',
        worktreeMode: 'local',
        updatedAtRank: now,
        createdAtRank: now,
        status: 'running',
        pulseDigest: { conclusionLines: [], blockerReason: '', options: [] },
        sessionLogs: makeLongLogs(QUICK_GOAL_TURN_ID, 'quick'),
        logsLoaded: true,
      },
    ],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: {
      activeEpicId: null,
      selectedQuickId: QUICK_SESSION_ID,
      selectedSubItemId: null,
      centerMode: 'quick_session',
      executionConfigVersion: now,
    },
  };
}

function createMockGoals() {
  const nowSec = Math.floor(Date.now() / 1000);
  return {
    [QUICK_SESSION_ID]: {
      id: 'goal-pos-quick',
      session_id: QUICK_SESSION_ID,
      trigger_log_id: QUICK_GOAL_TURN_ID,
      title: 'テストとビルドの修復',
      objective: 'テストスイートとビルドをすべて緑にする',
      status: 'approval_wait',
      worktree_path: '/tmp/repo',
      branch: 'main',
      agent: 'claude_code',
      criteria: [
        {
          id: 'c1',
          text: 'ユニットテストがすべて通る',
          status: 'passed',
          verification: 'cargo test',
          evidence: 'passed 42 tests',
        },
        {
          id: 'c2',
          text: '統合テストを実行して問題がないことを確認する',
          status: 'pending',
          verification: 'npm test',
          evidence: '',
        },
      ],
      question: '',
      next_action: '確認コマンドの実行承認を待っています',
      last_error: '',
      rounds: 3,
      worker_pid: 0,
      last_check: nowSec - 30,
      next_check: 0,
      interval: 60,
      reviewer_session_id: 'goal-reviewer-pos-1',
      limit_policy: 'manual',
      activity: [
        {
          phase: 'worker',
          status: 'completed',
          task_id: QUICK_GOAL_TURN_ID,
          pid: 1001,
          events: [
            {
              kind: 'agent_message',
              text:
                'ラウンド1〜3の作業を実施しました。\n\n' +
                Array.from({ length: 12 }, (_, idx) => `- 作業ステップ ${idx + 1}: 検証と修正を行いました。`).join('\n'),
            },
          ],
        },
      ],
      pending_requests: [
        {
          request_id: 'req-approve-1',
          command_or_tool: 'cargo test --workspace --all-targets',
          reason: 'ワークスペース全体のテスト実行に承認が必要です',
          resolved: false,
        },
        {
          request_id: 'req-reject-2',
          command_or_tool: 'git push origin feat/goal',
          reason: 'リモートブランチへの反映に確認が必要です',
          resolved: false,
        },
      ],
    },
    [SUB_SESSION_ID]: {
      id: 'goal-pos-sub',
      session_id: SUB_SESSION_ID,
      trigger_log_id: SUB_GOAL_TURN_ID,
      title: 'Epic サブ項目のゴール確認',
      objective: 'サブ項目の変更を検証して完了する',
      status: 'approval_wait',
      worktree_path: '/tmp/repo',
      branch: 'main',
      agent: 'claude_code',
      criteria: [
        {
          id: 'sc1',
          text: '変更差分のテストを実行する',
          status: 'pending',
          verification: 'cargo test',
          evidence: '',
        },
      ],
      question: '',
      next_action: '承認待ち',
      last_error: '',
      rounds: 2,
      worker_pid: 0,
      last_check: nowSec - 15,
      next_check: 0,
      interval: 60,
      reviewer_session_id: 'goal-reviewer-sub-1',
      limit_policy: 'manual',
      activity: [],
      pending_requests: [
        {
          request_id: 'req-sub-approve-1',
          command_or_tool: 'bun run check',
          reason: '品質ゲートの実行に承認が必要です',
          resolved: false,
        },
      ],
    },
  };
}

async function measureApprovalPlacement(page) {
  return page.evaluate(() => {
    const container = document.querySelector('.center-scroll-content');
    const goalPanel = document.querySelector('section.goal-panel');
    const cards = Array.from(document.querySelectorAll('[aria-label="確認依頼"]'));
    const actions = Array.from(document.querySelectorAll('.goal-approval-actions'));
    const lastTurn = Array.from(document.querySelectorAll('.chat-turn')).at(-1);
    const inGoalPanelCount = goalPanel
      ? goalPanel.querySelectorAll('[aria-label="確認依頼"], .goal-approval-actions').length
      : 0;
    const containerRect = container?.getBoundingClientRect();
    const lastTurnRect = lastTurn?.getBoundingClientRect();
    const cardRects = cards.map((el) => {
      const r = el.getBoundingClientRect();
      return { top: Math.round(r.top), bottom: Math.round(r.bottom) };
    });
    const actionRects = actions.map((el) => {
      const r = el.getBoundingClientRect();
      return { top: Math.round(r.top), bottom: Math.round(r.bottom) };
    });
    const allActionsVisible =
      Boolean(containerRect) &&
      actionRects.length > 0 &&
      actionRects.every((r) => r.top >= containerRect.top - 1 && r.bottom <= containerRect.bottom + 1);
    const allBelowLastTurn =
      Boolean(lastTurnRect) &&
      cardRects.length > 0 &&
      cardRects.every((r) => r.top >= lastTurnRect.bottom - 2);
    return {
      cardCount: cards.length,
      inGoalPanelCount,
      scrollTop: container?.scrollTop,
      scrollHeight: container?.scrollHeight,
      clientHeight: container?.clientHeight,
      containerRect: containerRect && {
        top: Math.round(containerRect.top),
        bottom: Math.round(containerRect.bottom),
      },
      lastTurnRect: lastTurnRect && {
        top: Math.round(lastTurnRect.top),
        bottom: Math.round(lastTurnRect.bottom),
      },
      cardRects,
      actionRects,
      allActionsVisible,
      allBelowLastTurn,
    };
  });
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const shotDir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (shotDir) fs.mkdirSync(shotDir, { recursive: true });

  const mockGoals = createMockGoals();
  const approvalCalls = [];
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
      seedState: seedState(),
    });
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    const shot = (name) =>
      shotDir ? page.screenshot({ path: path.join(shotDir, name + '.png') }) : Promise.resolve();

    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) =>
        r.fulfill({
          json: {
            status: 'ok',
            providers: [
              provider('claude_code', 'Anthropic Claude Code'),
              provider('codex', 'OpenAI Codex'),
              provider('antigravity', 'Google Antigravity'),
            ],
          },
        })
      );
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    await page.route('**/api/goals?*', (route) => {
      const url = new URL(route.request().url());
      const sid = url.searchParams.get('session_id') || '';
      const goal = mockGoals[sid];
      return route.fulfill({
        json: { status: 'ok', goals: goal ? [goal] : [] },
      });
    });
    await page.route('**/api/session/approval', async (route) => {
      const body = route.request().postDataJSON();
      approvalCalls.push(body);
      for (const goal of Object.values(mockGoals)) {
        if (goal.reviewer_session_id === body.session_id) {
          goal.pending_requests = goal.pending_requests.filter(
            (item) => item.request_id !== body.request_id
          );
        }
      }
      await route.fulfill({ json: { status: 'ok' } });
    });

    await page.goto(qa.base);
    await page.locator('[aria-label="確認依頼"]').first().waitFor({ state: 'visible' });
    await waitFor('auto-scroll places goal approval cards in viewport', async () => {
      const m = await measureApprovalPlacement(page);
      return m.cardCount === 2 && m.allActionsVisible && m.allBelowLastTurn;
    });

    const quickMetrics = await measureApprovalPlacement(page);
    assert.equal(quickMetrics.cardCount, 2, '2 pending goal approval cards rendered');
    assert.equal(quickMetrics.inGoalPanelCount, 0, 'no duplicate approval cards inside GoalPanel');
    assert.ok(quickMetrics.allBelowLastTurn, 'approval cards render below the last turn: ' + JSON.stringify(quickMetrics));
    assert.ok(quickMetrics.allActionsVisible, 'approval action buttons visible in viewport: ' + JSON.stringify(quickMetrics));
    await shot('1-goal-approval-trailing');
    console.log('PASS: quick session long goal approval cards are visible at timeline bottom:', JSON.stringify(quickMetrics));

    // Collapse GoalPanel <details> and verify trailing approval cards remain visible at bottom
    await page.locator('section.goal-panel > details > summary').click();
    const detailsOpen = await page.locator('section.goal-panel > details').evaluate((el) => el.open);
    assert.equal(detailsOpen, false, 'GoalPanel details collapsed');
    await page.evaluate(() => {
      const c = document.querySelector('.center-scroll-content');
      if (c) c.scrollTop = c.scrollHeight;
    });
    await waitFor('approval cards stay visible after collapsing GoalPanel', async () => {
      const m = await measureApprovalPlacement(page);
      return m.cardCount === 2 && m.allActionsVisible;
    });
    console.log('PASS: collapsing GoalPanel does not hide trailing approval cards');

    // Approve first request
    const firstCard = page.locator('[aria-label="確認依頼"]').first();
    await firstCard.getByRole('button', { name: '許可する' }).click();
    await waitFor('first approval request removed', async () => (await page.locator('[aria-label="確認依頼"]').count()) === 1);
    assert.equal(approvalCalls.length, 1);
    assert.deepEqual(approvalCalls[0], {
      session_id: 'goal-reviewer-pos-1',
      request_id: 'req-approve-1',
      command_or_tool: 'cargo test --workspace --all-targets',
      approved: true,
    });
    await shot('2-after-approve-first');
    console.log('PASS: approve button sent approved=true and removed first card');

    // Reject second request
    const remainingCard = page.locator('[aria-label="確認依頼"]').first();
    await remainingCard.getByRole('button', { name: '拒否' }).click();
    await waitFor('second approval request removed', async () => (await page.locator('[aria-label="確認依頼"]').count()) === 0);
    assert.equal(approvalCalls.length, 2);
    assert.deepEqual(approvalCalls[1], {
      session_id: 'goal-reviewer-pos-1',
      request_id: 'req-reject-2',
      command_or_tool: 'git push origin feat/goal',
      approved: false,
    });
    await shot('3-after-reject-second');
    console.log('PASS: reject button sent approved=false and cleared remaining card');

    // Epic sub-session: verify the same trailing placement and approve action
    await page.locator('.conductor-item').filter({ hasText: EPIC_NAME }).first().click();
    const subRow = page.locator('.sub-session-item').filter({ hasText: SUB_TITLE }).first();
    await subRow.waitFor({ state: 'visible' });
    await subRow.locator('.session-item-trigger').click();
    await page.locator('[aria-label="確認依頼"]').first().waitFor({ state: 'visible' });
    await waitFor('epic sub-session approval card visible at bottom', async () => {
      const m = await measureApprovalPlacement(page);
      return m.cardCount === 1 && m.inGoalPanelCount === 0 && m.allActionsVisible && m.allBelowLastTurn;
    });
    await shot('4-epic-sub-session-approval-trailing');
    await page.locator('[aria-label="確認依頼"]').first().getByRole('button', { name: '許可する' }).click();
    await waitFor('epic sub-session approval removed', async () => (await page.locator('[aria-label="確認依頼"]').count()) === 0);
    assert.equal(approvalCalls.length, 3);
    assert.deepEqual(approvalCalls[2], {
      session_id: 'goal-reviewer-sub-1',
      request_id: 'req-sub-approve-1',
      command_or_tool: 'bun run check',
      approved: true,
    });
    console.log('PASS: epic sub-session goal approval card is visible at timeline bottom and approve works');

    assert.ok(qa.repo.startsWith(fs.realpathSync(os.tmpdir())) || qa.repo.includes('chiasma-qa-'), 'sandbox repo: ' + qa.repo);
  } catch (error) {
    const livePage = browser?.contexts().flatMap((context) => context.pages())[0];
    if (shotDir && livePage) await livePage.screenshot({ path: path.join(shotDir, 'failure.png') });
    if (qa) console.error('bridge log: ' + qa.bridgeLog);
    throw error;
  } finally {
    await browser?.close();
    await qa?.stop();
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
