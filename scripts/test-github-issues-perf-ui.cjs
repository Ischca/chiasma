#!/usr/bin/env node
// E2E regression & visual verification for Issue/PR view caching and responsiveness:
//   1. Switching Open -> Closed (delayed) -> Open keeps Open list/selection intact after Closed finishes.
//   2. Updating a detail item only forces refresh for that number once; selecting another number and returning uses cache.
//   3. Verifies Issues / Pull Requests list, detail, tab switch, label/author filters, and manual list refresh.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const FAKE_GH = String.raw`#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const dir = __dirname;
const args = process.argv.slice(2);
const joined = args.join(' ');
fs.appendFileSync(path.join(dir, 'gh-calls.log'), joined + '\n');

const out = (value) => {
  process.stdout.write(typeof value === 'string' ? value : JSON.stringify(value));
  process.exit(0);
};

const issues = [
  {
    number: 101,
    title: 'Issue 101 Open Primary',
    body: 'Body of issue 101',
    state: 'OPEN',
    stateReason: '',
    url: 'https://github.com/acme/app/issues/101',
    author: { login: 'alice' },
    assignees: [{ login: 'alice' }],
    labels: [{ name: 'bug', color: 'd73a4a' }],
    milestone: null,
    projectItems: [],
    comments: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
  },
  {
    number: 102,
    title: 'Issue 102 Open Secondary',
    body: 'Body of issue 102',
    state: 'OPEN',
    stateReason: '',
    url: 'https://github.com/acme/app/issues/102',
    author: { login: 'bob' },
    assignees: [],
    labels: [{ name: 'perf', color: '0e8a16' }],
    milestone: null,
    projectItems: [],
    comments: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
  },
  {
    number: 201,
    title: 'Issue 201 Closed Delayed',
    body: 'Body of issue 201',
    state: 'CLOSED',
    stateReason: 'COMPLETED',
    url: 'https://github.com/acme/app/issues/201',
    author: { login: 'alice' },
    assignees: [],
    labels: [{ name: 'bug', color: 'd73a4a' }],
    milestone: null,
    projectItems: [],
    comments: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
  },
];

const prs = [
  {
    number: 301,
    title: 'PR 301 Open Primary',
    body: 'Body of PR 301',
    state: 'OPEN',
    url: 'https://github.com/acme/app/pull/301',
    headRefName: 'feat/pr-301',
    baseRefName: 'main',
    author: { login: 'alice' },
    assignees: [{ login: 'alice' }],
    labels: [{ name: 'perf', color: '0e8a16' }],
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
    files: [{ path: 'src/app.ts', additions: 10, deletions: 2 }],
    commits: [{ oid: 'abc1234', messageHeadline: 'perf commit', author: { login: 'alice' }, committedDate: '2026-12-02T00:00:00Z' }],
    closingIssuesReferences: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
    mergedAt: null,
    additions: 10,
    deletions: 2,
  },
  {
    number: 302,
    title: 'PR 302 Open Secondary',
    body: 'Body of PR 302',
    state: 'OPEN',
    url: 'https://github.com/acme/app/pull/302',
    headRefName: 'feat/pr-302',
    baseRefName: 'main',
    author: { login: 'bob' },
    assignees: [],
    labels: [{ name: 'bug', color: 'd73a4a' }],
    isDraft: false,
    isCrossRepository: false,
    reviewDecision: '',
    reviewRequests: [],
    milestone: null,
    projectItems: [],
    mergeable: 'MERGEABLE',
    statusCheckRollup: [],
    comments: [],
    reviews: [],
    files: [],
    commits: [],
    closingIssuesReferences: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
    mergedAt: null,
    additions: 5,
    deletions: 1,
  },
  {
    number: 401,
    title: 'PR 401 Merged Delayed',
    body: 'Body of PR 401',
    state: 'MERGED',
    url: 'https://github.com/acme/app/pull/401',
    headRefName: 'feat/pr-401',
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
    mergeable: 'UNKNOWN',
    statusCheckRollup: [],
    comments: [],
    reviews: [],
    files: [],
    commits: [],
    closingIssuesReferences: [],
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-02T00:00:00Z',
    mergedAt: '2026-12-03T00:00:00Z',
    additions: 3,
    deletions: 0,
  },
];

