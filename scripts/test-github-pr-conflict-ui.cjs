#!/usr/bin/env node
// E2E verification for the "コンフリクトを解消する" button in the PR detail merge panel:
//   1. Button is hidden when PR is MERGEABLE, and shown when PR is OPEN + CONFLICTING.
//   2. Clicking the button calls /api/session/pr-watch/fetch-base, enqueues the conflict prompt
//      (with regular-push / no-force-push / no-merge rules when autopilot is off),
//      dispatches it to the linked session, and navigates to that session on click.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const PR_CONFLICT = 42;
const PR_CLEAN = 43;
const HEAD_BRANCH = 'feat/conflict-target';

const FAKE_GH = String.raw`#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const dir = __dirname;
const args = process.argv.slice(2);
const joined = args.join(' ');
fs.appendFileSync(path.join(dir, 'gh-calls.log'), joined + '\n');

const prs = [
  {
    number: ${PR_CONFLICT},
    title: 'PR 42 Conflicting Target',
    body: 'Conflict test PR',
    state: 'OPEN',
    url: 'https://github.com/acme/app/pull/${PR_CONFLICT}',
    headRefName: '${HEAD_BRANCH}',
    baseRefName: 'main',
    author: { login: 'alice' },
    assignees: [],
    labels: [],
    isDraft: false,
    isCrossRepository: false,
    reviewDecision: '',
    reviewRequests: [],
    milestone: null,
    projectItems: [],
    mergeable: 'CONFLICTING',
    statusCheckRollup: [{ name: 'ci', status: 'COMPLETED', conclusion: 'SUCCESS' }],
    comments: [],
    reviews: [],
    files: [{ path: 'README.md', additions: 1, deletions: 1 }],
    commits: [{ oid: 'deadbeef1234', messageHeadline: 'wip', author: { login: 'alice' }, committedDate: '2026-12-20T00:00:00Z' }],
    closingIssuesReferences: [],
    createdAt: '2026-12-20T00:00:00Z',
    updatedAt: '2026-12-20T00:00:00Z',
    mergedAt: null,
    additions: 1,
    deletions: 1,
  },
  {
    number: ${PR_CLEAN},
    title: 'PR 43 Clean Target',
    body: 'Clean PR',
    state: 'OPEN',
    url: 'https://github.com/acme/app/pull/${PR_CLEAN}',
    headRefName: 'feat/clean',
    baseRefName: 'main',
    author: { login: 'alice' },
    assignees: [],
    labels: [],
    isDraft: false,
    isCrossRepository: false,
    reviewDecision: 'APPROVED',
    reviewRequests: [],
    milestone: null,
    projectItems: [],
    mergeable: 'MERGEABLE',
    statusCheckRollup: [{ name: 'ci', status: 'COMPLETED', conclusion: 'SUCCESS' }],
    comments: [],
    reviews: [],
    files: [],
    commits: [],
    closingIssuesReferences: [],
    createdAt: '2026-12-20T00:00:00Z',
    updatedAt: '2026-12-20T00:00:00Z',
    mergedAt: null,
    additions: 1,
    deletions: 0,
  },
];

const out = (value) => {
  process.stdout.write(typeof value === 'string' ? value : JSON.stringify(value));
  process.exit(0);
};

if (args[0] === '--version') out('gh version 9.9.9 (fixture)\n');
if (args[0] === 'auth') out('');
if (args[0] === 'pr' && args[1] === 'list') {
  const wanted = (args.includes('--state') ? args[args.indexOf('--state') + 1] : 'open').toUpperCase();
  out(prs.filter((p) => wanted === 'ALL' || p.state === wanted));
}
if (args[0] === 'pr' && args[1] === 'view') {
  const numArg = args.find((a) => /^\d+$/.test(a));
  const pr = prs.find((p) => String(p.number) === numArg) || prs[0];
  const fields = (args.includes('--json') ? args[args.indexOf('--json') + 1] : '').split(',').filter(Boolean);
  out(fields.length ? Object.fromEntries(fields.map((f) => [f, pr[f] ?? null])) : pr);
}
if (args[0] === 'api' && /^user\b/.test(args[1] || '')) out({ login: 'alice' });
if (args[0] === 'api' || args[0] === 'label' || args[0] === 'project' || args[0] === 'issue') out('[]');
out('');
`;

