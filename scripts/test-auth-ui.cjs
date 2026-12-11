#!/usr/bin/env node
// Visual check for the 認証待ち status, the auth error card, and the login launchers (Issue #24).
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-auth-ui.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
// Set CHIASMA_TEST_SCREENSHOT_DIR to keep the screenshots.
// The bridge runs through isolated-ui-bridge.cjs (temp repo / HOME / CHIASMA_HOME_DIR, no inherited CHIASMA_*),
// and fake CLIs are pinned via mockBinDir (CHIASMA_AGENT_BIN_DIR), so the real claude / codex / agy CLIs are never touched.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const AUTH_TITLE = 'QA 認証切れで止まったセッション';
const QUESTION_TITLE = 'QA 返答待ちのセッション';

async function waitFor(label, check, timeoutMs = 20_000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(150);
  }
  throw new Error('Timed out waiting for ' + label);
}

const AGY_UNSUPPORTED_REASON = 'Antigravity はアカウントを分ける手段がありません (fixture)';

function provider(id, display_name, logged_in, login_command_hint) {
  const usage_summary = logged_in ? 'ログイン済み (fixture)' : '未ログイン (fixture)';
  const multi = id !== 'antigravity';
  return {
    id, display_name, available: true, logged_in, auth_method: logged_in ? 'oauth' : 'none', usage_summary, login_command_hint,
    active_account_id: 'default',
    multi_account_supported: multi,
    multi_account_unsupported_reason: multi ? null : AGY_UNSUPPORTED_REASON,
    accounts: [{
      id: 'default', label: 'デフォルト', kind: 'default', active: true, logged_in,
      account_email: null, plan_label: null, remaining_percent: null, usage_summary,
      login_command: login_command_hint, removable: false,
    }],
  };
}

function writeFakeCli(bin, name, script) {
  fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o755 });
}

function seedState() {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  return {
    epics: [],
    quickSessions: [
      {
        id: 'qa-auth', title: AUTH_TITLE, agent: 'claude_code', stage: 'in_progress', status: 'needs_decision',
        worktreeBranch: 'main', summary: '', pulseDigest, updatedAtRank: now,
        sessionLogs: [
          { id: 'qa-auth-u1', role: 'user', timestamp: '', content: 'README を整えて' },
          { id: 'qa-auth-s1', role: 'tool', timestamp: '', content: 'Not logged in · Please run /login', eventKind: 'stderr_line' },
          { id: 'qa-auth-f1', role: 'tool', timestamp: '', content: 'プロセスが終了コード 1 で終了しました', isError: true, eventKind: 'turn_failed', agent: 'claude_code' },
        ],
      },
      {
        id: 'qa-question', title: QUESTION_TITLE, agent: 'codex', stage: 'in_progress', status: 'needs_decision',
        worktreeBranch: 'main', summary: '', pulseDigest, updatedAtRank: now - 1,
        sessionLogs: [
          { id: 'qa-q-u1', role: 'user', timestamp: '', content: '設計を見直して' },
          { id: 'qa-q-a1', role: 'assistant', timestamp: '', content: 'A案とB案のどちらで進めますか？' },
        ],
      },
    ],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { selectedQuickId: 'qa-auth', centerMode: 'focus_card' },
  };
}

/** Fake CLIs and the login marker live in their own temp dir; the bridge sandbox is owned by the helper. */
function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  const marker = path.join(root, 'claude-login.marker');
  writeFakeCli(bin, 'claude', [
    'if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; exit 0; fi',
    'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then echo \'{"loggedIn":false}\'; exit 1; fi',
    'if [ "$1" = "auth" ] && [ "$2" = "login" ]; then echo "fixture: claude auth login"; touch ' + JSON.stringify(marker) + '; exit 0; fi',
    'exit 1',
  ].join('\n'));
  writeFakeCli(bin, 'codex', 'if [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0');
  writeFakeCli(bin, 'agy', 'exit 0');
  return { bin, marker };
}

async function mockProviderRoutes(page, marker, externalCalls) {
  const statuses = () => [
    provider('claude_code', 'Anthropic Claude Code', fs.existsSync(marker), 'claude auth login'),
    provider('codex', 'OpenAI Codex', true, 'codex login'),
    provider('antigravity', 'Google Antigravity', true, 'agy'),
  ];
  for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
    await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: statuses() } }));
  }
  // Never open the real Terminal.app from the test.
  await page.route('**/api/providers/login-terminal', (r) => {
    externalCalls.push(JSON.parse(r.request().postData() || '{}'));
    return r.fulfill({ json: { status: 'ok', command: 'claude auth login' } });
  });
  await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
}

async function shoot(page, dir, name, locator) {
  if (!dir) return;
  const file = path.join(dir, name + '.png');
  if (locator) await locator.screenshot({ path: file });
  else await page.screenshot({ path: file });
  console.log('screenshot: ' + file);
}