function respond() {
  if (args[0] === '--version') out('gh version 9.9.9 (fixture)\n');
  if (args[0] === 'auth') out('');
  if (args[0] === 'issue' && args[1] === 'list') {
    const state = (args.includes('--state') ? args[args.indexOf('--state') + 1] : 'open').toUpperCase();
    const label = args.includes('--label') ? args[args.indexOf('--label') + 1] : '';
    const filtered = issues.filter((i) => {
      if (state !== 'ALL' && i.state !== state) return false;
      if (label && !i.labels.some((l) => l.name === label)) return false;
      return true;
    });
    out(filtered);
  }
  if (args[0] === 'issue' && args[1] === 'view') {
    const num = Number(args[2]);
    const found = issues.find((i) => i.number === num);
    out(found || issues[0]);
  }
  if (args[0] === 'issue' && args[1] === 'comment') {
    out('');
  }
  if (args[0] === 'pr' && args[1] === 'list') {
    const state = (args.includes('--state') ? args[args.indexOf('--state') + 1] : 'open').toUpperCase();
    const label = args.includes('--label') ? args[args.indexOf('--label') + 1] : '';
    const author = args.includes('--author') ? args[args.indexOf('--author') + 1] : '';
    const filtered = prs.filter((p) => {
      if (state !== 'ALL' && p.state !== state) return false;
      if (label && !p.labels.some((l) => l.name === label)) return false;
      if (author && p.author.login !== author) return false;
      return true;
    });
    out(filtered);
  }
  if (args[0] === 'pr' && args[1] === 'view') {
    const num = Number(args[2]);
    const found = prs.find((p) => p.number === num);
    out(found || prs[0]);
  }
  if (args[0] === 'pr' && args[1] === 'comment') {
    out('');
  }
  if (args[0] === 'api' && /^user\b/.test(args[1] || '')) out({ login: 'alice' });
  if (args[0] === 'label') out([{ name: 'bug', color: 'd73a4a', description: '' }, { name: 'perf', color: '0e8a16', description: '' }]);
  if (args[0] === 'api' && /milestones|assignees/.test(args[1] || '')) out([]);
  if (args[0] === 'project') out({ projects: [] });
  out('[]');
}