const FAKE_CLAUDE = String.raw`#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const args = process.argv.slice(2);
if (args[0] === '--version') {
  process.stdout.write('9.9.9 (Claude Code fixture)\n');
  process.exit(0);
}
const stdin = fs.readFileSync(0, 'utf8');
fs.appendFileSync(
  path.join(__dirname, 'claude-calls.log'),
  JSON.stringify({ args, stdin }) + '\n',
);
process.stdout.write(
  JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: 'Mock conflict resolution completed.' }) + '\n',
);
process.exit(0);
`;

function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  const write = (name, script) => fs.writeFileSync(path.join(bin, name), script, { mode: 0o755 });
  write('claude', FAKE_CLAUDE);
  write('codex', '#!/bin/sh\nif [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0\n');
  write('agy', '#!/bin/sh\nexit 0\n');
  write('gh', FAKE_GH);
  return bin;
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

async function readAuthToken(base) {
  const html = await (await fetch(base)).text();
  const match = /__CHIASMA_AUTH_TOKEN__="([^"]+)"/.exec(html);
  assert.ok(match, 'auth token injected into index.html');
  return match[1];
}

function setupOriginAndWorktree(repoPath, root) {
  const originBare = path.join(root, 'origin.git');
  fs.mkdirSync(originBare, { recursive: true });
  const git = (cwd, ...args) =>
    execFileSync(
      'git',
      ['-c', 'core.hooksPath=/dev/null', '-c', 'user.name=QA', '-c', 'user.email=qa@example.invalid', '-c', 'commit.gpgsign=false', ...args],
      { cwd, stdio: 'pipe', env: { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' } },
    );
  git(originBare, 'init', '-q', '--bare', '-b', 'main');
  git(repoPath, 'remote', 'add', 'origin', originBare);
  git(repoPath, 'push', '-q', '-u', 'origin', 'main');

  const wtDir = path.join(repoPath, '.worktrees', 'quick-conflict-1');
  fs.mkdirSync(path.dirname(wtDir), { recursive: true });
  git(repoPath, 'worktree', 'add', '-q', '-b', HEAD_BRANCH, wtDir, 'main');
  return wtDir;
}

async function logProjectsState(base) {
  const token = await readAuthToken(base);
  const res = await fetch(`${base}/api/projects`, { headers: { 'x-chiasma-token': token } });
  console.log('GET /api/projects:', await res.text());
}

function seedWorkspace(stateFile, repoPath, wtDir) {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  const state = {
    epics: [],
    quickSessions: [
      {
        id: 'quick-conflict-1',
        title: 'Conflict Fix Session',
        agent: 'claude_code',
        modelId: 'claude-sonnet-4-6',
        effort: 'medium',
        stage: 'in_progress',
        status: 'idle',
        repoPath,
        worktreePath: wtDir,
        worktreeBranch: HEAD_BRANCH,
        worktreeMode: 'new_branch',
        summary: '',
        pulseDigest,
        updatedAtRank: now,
        linkedPrs: [
          {
            number: PR_CONFLICT,
            url: `https://github.com/acme/app/pull/${PR_CONFLICT}`,
            state: 'OPEN',
            title: 'PR 42 Conflicting Target',
          },
        ],
        sessionLogs: [
          { id: 'u-init', role: 'user', timestamp: '', content: '初期作業' },
          { id: 'a-init', role: 'assistant', timestamp: '', content: '作業完了しました。' },
        ],
      },
    ],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: { selectedQuickId: 'quick-conflict-1', centerMode: 'focus_card' },
  };
  fs.mkdirSync(path.dirname(stateFile), { recursive: true });
  fs.writeFileSync(stateFile, JSON.stringify(state, null, 2));
}

async function snap(page, name) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, name), fullPage: false });
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-pr-conflict-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  let page;

  try {
    qa = await startIsolatedBridge({
      mockBinDir: bin,
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    const wtDir = setupOriginAndWorktree(qa.repo, cliRoot);
    await logProjectsState(qa.base);
    seedWorkspace(qa.stateFile, qa.repo, wtDir);

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    page.on('pageerror', (err) => console.error('PAGEERROR:', err));
    page.on('console', (msg) => {
      if (msg.type() === 'error') console.error('CONSOLE ERROR:', msg.text());
    });

    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) =>
        r.fulfill({
          json: {
            status: 'ok',
            providers: [
              provider('claude_code', 'Anthropic Claude Code'),
              provider('codex', 'OpenAI Codex'),
              provider('antigravity', 'Google Antigravity'),
            ],
          },
        }),
      );
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));

    const runRequests = [];
    page.on('request', (req) => {
      if (req.url().includes('/api/session/run')) {
        runRequests.push(req.postDataJSON());
      }
    });

    await page.goto(qa.base);
    await page.waitForTimeout(1000);
    await snap(page, '00-loaded.png');
    await page.getByRole('button', { name: 'Issues / PRs' }).first().click({ timeout: 20_000 });
    await page.getByRole('button', { name: /Pull Requests/ }).first().click({ timeout: 20_000 });

    // 1) MERGEABLE PR (#43) -> button must NOT be shown
    await page.getByText('PR 43 Clean Target').first().click({ timeout: 20_000 });
    await page.getByRole('button', { name: 'マージ', exact: true }).click({ timeout: 20_000 });
    await page.locator('.gh-pr-merge-box').waitFor({ timeout: 10_000 });
    assert.equal(await page.getByTestId('gh-pr-resolve-conflict-btn').count(), 0, 'hidden for MERGEABLE PR');

    // 2) CONFLICTING PR (#42) -> button MUST be shown next to "コンフリクトあり"
    await page.getByText('PR 42 Conflicting Target').first().click({ timeout: 20_000 });
    await page.getByRole('button', { name: 'マージ', exact: true }).click({ timeout: 20_000 });
    await page.locator('.gh-pr-merge-box').waitFor({ timeout: 10_000 });
    const btn = page.getByTestId('gh-pr-resolve-conflict-btn');
    await btn.waitFor({ timeout: 10_000 });
    await snap(page, 'pr-conflict-button-visible.png');

    // 3) Click "コンフリクトを解消する" -> fetch-base succeeds -> success notice + turn dispatched
    const fetchBasePromise = page.waitForResponse((r) => r.url().includes('/api/session/pr-watch/fetch-base'));
    await btn.click();
    const fetchBaseRes = await fetchBasePromise;
    assert.equal(fetchBaseRes.status(), 200);
    const fetchBaseJson = await fetchBaseRes.json();
    assert.equal(fetchBaseJson.status, 'ok', 'fetch-base succeeded');

    const successBanner = page.getByTestId('gh-pr-conflict-success');
    await successBanner.waitFor({ timeout: 10_000 });
    assert.match(await successBanner.innerText(), /Conflict Fix Session/);
    await snap(page, 'pr-conflict-sent-success.png');

    // 4) Navigate to the session and verify the prompt reached the session
    await page.getByTestId('gh-pr-conflict-navigate-btn').click();
    await page.getByText(/PR #42.*と競合しています/).first().waitFor({ timeout: 15_000 });

    const deadline = Date.now() + 15_000;
    while (runRequests.length === 0 && Date.now() < deadline) {
      await delay(150);
    }
    assert.ok(runRequests.length >= 1, 'expected /api/session/run to be dispatched for conflict fix');
    const dispatchedPrompt = String(runRequests[0]?.prompt || '');
    assert.match(dispatchedPrompt, /git merge origin\/main/);
    assert.match(dispatchedPrompt, /通常の git push/);
    assert.match(dispatchedPrompt, /PR のマージは禁止/);
    await snap(page, 'pr-conflict-session-view.png');

    console.log('ALL PR CONFLICT UI CHECKS PASSED');
  } finally {
    if (browser) await browser.close();
    if (qa && !process.env.CHIASMA_TEST_KEEP) await qa.stop();
    if (!process.env.CHIASMA_TEST_KEEP) fs.rmSync(cliRoot, { recursive: true, force: true });
  }
}

verify().catch((err) => {
  console.error(err);
  process.exit(1);
});
