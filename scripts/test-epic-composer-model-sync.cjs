#!/usr/bin/env node
// UI regression: a message sent from the Epic kanban must create a session whose composer shows the same
// settings that were selected when sending (orchestrator planner / subagent models, continuous goal, standard model).
// Before the fix, managed runs (orchestrator / goal) stored no per-session composer settings, so the new session fell back to
// `applySessionModel`: mode forced to standard and goal forced off.
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-epic-composer-model-sync.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
// The bridge runs through isolated-ui-bridge.cjs (temp repo / HOME / CHIASMA_HOME_DIR, no inherited CHIASMA_*) with fake CLIs
// first on PATH; /api/orchestrator, /api/goals and /api/session/run are mocked so no real agent runs.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const EPIC_ID = 'qa-epic';
const EPIC_NAME = 'QA Epic モデル同期';
// Three distinct models so standard / planner / subagent can never be mistaken for one another.
const STANDARD = { agent: 'claude_code', modelId: 'claude-opus-5-5', effort: 'high' };
const PLANNER = { agent: 'codex', modelId: 'gpt-6.2-astra', effort: 'high' };
const SUBAGENT = { agent: 'codex', modelId: 'gpt-6.2-sol', effort: 'low' };

async function waitFor(label, check, timeoutMs = 20_000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(150);
  }
  throw new Error('Timed out waiting for ' + label);
}

function provider(id, display_name) {
  return { id, display_name, available: true, logged_in: true, auth_method: 'oauth', usage_summary: 'ログイン済み (fixture)', login_command_hint: id };
}

function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  const write = (name, script) => fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o755 });
  write('claude', 'if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; exit 0; fi\nexit 0');
  write('codex', 'if [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0');
  write('agy', 'exit 0');
  return bin;
}

function seedState() {
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  return {
    epics: [{
      id: EPIC_ID, name: EPIC_NAME, stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: Date.now(), createdAtRank: Date.now(),
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [],
      items: [{
        id: 'qa-existing-item', prOrIssueCode: '#1', title: 'QA 既存のサブセッション', repo: 'repo',
        stage: 'in_progress', stateSummary: '', nextActionText: '', health: 'healthy', worktreeBranch: 'main',
        additions: 0, deletions: 0, assignedAgent: 'claude_code', pulseDigest, sessionLogs: [],
      }],
    }],
    quickSessions: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: {
      activeEpicId: EPIC_ID, selectedQuickId: null, selectedSubItemId: null, centerMode: 'table',
      executionConfigVersion: Date.now(),
      executionConfig: { mode: 'standard', standard: STANDARD, orchestrator: { planner: PLANNER }, subagent: SUBAGENT },
    },
  };
}

function managedRun(body, repo, extra) {
  return {
    id: 'qa-run-' + body.session_id, session_id: body.session_id, trigger_log_id: body.trigger_log_id || 'qa-trigger',
    status: 'planning', branch: 'feat/qa-managed', worktree_path: repo, submissions: [], ...extra,
  };
}