const isDelayedClosedIssues = args[0] === 'issue' && args[1] === 'list' && args.includes('closed');
const isDelayedMergedPrs = args[0] === 'pr' && args[1] === 'list' && args.includes('merged');
if (isDelayedClosedIssues || isDelayedMergedPrs) {
  setTimeout(respond, 750);
} else {
  respond();
}
`;

function prepareFakeClis(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin, { recursive: true });
  const write = (name, script) => fs.writeFileSync(path.join(bin, name), script, { mode: 0o755 });
  write('claude', '#!/bin/sh\nif [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fixture)"; fi\nexit 0\n');
  write('codex', '#!/bin/sh\nif [ "$1" = "--version" ]; then echo "codex-cli 999.0.0"; fi\nexit 0\n');
  write('agy', '#!/bin/sh\nexit 0\n');
  write('gh', FAKE_GH);
  return bin;
}

function provider(id, display_name) {
  return { id, display_name, available: true, logged_in: true, auth_method: 'oauth', usage_summary: 'ログイン済み (fixture)', login_command_hint: id };
}

function countGhCalls(logPath, pattern) {
  if (!fs.existsSync(logPath)) return 0;
  return fs.readFileSync(logPath, 'utf8').split(/\r?\n/).filter((l) => pattern.test(l)).length;
}

async function snap(page, name) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) {
    fs.mkdirSync(dir, { recursive: true });
    await page.screenshot({ path: path.join(dir, name), fullPage: false });
  }
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-gh-perf-'));
  const bin = prepareFakeClis(cliRoot);
  const logPath = path.join(bin, 'gh-calls.log');
  let qa;
  let browser;
  let page;
  try {
    qa = await startIsolatedBridge({
      mockBinDir: bin,
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'),
        provider('codex', 'OpenAI Codex'),
        provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));

    await page.goto(qa.base);
    await page.getByRole('button', { name: 'Issues / PRs' }).first().click({ timeout: 20_000 });
    await page.getByText('Issue 101 Open Primary').first().waitFor({ timeout: 20_000 });
    await page.getByText('Body of issue 101').first().waitFor({ timeout: 15_000 });
    await snap(page, '01-issues-open.png');

    // Regression 1 (Issues): Open -> Closed (delayed 750ms) -> Open must not be overwritten by delayed Closed
    await page.locator('.filter-pill-btn', { hasText: /^Closed/ }).click();
    await page.waitForTimeout(80);
    await page.locator('.filter-pill-btn', { hasText: /^Open/ }).click();
    await page.getByText('Issue 101 Open Primary').first().waitFor({ timeout: 5_000 });
    await page.waitForTimeout(1000);
    assert.equal(await page.getByText('Issue 201 Closed Delayed').count(), 0, 'delayed Closed response must not overwrite Open list');
    assert.equal(await page.getByText('Issue 101 Open Primary').count() >= 1, true, 'Open issue remains visible');
    assert.equal(await page.getByTestId('gh-issues-list-loading').count(), 0, 'list loading indicator must not remain');
    console.log('PASS: Issues Open -> Closed (delayed) -> Open preserves Open list');

    // Regression 2 (Issues): Refresh detail (#101 via comment), switch to #102, return to #101 -> uses cache
    await page.getByRole('button', { name: 'コメント', exact: true }).click();
    await page.getByPlaceholder('コメントを入力 (Markdown)').fill('test comment');
    await page.getByRole('button', { name: 'コメントを送信' }).click();
    await page.waitForTimeout(400);
    const issue101CallsAfterRefresh = countGhCalls(logPath, /^issue view 101\b/);
    await page.locator('.gh-issue-list-row', { hasText: 'Issue 102 Open Secondary' }).click();
    await page.getByText('Body of issue 102').first().waitFor({ timeout: 10_000 });
    await page.locator('.gh-issue-list-row', { hasText: 'Issue 101 Open Primary' }).click();
    await page.getByText('Body of issue 101').first().waitFor({ timeout: 10_000 });
    await page.waitForTimeout(200);
    assert.equal(
      countGhCalls(logPath, /^issue view 101\b/),
      issue101CallsAfterRefresh,
      'returning to #101 after refreshing #101 and visiting #102 must hit detail cache'
    );
    console.log('PASS: Issue detail refresh applies once and subsequent selection uses cache');

    // Filter + manual list refresh
    const labelInput = page.getByPlaceholder('ラベルで絞り込み (例: bug)');
    await labelInput.fill('perf');
    await page.locator('.gh-issue-list-row', { hasText: 'Issue 101 Open Primary' }).waitFor({ state: 'detached', timeout: 10_000 });
    await page.getByText('Issue 102 Open Secondary').first().waitFor({ timeout: 10_000 });
    await labelInput.fill('');
    await page.locator('.gh-issue-list-row', { hasText: 'Issue 101 Open Primary' }).waitFor({ timeout: 10_000 });
    await page.locator('button[title="Issue 一覧を再取得"]').click();
    await page.waitForTimeout(300);

    // Switch to Pull Requests tab
    await page.getByRole('button', { name: /Pull Requests/ }).first().click();
    await page.getByText('PR 301 Open Primary').first().waitFor({ timeout: 15_000 });
    await page.getByText('Body of PR 301').first().waitFor({ timeout: 10_000 });
    await snap(page, '02-prs-open.png');

    // Regression 1 (PRs): Open -> Merged (delayed 750ms) -> Open
    await page.locator('.filter-pill-btn', { hasText: /^Merged$/ }).click();
    await page.waitForTimeout(80);
    await page.locator('.filter-pill-btn', { hasText: /^Open$/ }).last().click();
    await page.getByText('PR 301 Open Primary').first().waitFor({ timeout: 5_000 });
    await page.waitForTimeout(1000);
    assert.equal(await page.getByText('PR 401 Merged Delayed').count(), 0, 'delayed Merged response must not overwrite Open PR list');
    console.log('PASS: PRs Open -> Merged (delayed) -> Open preserves Open list');

    // Regression 2 (PRs): Refresh #301 via comment, switch to #302, return to #301 -> uses cache
    await page.getByRole('button', { name: 'コメント', exact: true }).click();
    await page.getByPlaceholder('コメントを入力 (Markdown)').fill('pr test comment');
    await page.getByRole('button', { name: 'コメントを送信' }).click();
    await page.waitForTimeout(400);
    const pr301CallsAfterRefresh = countGhCalls(logPath, /^pr view 301\b/);
    await page.locator('.gh-issue-list-row', { hasText: 'PR 302 Open Secondary' }).click();
    await page.getByText('Body of PR 302').first().waitFor({ timeout: 10_000 });
    await page.locator('.gh-issue-list-row', { hasText: 'PR 301 Open Primary' }).click();
    await page.getByText('Body of PR 301').first().waitFor({ timeout: 10_000 });
    await page.waitForTimeout(200);
    assert.equal(
      countGhCalls(logPath, /^pr view 301\b/),
      pr301CallsAfterRefresh,
      'returning to PR #301 after refreshing #301 and visiting #302 must hit detail cache'
    );
    console.log('PASS: PR detail refresh applies once and subsequent selection uses cache');

    // Author filter & manual PR list refresh
    const authorInput = page.getByPlaceholder('作成者で絞り込み (例: Ischca)');
    await authorInput.fill('bob');
    await page.locator('.gh-issue-list-row', { hasText: 'PR 301 Open Primary' }).waitFor({ state: 'detached', timeout: 10_000 });
    await page.getByText('PR 302 Open Secondary').first().waitFor({ timeout: 10_000 });
    await authorInput.fill('');
    await page.locator('.gh-issue-list-row', { hasText: 'PR 301 Open Primary' }).waitFor({ timeout: 10_000 });
    await page.locator('button[title="PR 一覧を再取得"]').click();
    await page.waitForTimeout(300);

    // Switch back to Issues tab and verify preserved state
    await page.getByRole('button', { name: /Issues/ }).nth(1).click();
    await page.locator('.gh-issue-list-row', { hasText: 'Issue 101 Open Primary' }).waitFor({ timeout: 5_000 });
    await snap(page, '03-issues-tab-preserved.png');
    console.log('PASS: Switching back to Issues tab preserves list and selection');
  } catch (error) {
    if (page) await snap(page, 'failure.png').catch(() => {});
    if (qa) console.error('bridge log: ' + qa.bridgeLog + '\ngh calls: ' + logPath);
    throw error;
  } finally {
    await browser?.close();
    await qa?.stop();
    if (!process.env.CHIASMA_TEST_KEEP) fs.rmSync(cliRoot, { recursive: true, force: true });
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
