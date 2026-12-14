#!/usr/bin/env node
// E2E: the approval card of a session that waits for ask_permission is shown at the end of the
// conversation, in view when the session is opened, and not above the first turn. Approving or
// denying from the card still reaches /api/session/approval and removes the card.
// Covers a quick session (QuickSessionStage) and an Epic item (FocusedSubSessionStage).
// Requires Playwright with Chromium installed and a built debug bridge (see isolated-ui-bridge.cjs).
// Run: node scripts/test-approval-card-position-ui.cjs   (set CHIASMA_TEST_SCREENSHOT_DIR to keep screenshots)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');

const QUICK = 'quick-approval-position';
const ITEM = 'item-approval-position';
const TURNS = 30;
const lastReplyOf = (id) => `${id} の最後の応答`;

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

/** A conversation long enough that its first turn and its end cannot be in view together. */
function conversation(id) {
  const logs = [];
  for (let i = 1; i <= TURNS; i++) {
    logs.push({ id: `${id}-u${i}`, role: 'user', timestamp: '', content: `${id} への依頼 ${i}` });
    const text = i === TURNS ? lastReplyOf(id) : `${id} の応答 ${i}\n\n` + '説明の行です。'.repeat(20);
    logs.push({ id: `${id}-a${i}`, role: 'assistant', agent: 'claude_code', eventKind: 'agent_message', timestamp: '', content: text });
  }
  return logs;
}

const approvalOf = (id) => ({ requestId: `${id}-req`, commandOrTool: `rm -rf build/${id}`, reason: `${id} の承認理由` });

function seedState(repo, selected) {
  const now = Date.now();
  const pulseDigest = { conclusionLines: [], blockerReason: '', options: [] };
  return {
    epics: [{
      id: 'qa-epic', name: 'QA Epic', stage: 'in_progress', epicBranch: 'main',
      executedCommandsCount: 0, lastCommandPreview: '', updatedAtRank: now, createdAtRank: now,
      mentalContextSnapshot: { headline: '', remainingSummary: '', lastUpdated: '' },
      artifacts: [], changes: [],
      items: [{
        id: ITEM, prOrIssueCode: '', title: 'QA ' + ITEM, repo: 'repo', stage: 'in_progress', stateSummary: '', nextActionText: '',
        health: 'needs_decision', worktreeBranch: 'main', worktreePath: repo, additions: 0, deletions: 0,
        assignedAgent: 'claude_code', updatedAtRank: now, pulseDigest, sessionLogs: conversation(ITEM), pendingApproval: approvalOf(ITEM),
      }],
    }],
    quickSessions: [{
      id: QUICK, title: 'QA ' + QUICK, agent: 'claude_code', status: 'needs_decision',
      worktreeBranch: 'main', createdAtRank: now, updatedAtRank: now,
      pulseDigest, sessionLogs: conversation(QUICK), pendingApproval: approvalOf(QUICK),
    }],
    compressedCapsules: [],
    autoLightweightSummarize: false,
    autoReflectionEnabled: false,
    notifyNeedsDecisionOnly: true,
    uiSessionState: selected === QUICK
      ? { activeEpicId: 'qa-epic', selectedQuickId: QUICK, selectedSubItemId: null, centerMode: 'focus_card', executionConfigVersion: now }
      : { activeEpicId: 'qa-epic', selectedQuickId: null, selectedSubItemId: ITEM, centerMode: 'focus_card', executionConfigVersion: now },
  };
}

async function screenshot(page, label) {
  const dir = process.env.CHIASMA_TEST_SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, 'approval-card-' + label + '.png') });
}

