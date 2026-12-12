#!/usr/bin/env node
// E2E: with the app open, the background sweep removes the worktrees of finished, merged, archived and long-idle
// sessions, and keeps those with uncommitted or unpushed work, those of sessions still in use and those with an
// open PR. Every branch survives, and resuming a reclaimed session checks its branch out again at the same path.
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-worktree-reclaim-ui.cjs   (about 40s: the first sweep runs 30s after the state loads)
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const DAY_MS = 24 * 60 * 60 * 1000;

/** Worktree fixtures: whether the sweep should free the directory, and what the bridge answers. */
const WORKTREES = {
  'quick-active': { outcome: null },
  'quick-done': { outcome: 'reclaimed', buildOutput: true },
  'quick-pr-merged': { outcome: 'reclaimed' },
  'quick-dirty': { outcome: 'kept_uncommitted', dirty: true },
  'quick-unpushed': { outcome: 'kept_unpushed', unpushed: true },
  'session-epic-active': { outcome: null },
  'session-epic-done': { outcome: 'reclaimed' },
  'session-epic-idle': { outcome: 'reclaimed' },
  'session-epic-idle-open-pr': { outcome: null },
  'session-archived': { outcome: 'reclaimed' },
};

const branchOf = (name) => 'chiasma/' + name;

async function waitFor(label, check, timeoutMs) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (await check()) return;
    await delay(250);
  }
  throw new Error('Timed out waiting for ' + label);
}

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
  // Keeps the linked-PR watcher off the network: the merged PR below exists only in the fixture.
  write('gh', 'echo "gh fixture: offline" >&2\nexit 1');
  return bin;
}

function provider(id, display_name) {
  return { id, display_name, available: true, logged_in: true, auth_method: 'oauth', usage_summary: 'ログイン済み (fixture)', login_command_hint: id };
}

/** A repository with a local bare origin; each session worktree commits one file on its own branch. */
function prepareWorktrees(qa) {
  const repo = qa.repo;
  const config = { 'user.name': 'Chiasma QA', 'user.email': 'qa@example.invalid', 'commit.gpgsign': 'false', 'core.hooksPath': '/dev/null' };
  for (const [key, value] of Object.entries(config)) git(repo, 'config', key, value);
  fs.writeFileSync(path.join(repo, '.gitignore'), 'target/\n');
  git(repo, 'add', '.gitignore');
  git(repo, 'commit', '-qm', 'Ignore build output');
  const origin = path.join(qa.root, 'origin.git');
  git(qa.root, 'init', '-q', '--bare', '-b', 'main', origin);
  git(repo, 'remote', 'add', 'origin', origin);
  git(repo, 'push', '-q', '-u', 'origin', 'main');

  const paths = {};
  for (const [name, fixture] of Object.entries(WORKTREES)) {
    const wt = path.join(repo, '.worktrees', name);
    git(repo, 'worktree', 'add', '-q', '-b', branchOf(name), wt, 'main');
    fs.writeFileSync(path.join(wt, name + '.txt'), 'work of ' + name + '\n');
    git(wt, 'add', '.');
    git(wt, 'commit', '-qm', 'Work of ' + name);
    if (!fixture.unpushed) git(wt, 'push', '-q', '-u', 'origin', branchOf(name));
    if (fixture.dirty) fs.appendFileSync(path.join(wt, name + '.txt'), 'not committed yet\n');
    if (fixture.buildOutput) {
      fs.mkdirSync(path.join(wt, 'target', 'debug'), { recursive: true });
      fs.writeFileSync(path.join(wt, 'target', 'debug', 'build-output.bin'), Buffer.alloc(1024 * 1024));
    }
    paths[name] = wt;
  }
  return paths;
}

