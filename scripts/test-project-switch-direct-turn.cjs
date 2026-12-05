#!/usr/bin/env node
// UI regression: after switching projects in the sidebar, a single-model (direct) turn must not send the previous
// project's repository as `target_repo_path` (the backend rejects it with 「指定されたリポジトリは現在のプロジェクトに属していません」).
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-project-switch-direct-turn.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
// The bridge runs through isolated-ui-bridge.cjs (temp repo A / HOME / CHIASMA_HOME_DIR, no inherited CHIASMA_*);
// repo B lives in the same sandbox and fake CLIs come first on PATH. /api/session/run and /api/orchestrator are mocked.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const ORCH_TITLE = 'QA Orchestratorで始めたセッション';
const DIRECT_TITLE = 'QA 単一モデルで始めたセッション';
const PROJECT_B_NAME = 'qa-project-b';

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

function initRepoB(root) {
  const repo = path.join(root, PROJECT_B_NAME);
  fs.mkdirSync(repo, { recursive: true });
  const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
  git('init', '-qb', 'main');
  git('-c', 'core.hooksPath=/dev/null', '-c', 'user.name=Chiasma QA', '-c', 'user.email=qa@example.invalid',
    '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '-m', 'Chiasma QA fixture B');
  return repo;
}

function seedStateB() {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  const session = (id, title, rank, userLog) => ({
    id, title, agent: 'claude_code', stage: 'in_progress', status: 'needs_decision',
    worktreeBranch: 'main', summary: '', pulseDigest, updatedAtRank: rank,
    sessionLogs: [
      userLog,
      { id: id + '-a1', role: 'assistant', timestamp: '', content: '了解しました。続きをどうぞ。' },
    ],
  });
  return {
    epics: [],
    quickSessions: [
      session('qa-orch', ORCH_TITLE, now, { id: 'qa-orch-u1', role: 'user', timestamp: '', content: '最初の依頼', managedRun: true }),
      session('qa-direct', DIRECT_TITLE, now - 1, { id: 'qa-direct-u1', role: 'user', timestamp: '', content: '最初の依頼' }),
    ],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { selectedQuickId: 'qa-direct', centerMode: 'focus_card' },
  };
}

/** The bridge injects its auth token into index.html; read it the same way the page does. */
async function readAuthToken(base) {
  const html = await (await fetch(base)).text();
  const match = /__CHIASMA_AUTH_TOKEN__="([^"]+)"/.exec(html);
  assert.ok(match, 'auth token injected into index.html');
  return match[1];
}

async function registerProjectB(base, repoB) {
  const res = await fetch(base + '/api/projects/create', {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-chiasma-token': await readAuthToken(base) },
    body: JSON.stringify({ sourceKind: 'existing_folder', repoPath: repoB, name: PROJECT_B_NAME, switchTo: false }),
  });
  const data = await res.json();
  assert.equal(data.status, 'ok', 'project B registered: ' + JSON.stringify(data));
  return data;
}

async function mockRoutes(page, runBodies, orchestratorBodies) {
  for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
    await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
      provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
    ] } }));
  }
  await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
  await page.route('**/api/session/run', (r) => {
    runBodies.push(JSON.parse(r.request().postData() || '{}'));
    return r.fulfill({ status: 400, json: { status: 'error', error: 'mocked: QA は実行しません' } });
  });
  await page.route('**/api/orchestrator', (r) => {
    if (r.request().method() === 'POST') {
      orchestratorBodies.push(JSON.parse(r.request().postData() || '{}'));
      return r.fulfill({ status: 400, json: { status: 'error', error: 'mocked: QA は実行しません' } });
    }
    return r.continue();
  });
}

async function sendMessage(page, text) {
  const input = page.getByLabel('メッセージ');
  await input.fill(text);
  await page.getByRole('button', { name: '送信' }).click();
}

function assertRepoScoped(body, repoB, label) {
  const target = body.target_repo_path;
  assert.ok(
    target === undefined || target === null || fs.realpathSync(target) === repoB,
    label + ': target_repo_path must be repo B or unset, got ' + JSON.stringify(target)
  );
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-switch-clis-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    const repoB = initRepoB(qa.root);
    fs.mkdirSync(path.join(repoB, '.chiasma'), { recursive: true });
    const stateFileB = path.join(repoB, '.chiasma', 'workspace-state.json');
    fs.writeFileSync(stateFileB, JSON.stringify(seedStateB()));
    await registerProjectB(qa.base, repoB);

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.setDefaultTimeout(15_000);
    const runBodies = [];
    const orchestratorBodies = [];
    await mockRoutes(page, runBodies, orchestratorBodies);
    await page.goto(qa.base);

    // Loaded while project A (the bridge repo) is active, then switch to B from the sidebar.
    const row = page.locator('.sidebar-project-row').filter({ hasText: PROJECT_B_NAME });
    await row.waitFor();
    await row.click();
    await page.locator('.sidebar-project-row.active').filter({ hasText: PROJECT_B_NAME }).waitFor();

    // Direct session started in B.
    await page.getByText(DIRECT_TITLE).first().click();
    await sendMessage(page, '単一モデルで続きを送る');
    await waitFor('direct turn reaches /api/session/run', async () => runBodies.length >= 1);
    assertRepoScoped(runBodies[0], repoB, 'direct session');

    // Session that was started with the Orchestrator, then continued with a single model.
    await page.getByText(ORCH_TITLE).first().click();
    await sendMessage(page, 'Orchestrator のあとに単一モデルで送る');
    await waitFor('orchestrator-origin turn is sent', async () => runBodies.length + orchestratorBodies.length >= 2);
    for (const body of runBodies) assertRepoScoped(body, repoB, 'orchestrator-origin session');
    assert.ok(
      !runBodies.some((body) => body.target_repo_path && fs.realpathSync(body.target_repo_path) === qa.repo),
      'never sends project A repo ' + qa.repo
    );
    console.log('project switch direct-turn verification passed (' + runBodies.length + ' /api/session/run, ' + orchestratorBodies.length + ' /api/orchestrator)');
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