/** Where the card sits relative to the conversation and to the visible part of the scroll container. */
async function cardPlacement(page, id) {
  return page.evaluate(({ lastReply, firstPrompt }) => {
    const card = document.querySelector('.interactive-approval-card');
    const scroll = card?.closest('.center-scroll-content');
    const findText = (text) => [...document.querySelectorAll('.chiasma-chat-timeline-scroll *')]
      .find((el) => el.children.length === 0 && el.textContent?.includes(text));
    const last = findText(lastReply);
    const first = findText(firstPrompt);
    if (!card || !scroll || !last || !first) return { found: false, card: !!card, scroll: !!scroll, last: !!last, first: !!first };
    const box = card.getBoundingClientRect();
    const view = scroll.getBoundingClientRect();
    const firstBox = first.getBoundingClientRect();
    return {
      found: true,
      insideTimeline: !!card.closest('.chiasma-chat-timeline-scroll'),
      afterLastReply: Boolean(last.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING),
      inView: box.top >= view.top - 1 && box.bottom <= view.bottom + 1,
      firstTurnInView: firstBox.bottom > view.top && firstBox.top < view.bottom,
    };
  }, { lastReply: lastReplyOf(id), firstPrompt: `${id} への依頼 1` });
}

async function waitForPlacement(page, id) {
  let placement;
  for (let i = 0; i < 40; i++) {
    placement = await cardPlacement(page, id);
    if (placement.found && placement.inView) return placement;
    await page.waitForTimeout(250);
  }
  return placement;
}

async function verifySession(browser, qa, id, button, expected) {
  fs.writeFileSync(qa.stateFile, JSON.stringify(seedState(qa.repo, id)));
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
  try {
    for (const route of ['**/api/providers/status', '**/api/providers/refresh']) {
      await page.route(route, (r) => r.fulfill({ json: { status: 'ok', providers: [
        provider('claude_code', 'Anthropic Claude Code'), provider('codex', 'OpenAI Codex'), provider('antigravity', 'Google Antigravity'),
      ] } }));
    }
    await page.route('**/api/system/notify', (r) => r.fulfill({ json: { status: 'ok' } }));
    const approvalRequests = [];
    await page.route('**/api/session/approval', (r) => {
      approvalRequests.push(r.request().postDataJSON());
      return r.fulfill({ json: { status: 'ok' } });
    });
    await page.goto(qa.base);
    await page.locator('.interactive-approval-card').waitFor({ timeout: 20_000 });

    const placement = await waitForPlacement(page, id);
    await screenshot(page, id);
    assert.deepEqual(placement, { found: true, insideTimeline: true, afterLastReply: true, inView: true, firstTurnInView: false },
      'approval card placement of ' + id);
    console.log(`PASS: ${id}: the approval card follows the last reply and is in view on open`);

    await page.locator('.interactive-approval-card button', { hasText: button }).click();
    await page.locator('.interactive-approval-card').waitFor({ state: 'detached', timeout: 10_000 });
    assert.deepEqual(approvalRequests, [{ session_id: id, request_id: `${id}-req`, command_or_tool: `rm -rf build/${id}`, ...expected }]);
    console.log(`PASS: ${id}: "${button}" sends the response and removes the card`);
  } finally {
    await page.close();
  }
}

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const cliRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-approval-card-'));
  const bin = prepareFakeClis(cliRoot);
  let browser;
  try {
    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const cases = [
      [QUICK, '拒否', { approved: false, persist_rule_to_harness: false }],
      [ITEM, '承認して実行', { approved: true, persist_rule_to_harness: false }],
    ];
    // Each case gets its own bridge so the state saved by one page never seeds the next.
    for (const [id, button, expected] of cases) {
      const qa = await startIsolatedBridge({
        env: { PATH: bin + path.delimiter + process.env.PATH, SHELL: '/bin/zsh' },
        keep: Boolean(process.env.CHIASMA_TEST_KEEP),
      });
      try {
        await verifySession(browser, qa, id, button, expected);
      } catch (error) {
        console.error('bridge log: ' + qa.bridgeLog);
        throw error;
      } finally {
        await qa.stop();
      }
    }
  } finally {
    await browser?.close();
    fs.rmSync(cliRoot, { recursive: true, force: true });
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
