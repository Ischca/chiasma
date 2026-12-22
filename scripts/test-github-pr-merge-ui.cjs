#!/usr/bin/env node
// E2E: when `gh api` answers the merge with `unexpected end of JSON input` (GitHub sent an error status
// with an empty body), the GitHub PR screen must
//   1. treat the PR as merged when GitHub actually merged it, without showing the raw gh message, and
//   2. otherwise show a human-readable cause and next step, with gh's raw output folded away.
// A fake `gh` on PATH plays GitHub, so no real gh CLI or network is used.
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-github-pr-merge-ui.cjs   (set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const PR = 42;
const BRANCH = 'feat/merge-target';

/** Fake gh: PR list/detail come from `pr-state`, the merge call fails like gh does on an empty error body. */
const FAKE_GH = String.raw`#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const dir = __dirname;
const args = process.argv.slice(2);
const joined = args.join(' ');
fs.appendFileSync(path.join(dir, 'gh-calls.log'), joined + '\n');
const read = (name, fallback) => { try { return fs.readFileSync(path.join(dir, name), 'utf8').trim(); } catch { return fallback; } };
const state = read('pr-state', 'OPEN');
const scenario = read('scenario', 'landed');
const pr = {
  number: ${PR}, title: 'Fix merge flow', body: 'body', state, url: 'https://github.com/acme/app/pull/${PR}',
  headRefName: '${BRANCH}', baseRefName: 'main', author: { login: 'alice' }, assignees: [], labels: [],
  isDraft: false, isCrossRepository: false, reviewDecision: 'APPROVED', reviewRequests: [], milestone: null,
  projectItems: [], mergeable: state === 'OPEN' ? 'MERGEABLE' : 'UNKNOWN',
  statusCheckRollup: [{ name: 'ci', status: 'COMPLETED', conclusion: 'SUCCESS' }],
  comments: [], reviews: [], files: [], commits: [], closingIssuesReferences: [],
  createdAt: '2026-12-01T00:00:00Z', updatedAt: '2026-12-02T00:00:00Z',
  mergedAt: state === 'MERGED' ? '2026-12-03T00:00:00Z' : null,
  mergeCommit: state === 'MERGED' ? { oid: 'feedbeefcafe' } : null,
  additions: 1, deletions: 0,
};
const out = (value) => { process.stdout.write(typeof value === 'string' ? value : JSON.stringify(value)); process.exit(0); };
const fail = (msg) => { process.stderr.write(msg + '\n'); process.exit(1); };
if (args[0] === '--version') out('gh version 9.9.9 (fixture)\n');
if (args[0] === 'auth') out('');
if (args[0] === 'pr' && args[1] === 'list') {
  const wanted = (args.includes('--state') ? args[args.indexOf('--state') + 1] : 'open').toUpperCase();
  out(wanted === 'ALL' || wanted === state ? [pr] : []);
}
if (args[0] === 'pr' && args[1] === 'view') {
  const fields = (args[args.indexOf('--json') + 1] || '').split(',');
  out(Object.fromEntries(fields.map((f) => [f, pr[f] ?? null])));
}
if (args[0] === 'api' && args.includes('PUT') && /pulls\/\d+\/merge/.test(joined)) {
  if (scenario === 'landed') fs.writeFileSync(path.join(dir, 'pr-state'), 'MERGED');
  fail('unexpected end of JSON input');
}
if (args[0] === 'api' && args.includes('DELETE')) fail('unexpected end of JSON input');
if (args[0] === 'api' && /git\/ref\/heads\//.test(joined)) fail('gh: Not Found (HTTP 404)');
if (args[0] === 'api' && /^user\b/.test(args[1] || '')) out({ login: 'alice' });
if (args[0] === 'api' || args[0] === 'label' || args[0] === 'project' || args[0] === 'issue') out('[]');
out('');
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

async function openPrMergePanel(page, base) {
  await page.goto(base);
  await page.getByRole('button', { name: 'Issues / PRs' }).first().click({ timeout: 20_000 });
  await page.getByRole('button', { name: /Pull Requests/ }).first().click();
  await page.getByText('Fix merge flow').first().click({ timeout: 20_000 });
  await page.getByRole('button', { name: 'マージ', exact: true }).click({ timeout: 20_000 });
  const panel = page.locator('.gh-pr-merge-box');
  await panel.waitFor({ timeout: 10_000 });
  return panel;
}

async function snap(page, name) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, name), fullPage: false });
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-pr-merge-'));
  const bin = prepareFakeClis(cliRoot);
  let qa;
  let browser;
  let page;
  try {
    qa = await startIsolatedBridge({
      env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
      keep: Boolean(process.env.CHIASMA_TEST_KEEP),
    });
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));

    // 1) GitHub merged the PR but gh only saw an empty error body.
    fs.writeFileSync(path.join(bin, 'scenario'), 'landed');
    fs.writeFileSync(path.join(bin, 'pr-state'), 'OPEN');
    let panel = await openPrMergePanel(page, qa.base);
    const landedReply = page.waitForResponse((r) => r.url().includes('/api/github/pr/merge'));
    await panel.getByRole('button', { name: 'マージを実行' }).click();
    const landed = await (await landedReply).json();
    assert.equal(landed.status, 'ok', JSON.stringify(landed));
    assert.equal(landed.merged, true);
    assert.equal(landed.confirmedBy, 'state_check');
    assert.equal(landed.mergeCommitSha, 'feedbeefcafe');
    assert.equal(landed.branchDeleteStatus, 'already_gone', 'a branch GitHub auto-deleted is not a failure');
    await page.getByText('該当する PR はありません').waitFor({ timeout: 15_000 });
    assert.equal(await page.getByText('unexpected end of JSON input').count(), 0, 'raw gh text is not shown on success');
    assert.equal(await page.locator('.gh-action-error').count(), 0, 'no error box after a merge that landed');
    await page.getByRole('button', { name: 'Merged', exact: true }).click();
    await page.getByText('Fix merge flow').first().waitFor({ timeout: 15_000 });
    await snap(page, 'merge-landed.png');
    console.log('PASS: a merge that landed despite an empty gh error body is reported as merged');

    // 2) GitHub did not merge: human message first, raw gh output folded.
    fs.writeFileSync(path.join(bin, 'scenario'), 'open');
    fs.writeFileSync(path.join(bin, 'pr-state'), 'OPEN');
    panel = await openPrMergePanel(page, qa.base);
    await panel.getByRole('button', { name: 'マージを実行' }).click();
    const error = panel.locator('.gh-action-error');
    await error.waitFor({ timeout: 15_000 });
    const headline = await error.locator('.gh-action-message-text').innerText();
    assert.match(headline, /空の応答/);
    assert.match(headline, /再読み込み/);
    assert.doesNotMatch(headline, /unexpected end/);
    const raw = error.locator('details.gh-action-raw-detail');
    assert.equal(await raw.getAttribute('open'), null, 'raw detail starts collapsed');
    assert.equal(await raw.locator('pre').isVisible(), false);
    await snap(page, 'merge-failed-collapsed.png');
    await raw.locator('summary').click();
    assert.equal((await raw.locator('pre').innerText()).trim(), 'unexpected end of JSON input');
    await snap(page, 'merge-failed-expanded.png');
    console.log('PASS: an unmerged PR shows the cause and next step, with gh output folded');
  } catch (error) {
    if (page) await snap(page, 'failure.png').catch(() => {});
    if (qa) console.error('bridge log: ' + qa.bridgeLog + '\ngh calls: ' + path.join(bin, 'gh-calls.log'));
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
