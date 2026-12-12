#!/usr/bin/env node
// UI regression: a session without a PR can be completed manually from the session menu (and undone),
// while a session with an open PR only shows a note that it completes on merge.
// Requires Playwright with Chromium installed and a built debug bridge (see test-epic-composer-model-sync.cjs).
// Run: node scripts/test-session-manual-completion-ui.cjs   (CHIASMA_TEST_SCREENSHOT_DIR=<dir> keeps screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const NO_PR = 'QA 調査セッション';
const WITH_PR = 'QA PR ありセッション';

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

function item(id, title, extra) {
  return {
    id, prOrIssueCode: '#' + id.length, title, repo: 'repo', stage: 'in_progress', stateSummary: '', nextActionText: '',
    health: 'healthy', worktreeBranch: 'main', additions: 0, deletions: 0, assignedAgent: 'claude_code',
    pulseDigest: { conclusionLines: [], blockerReason: '', options: [] }, sessionLogs: [], ...extra,
  };
}

function seedState() {
  const now = Date.now();
  return {
    epics: [{
      id: 'qa-epic', name: 'QA Epic 手動完了', stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: now, createdAtRank: now,
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [],
      items: [
        item('qa-no-pr', NO_PR, {}),
        item('qa-with-pr', WITH_PR, { linkedPrs: [{ number: 7, url: 'https://github.com/example/repo/pull/7', state: 'OPEN' }] }),
      ],
    }],
    quickSessions: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: 'qa-epic', selectedQuickId: null, selectedSubItemId: null, centerMode: 'table', executionConfigVersion: Date.now() },
  };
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

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-completion-clis-'));
  const bin = prepareFakeClis(cliRoot);
  const shotDir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (shotDir) fs.mkdirSync(shotDir, { recursive: true });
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
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    await page.goto(qa.base);

    const shot = (name) => (shotDir ? page.screenshot({ path: path.join(shotDir, name + '.png') }) : Promise.resolve());
    const row = (title) => page.locator('.sub-session-item').filter({ hasText: title }).first();
    const markLabels = async (title) => row(title).evaluate((el) => [...el.querySelectorAll('[aria-label]')].map((n) => n.getAttribute('aria-label')));
    const openMenu = async () => {
      const btn = page.getByRole('button', { name: 'GitHub連携メニュー' });
      if ((await btn.getAttribute('aria-expanded')) !== 'true') await btn.click();
      await page.getByRole('complementary', { name: 'セッションGitHub連携メニュー' }).waitFor();
    };

    await page.locator('.conductor-item').filter({ hasText: 'QA Epic 手動完了' }).first().click();
    await row(NO_PR).waitFor();

    // --- No PR: complete, then undo ---
    await row(NO_PR).locator('.session-item-trigger').click();
    await openMenu();
    const complete = page.getByRole('button', { name: '完了にする', exact: true });
    await complete.waitFor();
    await shot('1-no-pr-menu-before');
    const before = await markLabels(NO_PR);
    await complete.click();
    await page.getByRole('button', { name: '完了を取り消す', exact: true }).waitFor();
    await waitFor('sidebar shows 完了', async () => (await markLabels(NO_PR)).includes('完了'));
    assert.ok(!before.includes('完了'), 'not 完了 before completing: ' + before);
    await shot('2-no-pr-completed');
    console.log('PASS: manual completion -> sidebar label "完了" (before: ' + before.join(',') + ')');

    await page.getByRole('button', { name: '完了を取り消す', exact: true }).click();
    await complete.waitFor();
    await waitFor('sidebar label reverted', async () => !(await markLabels(NO_PR)).includes('完了'));
    await shot('3-no-pr-undone');
    console.log('PASS: undo restores "' + (await markLabels(NO_PR)).join(',') + '"');

    // --- Open PR: no button, only a note ---
    await row(WITH_PR).locator('.session-item-trigger').click();
    await openMenu();
    await page.getByText('PR がマージされると自動で完了になります').waitFor();
    assert.equal(await page.getByRole('button', { name: '完了にする', exact: true }).count(), 0, 'no complete button with an open PR');
    await shot('4-open-pr-menu');
    console.log('PASS: open PR session shows the merge note and no button');

    // The isolated sandbox is what got mutated, never the real workspace state.
    assert.ok(qa.repo.startsWith(fs.realpathSync(os.tmpdir())) || qa.repo.includes('chiasma-qa-'), 'sandbox repo: ' + qa.repo);
  } catch (error) {
    const livePage = browser?.contexts().flatMap((context) => context.pages())[0];
    if (shotDir && livePage) await livePage.screenshot({ path: path.join(shotDir, 'failure.png') });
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
