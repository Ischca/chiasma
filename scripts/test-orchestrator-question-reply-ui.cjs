#!/usr/bin/env node
// E2E: a question sent to a paused orchestrator run is answered by a separate process while the
// run stays paused. The reply must appear in the open session without reopening it, and polling
// must stop once the reply has arrived (#142).
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-orchestrator-question-reply-ui.cjs   (set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const QUICK = 'quick-orchestrator-question';
const TRIGGER = `${QUICK}-orch-trigger`;
const QUESTION_ID = `${QUICK}-orch-question`;
const QUESTION = 'これマージしてしまっていいのかな？';
const REPLY = 'まだマージしない方がいいです（fixture の回答）';
const PLAN = 'fixture の計画を実行します';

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
        { id: TRIGGER, role: 'user', timestamp: '', managedRun: true, content: 'fixture の作業を進めて' },
        { id: QUESTION_ID, role: 'user', timestamp: '', managedRun: true, content: QUESTION },
      ],
    }],
    compressedCapsules: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: null, selectedQuickId: QUICK, selectedSubItemId: null, centerMode: 'focus_card', executionConfigVersion: now },
  };
}

function pausedRun(repo, reply) {
  return {
    id: `orch-qa-${QUICK}`, session_id: QUICK, trigger_log_id: TRIGGER,
    submissions: [{ id: QUESTION_ID, question: QUESTION, reply }],
    title: 'QA run', objective: 'fixture の作業を進めて', worktree_path: repo, branch: 'main',
    orchestrator_agent: 'codex', orchestrator_model: 'gpt-6.3-astra@xhigh',
    worker_agent: 'codex', worker_model: 'gpt-6.3-astra@medium',
    status: 'paused', paused_status: 'ready_subtask', managed_by: 'orchestrator',
    plan_summary: PLAN, subtasks: [], active_subtask_idx: 0, review_summary: '',
    question: '', last_error: '', rounds: 0, worker_pid: 0, activity: [],
  };
}

async function screenshot(page, label) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, 'orchestrator-question-' + label + '.png') });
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
    let reply = '';
    const polls = [];
    await page.route('**/api/orchestrator?*', (route) => {
      const sid = new URL(route.request().url()).searchParams.get('session_id');
      if (sid !== QUICK) return route.fulfill({ json: { status: 'ok', runs: [] } });
      polls.push(Date.now());
      return route.fulfill({ json: { status: 'ok', runs: [pausedRun(qa.repo, reply)] } });
    });

    await page.goto(qa.base);
    const timeline = page.locator('.chiasma-chat-timeline-scroll');
    await timeline.getByText(PLAN).waitFor({ timeout: 20_000 });
    await timeline.getByText(QUESTION).waitFor();
    await screenshot(page, 'pending');
    assert.equal(await timeline.getByText(REPLY).count(), 0, 'no reply before the answer exists');
    const pollsWhilePending = polls.length;
    await page.waitForTimeout(4_000);
    assert.ok(polls.length > pollsWhilePending, `polling continues while the question is pending (${pollsWhilePending} -> ${polls.length})`);
    console.log('PASS: polling continues for a paused run with an unanswered question');

    reply = REPLY;
    await timeline.getByText(REPLY).waitFor({ timeout: 10_000 });
    await screenshot(page, 'answered');
    const questionBox = await timeline.getByText(QUESTION).boundingBox();
    const replyBox = await timeline.getByText(REPLY).boundingBox();
    assert.ok(questionBox && replyBox && replyBox.y > questionBox.y, 'the reply follows the question');
    console.log('PASS: the reply appears after the question without reopening the session');

    const pollsAfterReply = polls.length;
    await page.waitForTimeout(7_000);
    assert.ok(polls.length - pollsAfterReply <= 1, `polling stops once answered (${polls.length - pollsAfterReply} more polls)`);
    console.log('PASS: polling stops once the question has been answered');
  } finally {
    await page.close();
  }
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-orch-question-'));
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
