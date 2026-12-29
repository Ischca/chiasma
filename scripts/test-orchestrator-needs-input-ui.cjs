#!/usr/bin/env node
// E2E: when the orchestrator's review returns `needs_input`, the question must be readable right
// below the summary that refers to it ("下の質問"), with its Markdown rendered, even when the review
// ran after a follow-up instruction in a later turn.
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-orchestrator-needs-input-ui.cjs   (set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const QUICK = 'quick-orchestrator-needs-input';
const TRIGGER = `${QUICK}-orch-trigger`;
const FOLLOW_UP = `${QUICK}-orch-follow-up`;
const SUMMARY = '実装は終わりましたが、公開範囲を決める必要があります。下の質問に回答してください。';
const QUESTION = [
  '**公開範囲**をどちらにしますか？',
  '',
  '- 社内のみ: `docs/internal.md:12` に追記する',
  '- 全体公開: README も更新する',
].join('\n');

function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  const write = (name, script) => fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o755 });
  write('claude', 'if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; exit 0; fi\nexit 0');
  write('codex', 'if [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0');
  write('agy', 'exit 0');
  write('gh', 'echo "gh fixture: offline" >&2\nexit 1');
  return bin;
}

function provider(id, display_name) {
  return { id, display_name, available: true, logged_in: true, auth_method: 'oauth', usage_summary: 'ログイン済み (fixture)', login_command_hint: id };
}

function seedState(repo) {
  const now = Date.now();
  return {
    epics: [],
    quickSessions: [{
      id: QUICK, title: 'QA ' + QUICK, agent: 'codex', status: 'paused',
      worktreeBranch: 'main', worktreePath: repo, createdAtRank: now, updatedAtRank: now,
      pulseDigest: { conclusionLines: [], blockerReason: '', options: [] },
      sessionLogs: [
        { id: TRIGGER, role: 'user', timestamp: '', managedRun: true, content: 'ドキュメントを整備して' },
        { id: FOLLOW_UP, role: 'user', timestamp: '', managedRun: true, content: '公開範囲も確認して' },
      ],
    }],
    compressedCapsules: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: null, selectedQuickId: QUICK, selectedSubItemId: null, centerMode: 'focus_card', executionConfigVersion: now },
  };
}

function needsInputRun(repo) {
  return {
    id: `orch-qa-${QUICK}`, session_id: QUICK, trigger_log_id: TRIGGER,
    submissions: [{ id: FOLLOW_UP, question: '', reply: '' }],
    title: 'QA run', objective: 'ドキュメントを整備して', worktree_path: repo, branch: 'main',
    orchestrator_agent: 'codex', orchestrator_model: 'gpt-6.3-astra@xhigh',
    worker_agent: 'codex', worker_model: 'gpt-6.3-astra@medium',
    status: 'needs_input', paused_status: '', managed_by: 'orchestrator',
    resume_requires_answer: true, requires_user_decision: true,
    plan_summary: 'ドキュメントを更新します',
    subtasks: [{ id: 'task-1', title: 'ドキュメント更新', role: 'implementer', prompt: '更新する', status: 'completed', summary: '更新しました' }],
    active_subtask_idx: 0, review_summary: SUMMARY,
    question: QUESTION, last_error: '', rounds: 1, worker_pid: 0, activity: [],
  };
}

async function screenshot(page, label) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, 'orchestrator-needs-input-' + label + '.png') });
}

async function verifySession(browser, qa) {
  fs.writeFileSync(qa.stateFile, JSON.stringify(seedState(qa.repo)));
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
  try {
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    await page.route('**/api/orchestrator?*', (route) => {
      const sid = new URL(route.request().url()).searchParams.get('session_id');
      return route.fulfill({ json: { status: 'ok', runs: sid === QUICK ? [needsInputRun(qa.repo)] : [] } });
    });

    await page.goto(qa.base);
    const timeline = page.locator('.chiasma-chat-timeline-scroll');
    const summary = timeline.getByText(SUMMARY);
    await summary.waitFor({ timeout: 20_000 });
    const question = timeline.locator('.goal-question').filter({ hasText: '公開範囲' });
    await question.waitFor({ timeout: 10_000 });
    await page.waitForTimeout(1_000);
    await screenshot(page, 'pending');

    assert.equal(await question.count(), 1, 'the question form is rendered exactly once');
    assert.equal(await question.locator('li').count(), 2, 'Markdown list items in the question are rendered');
    assert.equal(await question.locator('strong').filter({ hasText: '公開範囲' }).count(), 1, 'Markdown bold is rendered');
    console.log('PASS: the multi-line Markdown question is rendered as Markdown');

    const summaryBox = await summary.boundingBox();
    const questionBox = await question.boundingBox();
    assert.ok(summaryBox && questionBox && questionBox.y > summaryBox.y,
      `the question sits below the summary that points to it (summary y=${summaryBox?.y}, question y=${questionBox?.y})`);
    console.log('PASS: the question follows the summary in the latest turn');

    const viewport = await timeline.boundingBox();
    assert.ok(viewport && questionBox.y < viewport.y + viewport.height && questionBox.y + questionBox.height > viewport.y,
      'the question is visible when the timeline follows the latest turn');
    assert.equal(await question.getByRole('textbox', { name: 'オーケストレーターへの回答' }).count(), 1, 'the answer box is next to the question');
    console.log('PASS: the question and its answer box are visible at the end of the timeline');
  } finally {
    await page.close();
  }
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-orch-needs-input-'));
  const bin = prepareFakeClis(cliRoot);
  let browser;
  const qa = await startIsolatedBridge({
    env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
    keep: Boolean(process.env.CHIASMA_TEST_KEEP),
  });
  try {
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    await verifySession(browser, qa);
  } catch (error) {
    console.error('bridge log: ' + qa.bridgeLog);
    throw error;
  } finally {
    await browser?.close();
    await qa.stop();
    fs.rmSync(cliRoot, { recursive: true, force: true });
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