async function checkStatusDisplay(page, shotDir) {
  const sidebarAuth = page.locator('.attention-dot.auth');
  await sidebarAuth.first().waitFor();
  assert.equal(await sidebarAuth.count(), 1, 'only the auth-failed session gets the 認証待ち marker');
  assert.equal(await sidebarAuth.getAttribute('title'), '認証待ち');
  await page.getByText(AUTH_TITLE).first().click();
  const card = page.locator('.chat-error-card.is-auth');
  await card.waitFor();
  await waitFor('composer shows 認証待ち', async () => ((await page.locator('.composer-run-status').textContent()) ?? '').includes('認証待ち'));
  assert.equal((await page.locator('.session-digest-card .mc-status-badge').first().textContent())?.trim(), '認証待ち');
  await page.getByText(QUESTION_TITLE).first().waitFor();
  await shoot(page, shotDir, '01-auth-session');
  await shoot(page, shotDir, '02-auth-error-card', card);
  return card;
}

async function checkErrorCard(page, card, externalCalls, shotDir) {
  for (const label of ['認証待ち', '別エージェントへ切り替えて再実行', '内蔵ターミナルでログイン', '外部ターミナルで開く', '設定（エージェント & CLI）を開く']) {
    assert.ok(await card.getByText(label).first().isVisible(), 'error card shows ' + label);
  }
  const pills = card.locator('.chat-error-failover-row .chat-error-failover-pill');
  assert.ok((await pills.count()) >= 1, 'offers at least one other agent');
  assert.ok(!(await pills.allTextContents()).some((t) => /Claude|Sonnet|Opus|Fable|Haiku/.test(t)), 'never offers the failed agent');
  await card.getByRole('button', { name: '外部ターミナルで開く' }).click();
  await waitFor('external terminal request', async () => externalCalls.length === 1);
  assert.deepEqual(externalCalls[0], { agent: 'claude_code' });
  await card.getByRole('button', { name: /設定（エージェント & CLI）を開く/ }).click();
}

async function checkSettingsLogin(page, marker, externalCalls, shotDir) {
  const claudeRow = page.locator('.provider-status-row').filter({ hasText: 'Anthropic Claude Code' });
  await claudeRow.waitFor();
  assert.ok(await claudeRow.getByText('未ログイン').first().isVisible());
  await shoot(page, shotDir, '03-settings-provider-login', page.locator('.provider-quota-card'));
  // Account list: the active default account is marked and cannot be removed; Antigravity shows why it has no add form.
  assert.ok(await claudeRow.getByText('使用中').first().isVisible());
  assert.equal(await claudeRow.getByRole('button', { name: '削除' }).count(), 0);
  assert.ok(await claudeRow.getByPlaceholder('表示名（例: 個人用）').isVisible());
  const agyRow = page.locator('.provider-status-row').filter({ hasText: 'Google Antigravity' });
  assert.ok(await agyRow.getByText(AGY_UNSUPPORTED_REASON, { exact: false }).isVisible());
  assert.equal(await agyRow.getByPlaceholder('表示名（例: 個人用）').count(), 0);
  // Re-login for a provider that already reads as logged in must not report success on the cached status.
  const codexRow = page.locator('.provider-status-row').filter({ hasText: 'OpenAI Codex' });
  await codexRow.getByRole('button', { name: '外部ターミナルで開く' }).click();
  await waitFor('codex external login request carries the account id', async () => externalCalls.length === 2);
  assert.deepEqual(externalCalls[1], { agent: 'codex', account_id: 'default' });
  await delay(7_000);
  assert.equal(await page.getByText('Codex のログインを確認しました', { exact: false }).count(), 0);
  await claudeRow.getByRole('button', { name: '内蔵ターミナルでログイン', exact: true }).click();
  await waitFor('fake claude auth login ran in the built-in terminal', async () => fs.existsSync(marker), 30_000);
  await waitFor('login re-detected and confirmed', async () => (await page.getByText('Claude Code のログインを確認しました', { exact: false }).count()) > 0, 30_000);
  await shoot(page, shotDir, '04-login-terminal-confirmed');
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const shotDir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (shotDir) fs.mkdirSync(shotDir, { recursive: true });
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-auth-clis-'));
  const clis = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      seedState: seedState(),
      mockBinDir: clis.bin,
      env: { SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    const externalCalls = [];
    await mockProviderRoutes(page, clis.marker, externalCalls);
    await page.goto(qa.base);
    const card = await checkStatusDisplay(page, shotDir);
    await checkErrorCard(page, card, externalCalls, shotDir);
    await checkSettingsLogin(page, clis.marker, externalCalls, shotDir);
    console.log('auth UI verification passed');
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