async function mockRoutes(page, repo, seen) {
  for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
    await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
      provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
    ] } }));
  }
  await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
  await page.route('**/api/session/run', (r) => {
    const body = JSON.parse(r.request().postData() || '{}');
    seen.run.push(body);
    return r.fulfill({ json: { status: 'ok', branch: 'feat/qa-direct', worktree_path: repo } });
  });
  await page.route('**/api/orchestrator', (r) => {
    if (r.request().method() !== 'POST') return r.continue();
    const body = JSON.parse(r.request().postData() || '{}');
    seen.orchestrator.push(body);
    return r.fulfill({ json: { status: 'ok', run: managedRun(body, repo) } });
  });
  await page.route('**/api/goals', (r) => {
    if (r.request().method() !== 'POST') return r.continue();
    const body = JSON.parse(r.request().postData() || '{}');
    seen.goals.push(body);
    return r.fulfill({ json: { status: 'ok', goal: managedRun(body, repo) } });
  });
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-epic-sync-clis-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
      seedState: seedState(),
    });

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    const seen = { run: [], orchestrator: [], goals: [] };
    await mockRoutes(page, fs.realpathSync(qa.repo), seen);
    await page.goto(qa.base);

    const picker = page.getByRole('button', { name: '実行設定とモデルを選択' });
    const composer = page.getByRole('textbox', { name: 'メッセージ' });
    const send = page.getByRole('button', { name: '送信', exact: true });
    const goalToggle = page.locator('.goal-mode-toggle');
    const isOrchestrator = async () => /is-orchestrator/.test((await picker.getAttribute('class')) || '');
    const pickerText = async () => ((await picker.textContent()) || '').replace(/\s+/g, ' ').trim();
    const goalOn = async () => (await goalToggle.getAttribute('aria-pressed')) === 'true';

    const openBoard = async () => {
      const row = page.locator('.conductor-item').filter({ hasText: EPIC_NAME }).first();
      await row.waitFor();
      await row.click();
      await composer.waitFor();
      // Epic kanban: no session is focused, so a send creates a new sub-session under the epic.
      await waitFor('epic board shown', async () => (await page.getByText('QA 既存のサブセッション').count()) > 0);
    };
    const setMode = async (mode) => {
      await picker.click();
      if (mode === 'orchestrator') {
        // Click the row label: the meta text at the row centre opens the orchestrator settings view instead of switching.
        await page.locator('[data-flyout-kind="orchestrator"] .codex-model-row-name').click();
      } else {
        // The flyout of an active orchestrator has an explicit "通常実行" switch; otherwise pick the standard model row.
        const explicit = page.getByRole('button', { name: '通常実行', exact: true });
        if (await explicit.count()) await explicit.click();
        else await page.getByRole('button', { name: /^Claude Opus 5\.5/ }).first().click();
      }
      await page.keyboard.press('Escape');
    };
    const requestCount = () => seen.run.length + seen.orchestrator.length + seen.goals.length;
    const sendFromBoard = async (text) => {
      const before = requestCount();
      await composer.fill(text);
      await send.click();
      await waitFor('request reaches the bridge mock', async () => requestCount() >= before + 1);
      await waitFor('new session is focused', async () => (await page.getByText(text).count()) > 0);
    };

    await waitFor('workspace restored', async () => (await pickerText()).length > 0 && !(await picker.isDisabled()));
    await openBoard();

    // --- Case A: orchestrator (planner / subagent models differ from the standard model) ---
    await setMode('orchestrator');
    await waitFor('orchestrator mode on', isOrchestrator);
    const beforeA = await pickerText();
    assert.ok(beforeA.includes('/'), 'orchestrator trigger shows planner / subagent: ' + beforeA);
    assert.equal(await goalOn(), false, 'case A: goal off before sending');
    await sendFromBoard('QA オーケストレーターで送る');
    assert.equal(seen.orchestrator.length, 1, 'orchestrator request sent');
    assert.equal(seen.orchestrator[0].orchestrator_model, PLANNER.modelId + '@' + PLANNER.effort);
    assert.equal(seen.orchestrator[0].worker_model, SUBAGENT.modelId + '@' + SUBAGENT.effort);
    await waitFor('case A: new session keeps orchestrator mode', isOrchestrator);
    assert.equal(await pickerText(), beforeA, 'case A: planner / subagent display matches what was sent');
    assert.equal(await goalOn(), false, 'case A: goal stays off');
    console.log('PASS A: orchestrator session shows "' + beforeA + '"');

    // --- Case B: continuous goal ---
    await openBoard();
    await setMode('standard');
    await waitFor('standard mode on', async () => !(await isOrchestrator()));
    if (!(await goalOn())) await goalToggle.click();
    await waitFor('goal on', goalOn);
    const beforeB = await pickerText();
    await sendFromBoard('QA 継続ゴールで送る');
    assert.equal(seen.goals.length, 1, 'goal request sent');
    await waitFor('case B: new session keeps goal on', goalOn);
    assert.equal(await isOrchestrator(), false, 'case B: stays in standard mode');
    assert.equal(await pickerText(), beforeB, 'case B: standard model display matches what was sent');
    console.log('PASS B: goal session keeps goal on, shows "' + beforeB + '"');

    // --- Case C: plain standard send (regression guard for the non-managed path) ---
    await openBoard();
    await waitFor('composer ready', async () => !(await picker.isDisabled()));
    if (await goalOn()) await goalToggle.click();
    await waitFor('goal off', async () => !(await goalOn()));
    if (await isOrchestrator()) await setMode('standard');
    await waitFor('standard mode on', async () => !(await isOrchestrator()));
    const beforeC = await pickerText();
    const textC = 'QA 通常モードで送る';
    await sendFromBoard(textC);
    assert.equal(seen.run.length >= 1, true, 'session/run request sent');
    assert.equal(seen.orchestrator.length + seen.goals.length, 2, 'standard send did not use managed endpoints');
    // A standard send keeps the kanban on screen, so the new composer is not shown yet: open the new card
    // (title = first 32 chars of the message) and compare the composer of the session itself.
    await page.locator('.minimal-lane-card').filter({ hasText: textC.slice(0, 32) }).first().click();
    await waitFor('case C: new session opened', async () => /と作業する$/.test((await composer.getAttribute('placeholder')) || ''));
    await waitFor('case C: sent text in timeline', async () => (await page.getByText(textC).count()) > 0);
    await waitFor('case C: composer ready', async () => !(await picker.isDisabled()));
    assert.equal(await isOrchestrator(), false, 'case C: standard mode kept in the new session');
    assert.equal(await goalOn(), false, 'case C: goal stays off in the new session');
    assert.equal(await pickerText(), beforeC, 'case C: new session model display matches what was sent');
    console.log('PASS C: standard session shows "' + beforeC + '"');
  } catch (error) {
    const shot = process.env.CHIASMA_TEST_SCREENSHOT;
    const livePage = browser?.contexts().flatMap((context) => context.pages())[0];
    if (shot && livePage) await livePage.screenshot({ path: shot });
    if (qa) console.error('bridge log: ' + qa.bridgeLog);
    throw error;
  } finally {
    await browser?.close();
    await qa?.stop();
    fs.rmSync(cliRoot, { recursive: true, force: true });
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
