#!/usr/bin/env node
// E2E: "baseへマージ" on a session whose worktree was reclaimed cleans up as it does for a live
// worktree, deleting the branch and the record of where the worktree was, and a clean-up that fails
// is reported in the toast instead of being announced as done.
// An Epic item sends its worktree path to /api/worktree/remove; a quick session merged while an Epic
// exists sends only its branch. Both are covered.
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-reclaimed-worktree-merge-ui.cjs   (set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots)
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const ITEM = 'session-reclaimed-item';
const ITEM_LOCKED = 'session-reclaimed-locked';
const QUICK = 'quick-reclaimed-merge';
const SESSIONS = [ITEM, ITEM_LOCKED, QUICK];
const branchOf = (name) => 'chiasma/' + name;
const fileOf = (name) => name + '.txt';
const titleOf = (name) => 'QA ' + name;

function git(cwd, ...args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}

function branchExists(repo, name) {
  try {
    git(repo, 'show-ref', '--verify', '--quiet', 'refs/heads/' + branchOf(name));
    return true;
  } catch {
    return false;
  }
}

function reclaimRecords(repo) {
  try {
    return git(repo, 'config', '--get-regexp', '^branch\\..*\\.chiasmareclaimedworktree$');
  } catch {
    return '';
  }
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

/** A repository with a local bare origin and, per session, a worktree whose pushed branch adds one file. */
function prepareRepo(qa) {
  const repo = qa.repo;
  const config = { 'user.name': 'Chiasma QA', 'user.email': 'qa@example.invalid', 'commit.gpgsign': 'false', 'core.hooksPath': '/dev/null' };
  for (const [key, value] of Object.entries(config)) git(repo, 'config', key, value);
  fs.writeFileSync(path.join(repo, 'README.md'), 'main\n');
  git(repo, 'add', 'README.md');
  git(repo, 'commit', '-qm', 'Main file');
  const origin = path.join(qa.root, 'origin.git');
  git(qa.root, 'init', '-q', '--bare', '-b', 'main', origin);
  git(repo, 'remote', 'add', 'origin', origin);
  git(repo, 'push', '-q', '-u', 'origin', 'main');

  const paths = {};
  for (const name of SESSIONS) {
    const wt = path.join(repo, '.worktrees', name);
    git(repo, 'worktree', 'add', '-q', '-b', branchOf(name), wt, 'main');
    fs.writeFileSync(path.join(wt, fileOf(name)), 'work of ' + name + '\n');
    git(wt, 'add', '.');
    git(wt, 'commit', '-qm', 'Work of ' + name);
    git(wt, 'push', '-q', '-u', 'origin', branchOf(name));
    paths[name] = wt;
  }
  return paths;
}

function seedState(paths) {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  const item = (name) => ({
    id: name, prOrIssueCode: '', title: titleOf(name), repo: 'repo', stage: 'in_review', stateSummary: '', nextActionText: '',
    health: 'healthy', worktreeBranch: branchOf(name), worktreePath: paths[name], additions: 0, deletions: 0,
    assignedAgent: 'claude_code', updatedAtRank: now - 60_000, pulseDigest, sessionLogs: [],
  });
  return {
    epics: [{
      id: 'qa-epic', name: 'QA Epic', stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: now, createdAtRank: now,
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [], items: [item(ITEM), item(ITEM_LOCKED)],
    }],
    quickSessions: [{
      id: QUICK, title: titleOf(QUICK), agent: 'claude_code', status: 'done',
      worktreeBranch: branchOf(QUICK), worktreePath: paths[QUICK], createdAtRank: now - 60_000, updatedAtRank: now - 60_000,
      pulseDigest,
    }],
    compressedCapsules: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: 'qa-epic', selectedQuickId: null, selectedSubItemId: ITEM, centerMode: 'focus_card', executionConfigVersion: now },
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

async function waitFor(check, what, timeoutMs) {
  const started = Date.now();
  let last;
  while (Date.now() - started < timeoutMs) {
    last = await check();
    if (last) return last;
    await delay(250);
  }
  throw new Error('Timed out waiting for ' + what);
}

async function openChangesPanel(page) {
  const panel = page.locator('.codex-changes-panel');
  if (!(await panel.isVisible())) {
    await page.locator('[title="変更・Diffパネルを開く"]').first().click();
  }
  await panel.waitFor({ timeout: 15_000 });
  return panel;
}

/** Clicks "baseへマージ" in the Changes tab, verifies confirmation flow, and returns the merge toast. */
async function mergeFromChangesTab(page, name, options = {}) {
  const panel = await openChangesPanel(page);
  await waitFor(async () => (await panel.innerText()).includes(fileOf(name)), 'the Changes tab to list ' + fileOf(name), 20_000);
  await panel.locator('button.codex-changes-notice-btn', { hasText: 'baseへマージ' }).click();
  const confirmBar = panel.locator('[data-testid="changes-action-confirm"]');
  await confirmBar.waitFor({ timeout: 10_000 });
  if (options.testCancelFirst) {
    await panel.locator('[data-testid="changes-confirm-cancel"]').click();
    await confirmBar.waitFor({ state: 'hidden', timeout: 5_000 });
    await panel.locator('button.codex-changes-notice-btn', { hasText: 'baseへマージ' }).click();
    await confirmBar.waitFor({ timeout: 10_000 });
  }
  await panel.locator('[data-testid="changes-confirm-execute"]').click();
  const toast = page.locator('.toast-bar');
  return waitFor(async () => {
    const text = (await toast.isVisible()) ? await toast.innerText() : '';
    return text.includes(branchOf(name)) && text.includes('マージしました') ? text : null;
  }, 'the merge toast of ' + branchOf(name), 20_000);
}

async function screenshot(page, label) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, 'reclaimed-merge-' + label + '.png') });
}

