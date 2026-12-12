#!/usr/bin/env node
// E2E: once a finished session's worktree is reclaimed, its Changes tab still shows the changes of
// its branch and never the main checkout's, and the bridge refuses to discard files there instead
// of discarding them in the main checkout.
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-reclaimed-worktree-changes-ui.cjs   (set CHIASMA_TEST_SCREENSHOT to keep a screenshot)
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const SESSION = 'quick-reclaimed';
const BRANCH = 'chiasma/' + SESSION;
const SESSION_FILE = 'session-change.txt';
const MAIN_TRACKED = 'main-tracked.txt';
const MAIN_UNTRACKED = 'main-wip.txt';

function git(cwd, ...args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}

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

/** A repository with a local bare origin and a session worktree whose pushed branch adds `SESSION_FILE`. */
function prepareRepo(qa) {
  const repo = qa.repo;
  const config = { 'user.name': 'Chiasma QA', 'user.email': 'qa@example.invalid', 'commit.gpgsign': 'false', 'core.hooksPath': '/dev/null' };
  for (const [key, value] of Object.entries(config)) git(repo, 'config', key, value);
  fs.writeFileSync(path.join(repo, MAIN_TRACKED), 'main\n');
  git(repo, 'add', MAIN_TRACKED);
  git(repo, 'commit', '-qm', 'Main file');
  const origin = path.join(qa.root, 'origin.git');
  git(qa.root, 'init', '-q', '--bare', '-b', 'main', origin);
  git(repo, 'remote', 'add', 'origin', origin);
  git(repo, 'push', '-q', '-u', 'origin', 'main');

  const wt = path.join(repo, '.worktrees', SESSION);
  git(repo, 'worktree', 'add', '-q', '-b', BRANCH, wt, 'main');
  fs.writeFileSync(path.join(wt, SESSION_FILE), 'work of the session\n');
  git(wt, 'add', '.');
  git(wt, 'commit', '-qm', 'Session work');
  git(wt, 'push', '-q', '-u', 'origin', BRANCH);
  return wt;
}

function seedState(wt) {
  const now = Date.now();
  return {
    epics: [{
      id: 'qa-epic', name: 'QA Epic', stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: now, createdAtRank: now,
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [], items: [],
    }],
    quickSessions: [{
      id: SESSION, title: 'QA 片付け済みのセッション', agent: 'claude_code', status: 'done',
      worktreeBranch: BRANCH, worktreePath: wt, createdAtRank: now - 60_000, updatedAtRank: now - 60_000,
      pulseDigest: { conclusionLines: [], blockerReason: '', options: [] },
    }],
    compressedCapsules: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: 'qa-epic', selectedQuickId: SESSION, selectedSubItemId: null, centerMode: 'table', executionConfigVersion: now },
  };
}

async function bridgePost(qa, route, body) {
  const html = await (await fetch(qa.base)).text();
  const token = (html.match(/window\.__CHIASMA_AUTH_TOKEN__\s*=\s*"([^"]+)"/) || [])[1];
  const res = await fetch(qa.base + route, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...(token ? { 'X-Chiasma-Token': token } : {}) },
    body: JSON.stringify(body),
  });
  return res.json();
}

async function openChangesPanel(page) {
  const panel = page.locator('.codex-changes-panel');
  if (!(await panel.isVisible())) {
    await page.locator('[title="変更・Diffパネルを開く"]').first().click();
  }
  await panel.waitFor({ timeout: 15_000 });
  return panel;
}

/** Waits until the panel lists `file`, and returns its text (or the text it had when time ran out). */
async function waitForPanelText(panel, file, timeoutMs) {
  const started = Date.now();
  let text = '';
  while (Date.now() - started < timeoutMs) {
    text = await panel.innerText();
    if (text.includes(file)) return text;
    await delay(250);
  }
  throw new Error('Changes tab never listed ' + file + '. It showed:\n' + text);
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-reclaimed-changes-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    const wt = prepareRepo(qa);
    const reclaimed = await bridgePost(qa, '/api/worktree/reclaim', { targets: [{ session_id: SESSION, worktree_path: wt }] });
    assert.equal(reclaimed.results?.[0]?.outcome, 'reclaimed', JSON.stringify(reclaimed));
    assert.ok(!fs.existsSync(wt), 'worktree directory removed');
    // Work in the main checkout that the session's Changes tab must neither show nor offer to discard.
    fs.appendFileSync(path.join(qa.repo, MAIN_TRACKED), 'main checkout edit\n');
    fs.writeFileSync(path.join(qa.repo, MAIN_UNTRACKED), 'wip\n');
    fs.writeFileSync(qa.stateFile, JSON.stringify(seedState(wt)));

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    await page.goto(qa.base);
    await page.locator('.conductor-item').first().waitFor({ timeout: 20_000 });

    const panel = await openChangesPanel(page);
    const text = await waitForPanelText(panel, SESSION_FILE, 20_000);
    assert.ok(!text.includes(MAIN_TRACKED), 'main checkout edit not shown:\n' + text);
    assert.ok(!text.includes(MAIN_UNTRACKED), 'main checkout untracked file not shown:\n' + text);
    if (process.env.CHIASMA_TEST_SCREENSHOT) await panel.screenshot({ path: process.env.CHIASMA_TEST_SCREENSHOT });
    console.log('PASS: the Changes tab of the reclaimed session shows its branch, not the main checkout');

    const refused = await bridgePost(qa, '/api/worktree/discard-file', { worktree_path: wt, branch: BRANCH, file_path: MAIN_TRACKED });
    assert.equal(refused.status, 'error', JSON.stringify(refused));
    assert.equal(fs.readFileSync(path.join(qa.repo, MAIN_TRACKED), 'utf8'), 'main\nmain checkout edit\n', 'main checkout edit kept');
    assert.ok(fs.existsSync(path.join(qa.repo, MAIN_UNTRACKED)), 'main checkout untracked file kept');
    console.log('PASS: discarding a file of the reclaimed worktree is refused and the main checkout is untouched');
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
