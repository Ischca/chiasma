#!/usr/bin/env node
// Visual check for the 認証待ち status, the auth error card, and the login launchers (Issue #24).
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-auth-ui.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
// Set CHIASMA_TEST_SCREENSHOT_DIR to keep the screenshots.
// HOME and CHIASMA_HOME_DIR point at a temp dir and fake CLIs come first on PATH,
// so the real claude / codex / agy credentials are never touched.
const assert = require('node:assert/strict');
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const AUTH_TITLE = 'QA 認証切れで止まったセッション';
const QUESTION_TITLE = 'QA 返答待ちのセッション';

async function availablePort() {
  const server = net.createServer();
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  await new Promise((resolve) => server.close(resolve));
  return port;
}

async function waitFor(label, check, timeoutMs = 20_000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(150);
  }
  throw new Error('Timed out waiting for ' + label);
}

function provider(id, display_name, logged_in, login_command_hint) {
  return { id, display_name, available: true, logged_in, auth_method: logged_in ? 'oauth' : 'none', usage_summary: logged_in ? 'ログイン済み (fixture)' : '未ログイン (fixture)', login_command_hint };
}

function writeFakeCli(bin, name, script) {
  fs.writeFileSync(path.join(bin, name), '#!/bin/sh\n' + script + '\n', { mode: 0o755 });
}

function seedState(stateFile) {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  fs.writeFileSync(stateFile, JSON.stringify({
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
  }));
}

function prepareFixture(root) {
  const repo = path.join(root, 'repo');
  const bin = path.join(root, 'bin');
  const home = path.join(root, 'home');
  const ui = path.join(root, 'ui');
  const stateFile = path.join(repo, '.chiasma', 'workspace-state.json');
  for (const dir of [bin, home, ui, path.dirname(stateFile)]) fs.mkdirSync(dir, { recursive: true });
  const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
  git('init', '-b', 'main');
  git('-c', 'core.hooksPath=/dev/null', '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
    '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-m', 'Fixture');
  seedState(stateFile);
  const marker = path.join(root, 'claude-login.marker');
  writeFakeCli(bin, 'claude', [
    'if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; exit 0; fi',
    'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then echo \'{"loggedIn":false}\'; exit 1; fi',
    'if [ "$1" = "auth" ] && [ "$2" = "login" ]; then echo "fixture: claude auth login"; touch ' + JSON.stringify(marker) + '; exit 0; fi',
    'exit 1',
  ].join('\n'));
  writeFakeCli(bin, 'codex', 'if [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0');
  writeFakeCli(bin, 'agy', 'exit 0');
  return { repo, bin, home, ui, marker };
}

function bundleUi(project, ui) {
  execFileSync(process.env.CHIASMA_TEST_ESBUILD || path.join(project, 'node_modules/.bin/esbuild'),
    ['src/main.tsx', '--bundle', '--jsx=automatic', '--outfile=' + path.join(ui, 'bundle.js')],
    { cwd: project });
  // esbuild writes bundle.css from the CSS imports in main.tsx, with the @import chain resolved.
  fs.writeFileSync(path.join(ui, 'index.html'), `<!doctype html>
<html lang="ja"><head><meta charset="utf-8"><link rel="stylesheet" href="/bundle.css"></head>
<body><div id="root"></div><script src="/bundle.js"></script></body></html>`);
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

async function checkSettingsLogin(page, marker, shotDir) {
  const claudeRow = page.locator('.provider-status-row').filter({ hasText: 'Anthropic Claude Code' });
  await claudeRow.waitFor();
  assert.ok(await claudeRow.getByText('未ログイン').first().isVisible());
  await shoot(page, shotDir, '03-settings-provider-login', page.locator('.provider-quota-card'));
  // Re-login for a provider that already reads as logged in must not report success on the cached status.
  const codexRow = page.locator('.provider-status-row').filter({ hasText: 'OpenAI Codex' });
  await codexRow.getByRole('button', { name: '外部ターミナルで開く' }).click();
  await delay(7_000);
  assert.equal(await page.getByText('Codex のログインを確認しました', { exact: false }).count(), 0);
  await claudeRow.getByRole('button', { name: /内蔵ターミナルでログイン/ }).click();
  await waitFor('fake claude auth login ran in the built-in terminal', async () => fs.existsSync(marker), 30_000);
  await waitFor('login re-detected and confirmed', async () => (await page.getByText('Claude Code のログインを確認しました', { exact: false }).count()) > 0, 30_000);
  await shoot(page, shotDir, '04-login-terminal-confirmed');
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const project = path.resolve(__dirname, '..');
  const binary = path.resolve(process.env.CHIASMA_TEST_BINARY ||
    path.resolve(project, process.env.CARGO_TARGET_DIR || 'target', 'debug/agent-kanban-desktop'));
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-auth-ui-'));
  const shotDir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (shotDir) fs.mkdirSync(shotDir, { recursive: true });
  const fixture = prepareFixture(root);
  bundleUi(project, fixture.ui);
  const port = await availablePort();
  const base = 'http://127.0.0.1:' + port;
  const log = fs.openSync(path.join(root, 'bridge.log'), 'w');
  const bridge = spawn(binary, ['--server-only'], {
    cwd: fixture.repo,
    stdio: ['ignore', log, log],
    env: {
      ...process.env,
      HOME: fixture.home,
      CHIASMA_HOME_DIR: path.join(fixture.home, '.chiasma'),
      PATH: fixture.bin + path.delimiter + process.env.PATH,
      SHELL: '/bin/zsh',
      CHIASMA_DEV_PREVIEW: '1',
      CHIASMA_DIST_DIR: fixture.ui,
      CHIASMA_PORT: String(port),
    },
  });
  fs.closeSync(log);
  let browser;
  try {
    await waitFor('bridge readiness', async () => {
      try { return (await fetch(base)).ok; } catch { return false; }
    });
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    const externalCalls = [];
    await mockProviderRoutes(page, fixture.marker, externalCalls);
    await page.goto(base);
    const card = await checkStatusDisplay(page, shotDir);
    await checkErrorCard(page, card, externalCalls, shotDir);
    await checkSettingsLogin(page, fixture.marker, shotDir);
    console.log('auth UI verification passed');
  } catch (error) {
    console.error('bridge log: ' + path.join(root, 'bridge.log'));
    throw error;
  } finally {
    await browser?.close();
    const exited = bridge.exitCode === null ? once(bridge, 'exit') : Promise.resolve();
    bridge.kill();
    await Promise.race([exited, delay(5_000)]);
    if (!process.env.CHIASMA_TEST_KEEP) fs.rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