async function assertCleanedUp(qa, name, toast) {
  assert.ok(toast.includes('クリーンアップ済') && !toast.includes('失敗'), 'toast: ' + toast);
  await waitFor(async () => !branchExists(qa.repo, name), 'branch ' + branchOf(name) + ' to be deleted after: ' + toast, 5_000);
  assert.ok(!reclaimRecords(qa.repo).includes(branchOf(name)), 'record removed:\n' + reclaimRecords(qa.repo));
  assert.ok(fs.existsSync(path.join(qa.repo, fileOf(name))), fileOf(name) + ' merged into main');
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-reclaimed-merge-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    const paths = prepareRepo(qa);
    const reclaimed = await bridgePost(qa, '/api/worktree/reclaim', {
      targets: SESSIONS.map((name) => ({ session_id: name, worktree_path: paths[name] })),
    });
    assert.deepEqual(reclaimed.results?.map((r) => r.outcome), SESSIONS.map(() => 'reclaimed'), JSON.stringify(reclaimed));
    // Another git process holds the lock of this branch, so the clean-up cannot delete it.
    const refLock = path.join(qa.repo, '.git', 'refs', 'heads', branchOf(ITEM_LOCKED) + '.lock');
    fs.writeFileSync(refLock, '');
    fs.writeFileSync(qa.stateFile, JSON.stringify(seedState(paths)));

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

    const merged = await mergeFromChangesTab(page, ITEM, { testCancelFirst: true });
    await screenshot(page, 'epic-item');
    await assertCleanedUp(qa, ITEM, merged);
    console.log('PASS: merging a reclaimed Epic item deletes its branch and record');

    await page.locator('.sub-session-item', { hasText: titleOf(ITEM_LOCKED) }).locator('.session-item-trigger').click();
    const failed = await mergeFromChangesTab(page, ITEM_LOCKED);
    await screenshot(page, 'cleanup-failed');
    assert.ok(failed.startsWith('⚠') && failed.includes('自動クリーンアップに失敗しました'), 'toast: ' + failed);
    assert.ok(branchExists(qa.repo, ITEM_LOCKED), 'branch kept');
    assert.ok(reclaimRecords(qa.repo).includes(branchOf(ITEM_LOCKED)), 'record kept for a later clean-up');
    fs.rmSync(refLock);
    console.log('PASS: a clean-up that fails is shown in the toast: ' + failed);

    await page.locator('.session-item-btn', { hasText: titleOf(QUICK) }).locator('.session-item-trigger').click();
    const mergedQuick = await mergeFromChangesTab(page, QUICK);
    await screenshot(page, 'quick-session');
    await assertCleanedUp(qa, QUICK, mergedQuick);
    console.log('PASS: merging a reclaimed quick session deletes its branch and record');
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
