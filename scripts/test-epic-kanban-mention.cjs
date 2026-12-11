#!/usr/bin/env node
// UI regression: sending a leading agent mention (e.g. `@codex ...`) from the Epic Kanban
// composer (centerMode === 'table', no session selected) must run `/api/session/run` with
// the mentioned agent and its default model/effort while keeping the newly created session's
// saved composer settings (`seedSessionComposerSettings`) at the pre-mention selection.
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-epic-kanban-mention.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
// Set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const EPIC_ID = 'qa-epic-mention';
const EPIC_NAME = 'QA メンション検証 Epic';
const MENTION_BODY = 'ログイン処理の原因を調べて';
const FOLLOWUP_BODY = '次の確認もお願い';

async function waitFor(label, check, timeoutMs = 20_000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(150);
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

function writeFakeCli(bin, name, script) {
  fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o755 });
}

function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  writeFakeCli(bin, 'claude', 'if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; exit 0; fi\nexit 0');
  writeFakeCli(bin, 'codex', 'if [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0');
  writeFakeCli(bin, 'agy', 'exit 0');
  return bin;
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
        dateGroup: '今日',
        mentalContextSnapshot: {
          headline: EPIC_NAME,
          remainingSummary: '',
          lastUpdated: '',
        },
        items: [],
        artifacts: [],
        changes: [],
      },
    ],
    quickSessions: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: {
      activeEpicId: EPIC_ID,
      selectedQuickId: null,
      selectedSubItemId: null,
      centerMode: 'table',
    },
  };
}

async function mockRoutes(page, runBodies) {
  for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
    await page.route(route, (r) => r.fulfill({
      json: {
        status: 'ok',
        providers: [
          provider('claude_code', 'Anthropic Claude Code'),
          provider('codex', 'OpenAI Codex'),
          provider('antigravity', 'Google Antigravity'),
        ],
      },
    }));
  }
  await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
  await page.route('**/api/session/run', (r) => {
    runBodies.push(JSON.parse(r.request().postData() || '{}'));
    return r.fulfill({ status: 400, json: { status: 'error', error: 'mocked: QA は実行しません' } });
  });
}

async function sendMessage(page, text) {
  const input = page.getByLabel('メッセージ');
  await input.fill(text);
  await page.getByRole('button', { name: '送信' }).click();
}

async function shoot(page, dir, name) {
  if (!dir) return;
  fs.mkdirSync(dir, { recursive: true });
  const file = path.join(dir, name + '.png');
  await page.screenshot({ path: file });
  console.log('screenshot: ' + file);
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-epic-mention-clis-'));
  const bin = prepareFakeClis(cliRoot);
  const shotDir = process.env.CHIASMA_TEST_SCREENSHOT_DIR || '';
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      seedState: seedState(),
      mockBinDir: bin,
      env: { SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    page.on('pageerror', (err) => console.error('pageerror:', err));
    const runBodies = [];
    await mockRoutes(page, runBodies);
    await page.goto(qa.base);

    const modelTrigger = page.getByRole('button', { name: '実行設定とモデルを選択' });
    await modelTrigger.waitFor();
    await waitFor('composer defaults to Claude Opus 5.5', async () => {
      const text = (await modelTrigger.textContent()) || '';
      return text.includes('Claude Opus 5.5');
    });

    // Ensure Epic Kanban view (centerMode === 'table') is active.
    const epicHeading = page.getByText(EPIC_NAME).first();
    await epicHeading.waitFor();
    await page.locator('.single-epic-board-wrapper').first().waitFor();

    // 1. Send a leading @codex mention from the Epic Kanban composer.
    await sendMessage(page, `@codex ${MENTION_BODY}`);
    await waitFor('mention turn reaches /api/session/run', async () => runBodies.length >= 1);

    const firstRun = runBodies[0];
    assert.equal(firstRun.epic_id, EPIC_ID, 'first run must belong to the active epic');
    assert.equal(firstRun.agent, 'codex', 'first run must route to mentioned agent codex');
    assert.equal(firstRun.model_id, 'gpt-6.2-astra', 'first run must use codex default model_id');
    assert.equal(firstRun.effort, 'xhigh', 'first run must use codex default effort');
    assert.equal(firstRun.prompt, MENTION_BODY, 'leading @codex mention must be stripped from prompt');
    await shoot(page, shotDir, '01-epic-kanban-after-mention');

    // 2. Open the newly created card and verify its composer settings kept the pre-mention selection.
    const createdCard = page.locator('.minimal-lane-card').first();
    await createdCard.waitFor();
    await createdCard.click();
    await waitFor('focused session keeps Claude Opus 5.5 in composer', async () => {
      const text = (await modelTrigger.textContent()) || '';
      return text.includes('Claude Opus 5.5');
    });
    const focusedModelText = (await modelTrigger.textContent()) || '';
    assert.ok(
      focusedModelText.includes('Claude Opus 5.5') && !focusedModelText.includes('GPT-6.2'),
      'new session composer must preserve pre-mention selection, got: ' + focusedModelText
    );
    await shoot(page, shotDir, '02-created-subsession-composer');

    // 3. Follow-up turn without a mention must run on the saved Claude selection (one-turn override only).
    await sendMessage(page, FOLLOWUP_BODY);
    await waitFor('follow-up turn reaches /api/session/run', async () => runBodies.length >= 2);
    const secondRun = runBodies[1];
    assert.equal(secondRun.session_id, firstRun.session_id, 'follow-up must target the same sub-session');
    assert.equal(secondRun.agent, 'claude_code', 'follow-up must use saved claude_code agent');
    assert.equal(secondRun.model_id, 'claude-opus-5-5', 'follow-up must use saved claude-opus-5-5 model_id');
    assert.equal(secondRun.effort, 'high', 'follow-up must use saved high effort');
    assert.equal(secondRun.prompt, FOLLOWUP_BODY);

    console.log(
      'epic kanban mention verification passed (run1: ' +
        firstRun.agent + '/' + firstRun.model_id + '@' + firstRun.effort +
        ', run2: ' +
        secondRun.agent + '/' + secondRun.model_id + '@' + secondRun.effort + ')'
    );
  } catch (error) {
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