function seedState(paths) {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  const quick = (name, extra = {}) => ({
    id: name, title: 'QA ' + name, agent: 'claude_code', status: 'idle',
    worktreeBranch: branchOf(name), worktreePath: paths[name],
    createdAtRank: now - 9 * DAY_MS, updatedAtRank: now - 60_000, pulseDigest, ...extra,
  });
  const item = (name, extra = {}) => ({
    id: name, prOrIssueCode: '', title: 'QA ' + name, repo: 'repo', stage: 'in_progress', stateSummary: '', nextActionText: '',
    health: 'healthy', worktreeBranch: branchOf(name), worktreePath: paths[name], additions: 0, deletions: 0,
    assignedAgent: 'claude_code', updatedAtRank: now - 60_000, pulseDigest, sessionLogs: [], ...extra,
  });
  return {
    epics: [{
      id: 'qa-epic', name: 'QA Epic ワークツリー片付け', stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: now, createdAtRank: now,
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [],
      // Epic items: quick sessions idle past `autoArchiveIdleHours` are archived before the sweep looks at them.
      items: [
        item('session-epic-active'),
        item('session-epic-done', { stage: 'done' }),
        item('session-epic-idle', { updatedAtRank: now - 8 * DAY_MS }),
        item('session-epic-idle-open-pr', {
          updatedAtRank: now - 8 * DAY_MS,
          linkedPrs: [{ number: 10, url: 'https://github.com/example/repo/pull/10', state: 'OPEN' }],
        }),
      ],
    }],
    quickSessions: [
      quick('quick-active'),
      quick('quick-done', { status: 'done' }),
      quick('quick-pr-merged', { linkedPrs: [{ number: 9, url: 'https://github.com/example/repo/pull/9', state: 'MERGED' }] }),
      quick('quick-dirty', { status: 'done' }),
      quick('quick-unpushed', { status: 'done' }),
    ],
    compressedCapsules: [{
      sessionId: 'session-archived', kind: 'session', title: 'QA session-archived', agent: 'claude_code',
      worktreeBranch: branchOf('session-archived'), worktreePath: paths['session-archived'],
      compressionReason: '手動アーカイブ', conclusionLines: [], compressedAt: 'たった今',
    }],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { activeEpicId: 'qa-epic', selectedQuickId: null, selectedSubItemId: null, centerMode: 'table', executionConfigVersion: now },
  };
}

function reclaimRecords(repo) {
  try {
    return git(repo, 'config', '--get-regexp', '^branch\\..*\\.chiasmareclaimedworktree$');
  } catch {
    return '';
  }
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

function assertSweep(qa, paths, responses) {
  const results = responses.flatMap((r) => r.results || []);
  const outcomeOf = new Map(results.map((r) => [r.sessionId, r.outcome]));
  const registered = git(qa.repo, 'worktree', 'list', '--porcelain');
  for (const [name, fixture] of Object.entries(WORKTREES)) {
    assert.equal(outcomeOf.get(name) ?? null, fixture.outcome, name + ' outcome: ' + JSON.stringify(results));
    const freed = fixture.outcome === 'reclaimed';
    assert.equal(fs.existsSync(paths[name]), !freed, name + (freed ? ' directory removed' : ' directory kept'));
    assert.equal(registered.includes('worktree ' + paths[name] + '\n'), !freed, name + ' registration');
    assert.ok(git(qa.repo, 'rev-parse', '--verify', 'refs/heads/' + branchOf(name)), name + ' branch kept');
  }
  assert.ok(fs.readFileSync(path.join(paths['quick-dirty'], 'quick-dirty.txt'), 'utf8').includes('not committed yet'), 'uncommitted change intact');
  const records = reclaimRecords(qa.repo);
  for (const [name, fixture] of Object.entries(WORKTREES)) {
    assert.equal(records.includes(branchOf(name) + '.'), fixture.outcome === 'reclaimed', name + ' restore record: ' + records);
  }
}

async function assertResumeRestores(qa, paths) {
  const name = 'quick-done';
  const restored = await bridgePost(qa, '/api/worktree/ensure', { card_id: name, title: 'QA ' + name, worktree_path: paths[name] });
  assert.equal(restored.status, 'ok', JSON.stringify(restored));
  assert.equal(fs.realpathSync(restored.path), paths[name], 'restored at the same path');
  assert.equal(restored.branch, branchOf(name), 'restored on the same branch');
  assert.equal(git(paths[name], 'rev-parse', '--abbrev-ref', 'HEAD'), branchOf(name));
  assert.equal(fs.readFileSync(path.join(paths[name], name + '.txt'), 'utf8'), 'work of ' + name + '\n', 'committed work is back');
  assert.ok(!reclaimRecords(qa.repo).includes(branchOf(name) + '.'), 'restore record consumed');
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-reclaim-clis-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    const paths = prepareWorktrees(qa);
    fs.writeFileSync(qa.stateFile, JSON.stringify(seedState(paths)));

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    // The sweep never reads the response body, so read the bridge's answer here and pass it through.
    const responses = [];
    await page.route('**/api/worktree/reclaim', async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      responses.push(json);
      await route.fulfill({ response, json });
    });
    await page.goto(qa.base);
    await page.locator('.conductor-item').first().waitFor({ timeout: 20_000 });
    const loadedAt = Date.now();

    await waitFor('the first reclaim sweep', () => responses.length > 0, 75_000);
    console.log('PASS: the sweep ran ' + Math.round((Date.now() - loadedAt) / 1000) + 's after the state loaded');
    assertSweep(qa, paths, responses);
    console.log('PASS: done, merged, archived and idle worktrees removed; dirty, unpushed, active and open-PR ones kept; all branches kept');
    await assertResumeRestores(qa, paths);
    console.log('PASS: resuming a reclaimed session restores its branch at the same path');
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
