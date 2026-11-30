#!/usr/bin/env node
// Requires Playwright with Chromium installed and a built debug bridge.
// Run: node scripts/test-orchestrator-composer.cjs
// Override paths with CHIASMA_TEST_PLAYWRIGHT, CHIASMA_TEST_CHROMIUM, CHIASMA_TEST_BINARY, or CHIASMA_TEST_ESBUILD.
const assert = require('node:assert/strict');
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const objective = '入力欄から補足しても完了することを確認する';
const workerReply = 'QA worker 実行結果';
const secondTitle = 'QA 別のサブタスク';
const staleReview = 'QA 補足前のレビュー';
const finalReview = 'QA すべての追加要件を確認済み 確認項目Bの結果は照合済み。';
const standardObjective = 'QA 通常モードの子の委譲';
const goalObjective = 'QA Goalモードの子の委譲';
const queuedMessages = ['停止前に送った質問A', '停止前に送った質問B'];
const delayedFollowup = '停止と入れ違いになった後続の質問';
const legacyMessage = '旧版で未送信だった添付を確認して';
const received = (message) => '受け取りました ' + message;
const delegated = [
  { id: 'fixture-child-pass', prompt: '独立した確認A', status: 'completed', message: '子Aの検証結果' },
  { id: 'fixture-child-fail', prompt: '独立した確認B', status: 'errored', message: '子Bの検証失敗' },
];
const stages = [
  {
    phase: 'plan',
    status: 'planning_active',
    question: '現在の進捗を教えてください',
    reply: '実行計画を作成しています。',
    requirement: '補足Aの計画要件を追加する',
  },
  {
    phase: 'worker',
    status: 'executing_subtask',
    question: '今どこまで進んだ？',
    reply: '「QAサブタスク」を実行しています。 サブタスクは2件中0件が完了しました。',
    requirement: '最終回答に確認項目Bの結果「照合済み」を明記してほしい。なぜこの確認が必要？',
  },
  {
    phase: 'review',
    status: 'reviewing',
    question: '進捗はどうですか？',
    reply: '全体レビュー中です。 サブタスクは2件中2件が完了しました。',
    requirement: '補足Cのレビュー要件を追加する',
  },
];
const completedQuestion = '進捗は？';
const reasonQuestion = 'さっきの変更の理由は？';
const reasonAnswer = '確認項目Bの照合結果を最終回答に残すためです。';
const completedReply = '実行は完了しています。 サブタスクは2件中2件が完了しました。';

async function fakeCodex([command, ...args]) {
  if (command === '--version') {
    console.log('codex-cli 999.0.0');
    return;
  }
  if (command !== 'exec') return;

  const prompt = args.at(-1);
  const userPrompt = prompt.split('\n\n[Chiasma Workspace Context]')[0].split('\n\n## Attached Screenshots / Images')[0].trimEnd();
  const message = [...queuedMessages, delayedFollowup, legacyMessage].find((text) => userPrompt.endsWith(text));
  const phase = message ? 'queued-message'
    : userPrompt.endsWith('停止しないで続けて') ? 'standard-followup'
    : prompt.includes('条件チェックリストへ整理') ? 'goal-plan'
    : prompt.includes('達成条件を独立に確認') ? 'goal-review'
    : prompt.includes(goalObjective) ? 'goal-worker'
    : prompt.includes(standardObjective) ? 'standard'
    : prompt.includes('サブタスクへ分解') ? 'plan'
    : prompt.includes('今回の質問:') ? 'question'
    : prompt.includes('最終判定をJSONのみで返してください') ? 'review'
    : prompt.includes('担当 [verifier] ' + secondTitle) ? 'worker-b' : 'worker';
  const root = process.env.CHIASMA_TEST_FIXTURE;
  fs.appendFileSync(path.join(root, 'calls.jsonl'), JSON.stringify({ phase, message, prompt, args: args.slice(0, -1), pid: process.pid }) + '\n');
  const emit = (event) => console.log(JSON.stringify(event));
  emit({ type: 'thread.started', thread_id: 'fixture-' + phase });
  if (message) {
    emit({ type: 'item.completed', item: { id: 'reply', type: 'agent_message', text: received(message) } });
    emit({ type: 'turn.completed', usage: {} });
    return;
  }
  const workerCommand = { id: 'worker-command', type: 'command_execution', command: 'fixture-' + phase + '-command' };
  const worker = phase === 'worker' || phase === 'worker-b';
  if (worker || phase === 'goal-worker' || phase === 'standard') emit({ type: 'item.started', item: workerCommand });
  if (phase === 'worker') {
    await waitFor('parent has asked for progress', () => fs.existsSync(path.join(root, 'continue-worker')), 90_000);
    const liveCommand = { ...workerCommand, id: 'worker-live-command', command: 'fixture-worker-live-command' };
    emit({ type: 'item.started', item: liveCommand });
    fs.writeFileSync(path.join(root, 'live-worker-pid'), String(process.pid));
    await waitFor('parent has sent supplement', () => fs.existsSync(path.join(root, 'finish-live-command')), 90_000);
    emit({ type: 'item.completed', item: { ...liveCommand, aggregated_output: 'QA 照合項目Bの途中結果', exit_code: 0 } });
  }
  const native = phase === 'goal-worker' || phase === 'standard';
  const emitCollab = (type, id, tool, receivers, agents_states, prompt) =>
    emit({ type, item: { id, type: 'collab_tool_call', tool, receiver_thread_ids: receivers, agents_states, prompt, status: 'completed' } });
  if (native) {
    for (const child of delegated) {
      emitCollab('item.started', child.id, 'spawn_agent', [], {}, child.prompt);
      emitCollab('item.completed', child.id, 'spawn_agent', [child.id], { [child.id]: { status: 'running' } }, child.prompt);
    }
  }
  if (native || (!phase.startsWith('goal-') && phase !== 'question')) {
    await waitFor('release ' + phase, () => fs.existsSync(path.join(root, 'release-' + phase)), 90_000);
  }
  if (worker || native) emit({
    type: 'item.completed',
    item: { ...workerCommand, aggregated_output: workerCommand.command + '-output', exit_code: 0 },
  });

  let reply = phase === 'standard-followup' ? '追送を受け取りました' : phase === 'worker-b' ? finalReview : workerReply;
  if (phase === 'plan') {
    reply = JSON.stringify({
      summary: 'QA 実行計画',
      subtasks: [
        { title: 'QAサブタスク', role: 'implementer', prompt: '結果を報告する', after: [] },
        { title: secondTitle, role: 'verifier', prompt: '別の結果を報告する', after: [] },
      ],
    });
  } else if (phase === 'review') {
    const hasAllRequirements = stages.every(({ requirement }) => prompt.includes(requirement));
    reply = JSON.stringify({ verdict: 'complete', summary: hasAllRequirements ? finalReview : staleReview });
  } else if (phase === 'question') {
    assert.ok(prompt.includes(finalReview));
    assert.ok(args.includes('read-only'));
    await waitFor('release question reply', () => fs.existsSync(path.join(root, 'release-question')), 90_000);
    reply = reasonAnswer;
  } else if (phase === 'goal-plan') {
    reply = JSON.stringify({ criteria: [{ text: '結果を確認する', verification: '結果を読む' }] });
  } else if (phase === 'goal-review') {
    reply = JSON.stringify({ criteria: [{ id: 'criterion-1', status: 'passed', evidence: '子の結果を確認した' }] });
  } else if (native) {
    for (const { id, status, message } of delegated) {
      emitCollab('item.updated', 'wait-child', 'wait', [id], { [id]: { status, message } });
    }
    reply = `QA 親の最終回答 ${phase}`;
  }
  emit({ type: 'item.completed', item: { id: 'reply', type: 'agent_message', text: reply } });
  emit({ type: 'turn.completed', usage: {} });
}

async function waitFor(label, predicate, timeout = 20_000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const result = await predicate();
    if (result) return result;
    await delay(100);
  }
  throw new Error('Timed out: ' + label);
}

async function availablePort() {
  const socket = net.createServer();
  try {
    await new Promise((resolve, reject) => {
      socket.once('error', reject);
      socket.listen(0, '127.0.0.1', resolve);
    });
    return socket.address().port;
  } finally {
    if (socket.listening) await new Promise((resolve) => socket.close(resolve));
  }
}

const shellQuote = (value) => "'" + value.replaceAll("'", "'\\''") + "'";

async function verify() {
  const { chromium } = require(process.env.CHIASMA_TEST_PLAYWRIGHT || 'playwright');
  const project = path.resolve(__dirname, '..');
  const binary = path.resolve(process.env.CHIASMA_TEST_BINARY ||
    path.resolve(project, process.env.CARGO_TARGET_DIR || 'target', 'debug/agent-kanban-desktop'));
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-test-composer-'));
  const ui = path.join(root, 'ui');
  const repo = path.join(root, 'repo');
  const bin = path.join(root, 'bin');
  const traceFile = path.join(root, 'calls.jsonl');
  const bridgeLog = path.join(root, 'bridge.log');
  const stateFile = path.join(repo, '.chiasma', 'workspace-state.json');
  const screenshot = process.env.CHIASMA_TEST_SCREENSHOT;
  let bridge;
  let browser;
  try {
    fs.mkdirSync(ui);
    fs.mkdirSync(bin);
    fs.mkdirSync(path.dirname(stateFile), { recursive: true });
    const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
    git('init', '-b', 'main');
    git('-c', 'core.hooksPath=/dev/null', '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
      '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-m', 'Fixture');
    fs.writeFileSync(stateFile, JSON.stringify({
      epics: [],
      quickSessions: [],
      autoLightweightSummarize: false,
      autoReflectionEnabled: false,
      notifyNeedsDecisionOnly: true,
      uiSessionState: {
        executionConfigVersion: Date.now(),
        executionConfig: {
          mode: 'standard',
          standard: { agent: 'codex', modelId: 'gpt-6.2-astra', effort: 'high' },
          orchestrator: {
            planner: { agent: 'codex', modelId: 'gpt-6.2-astra', effort: 'high' },
            worker: { agent: 'codex', modelId: 'gpt-6.2-sol', effort: 'low' },
          },
        },
      },
    }));
    fs.writeFileSync(traceFile, '');
    fs.writeFileSync(path.join(bin, 'codex'),
      '#!/bin/sh\nexec ' + shellQuote(process.execPath) + ' ' + shellQuote(__filename) + ' --mock-codex "$@"\n',
      { mode: 0o755 });
    execFileSync(process.env.CHIASMA_TEST_ESBUILD || path.join(project, 'node_modules/.bin/esbuild'),
      ['src/main.tsx', '--bundle', '--jsx=automatic', '--outfile=' + path.join(ui, 'bundle.js')],
      { cwd: project });
    fs.copyFileSync(path.join(project, 'src/styles.css'), path.join(ui, 'bundle.css'));
    fs.writeFileSync(path.join(ui, 'index.html'), `<!doctype html>
<html lang="ja"><head><meta charset="utf-8"><link rel="stylesheet" href="/bundle.css"></head>
<body><div id="root"></div><script src="/bundle.js"></script></body></html>`);

    const port = await availablePort();
    const base = 'http://127.0.0.1:' + port;
    const log = fs.openSync(bridgeLog, 'w');
    try {
      bridge = spawn(binary, ['--server-only'], {
        cwd: repo,
        stdio: ['ignore', log, log],
        env: {
          ...process.env,
          PATH: bin + path.delimiter + process.env.PATH,
          CHIASMA_TEST_FIXTURE: root,
          CHIASMA_DEV_PREVIEW: '1',
          CHIASMA_DIST_DIR: ui,
          CHIASMA_PORT: String(port),
        },
      });
      bridge.on('error', (error) => fs.appendFileSync(bridgeLog, String(error) + '\n'));
    } finally {
      fs.closeSync(log);
    }
    await waitFor('bridge readiness', async () => {
      try { return (await fetch(base)).ok; } catch { return false; }
    });

    browser = await chromium.launch({ executablePath: process.env.CHIASMA_TEST_CHROMIUM });
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    page.setDefaultTimeout(15_000);
    await page.route('**/api/system/notify', (route) => route.fulfill({ json: { status: 'ok' } }));
    await page.goto(base);
    const picker = page.getByRole('button', { name: '実行設定とモデルを選択' });
    const composer = page.getByRole('textbox', { name: 'メッセージ' });
    const send = page.getByRole('button', { name: '送信', exact: true });
    const conversation = page.locator('.chiasma-chat-timeline-scroll');
    const message = (text) => conversation.getByText(text, { exact: true });
    const childList = (screen) => screen.getByRole('region', { name: 'サブエージェントの実行' });
    const childDetails = (screen) => screen.getByRole('region', { name: '個別ログ' });
    const firstChild = (screen) => childList(screen).getByRole('button', { name: /^QAサブタスク/ });
    const secondChild = (screen) => childList(screen).getByRole('button', { name: new RegExp('^' + secondTitle) });
    const openCommand = async (screen, command) => {
      const details = childDetails(screen);
      await details.getByText(new RegExp('command_execution ' + command + '$')).click();
      await details.getByText(command + '-output', { exact: true }).waitFor();
    };
    const submit = async (text, keyboard = false) => {
      assert.match(await picker.getAttribute('class'), /is-orchestrator/);
      await composer.fill(text);
      if (keyboard) await composer.press('Enter');
      else await send.click();
      await waitFor('composer clears after submission', async () => (await composer.inputValue()) === '');
    };
    const runs = () => page.evaluate(async () => {
      const response = await fetch('/api/orchestrator', {
        headers: { 'X-Chiasma-Token': window.__CHIASMA_AUTH_TOKEN__ },
      });
      if (!response.ok) throw new Error('Orchestrator GET failed: ' + response.status);
      return (await response.json()).runs;
    });
    const calls = () => fs.readFileSync(traceFile, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse);
    async function currentRun() {
      const records = await runs();
      assert.equal(records.length, 1);
      return records[0];
    }

    await page.getByRole('button', { name: /単発セッションを開始/ }).click();
    await waitFor('fixture workspace and selected model restored', async () => (await picker.textContent())?.includes('GPT-6.2 Astra'));
    await picker.click();
    await page.getByRole('button', { name: 'オーケストレーター', exact: true }).click();
    await page.keyboard.press('Escape');
    await waitFor('orchestrator worker model loaded', async () => (await picker.textContent())?.includes('GPT-6.2 Sol'));
    await submit(objective);
    const runFile = path.join(repo, '.chiasma', 'orchestrator.json');
    const savedRuns = () => JSON.parse(fs.readFileSync(runFile, 'utf8'));
    const commandCard = (name) => childDetails(page).locator('details.chat-tool-card').filter({
      has: page.locator('.chat-tool-cmd').getByText(name, { exact: true }),
    });
    let original;
    for (const [index, stage] of stages.entries()) {
      const active = await waitFor(stage.status, async () => {
        const records = await runs();
        assert.ok(records.length <= 1);
        return records[0]?.status === stage.status && calls().length > index && records[0];
      });
      original ??= active;
      const activity = active.activity.at(-1);
      assert.equal(activity.phase, stage.phase);
      if (stage.phase === 'worker') {
        await conversation.getByRole('button', { name: 'サブエージェントを見る' }).click();
        await firstChild(page).getByText('実行中').waitFor();
        await commandCard('command_execution fixture-worker-command').locator('summary').getByText('実行中').waitFor();
      }
      await submit(stage.question, true);
      await message(stage.reply).waitFor();
      if (stage.phase === 'review') {
        const submission = (await currentRun()).submissions.at(-1);
        assert.ok(submission.reply.includes(secondTitle));
        assert.ok(submission.reply.includes(finalReview));
      }
      if (stage.phase === 'worker') fs.writeFileSync(path.join(root, 'continue-worker'), '');
      await submit(stage.requirement);
      await message(stage.requirement).waitFor();
      if (stage.phase === 'worker') {
        const live = commandCard('command_execution fixture-worker-live-command');
        await live.locator('summary').getByText('実行中').waitFor();
        await live.locator('summary').click();
        await live.getByText('結果を待っています', { exact: true }).waitFor();
        const liveRun = (await currentRun());
        assert.equal(liveRun.id, original.id);
        assert.equal(liveRun.worker_pid, Number(fs.readFileSync(path.join(root, 'live-worker-pid'), 'utf8')));
        assert.equal(liveRun.worker_pid, active.worker_pid);
        assert.equal(await firstChild(page).getAttribute('aria-pressed'), 'true');
        assert.equal(savedRuns().length, 1);
        assert.equal(savedRuns()[0].status, 'executing_subtask');
        assert.equal(savedRuns()[0].worker_pid, liveRun.worker_pid);
        assert.ok(savedRuns()[0].answer.includes(stage.requirement));
        if (screenshot) await page.screenshot({ path: screenshot.replace(/\.png$/, '-live.png') });
        fs.writeFileSync(path.join(root, 'finish-live-command'), '');
        await live.getByText('QA 照合項目Bの途中結果', { exact: true }).waitFor();
        assert.equal(await live.locator('summary').getByText('実行中').count(), 0);
        await firstChild(page).getByText('実行中').waitFor();
        await commandCard('command_execution fixture-worker-command').locator('summary').getByText('実行中').waitFor();
        if (screenshot) await page.screenshot({ path: screenshot.replace(/\.png$/, '-live-result.png') });
        console.log('PASS live command arrived after the progress reply on the original worker PID and matched its result while the child kept running');
      }
      const retained = await currentRun();
      assert.equal(retained.id, original.id);
      assert.equal(retained.objective, objective);
      assert.equal(retained.status, stage.status);
      assert.equal(retained.plan_summary, active.plan_summary);
      assert.deepEqual(retained.subtasks, active.subtasks);
      assert.equal(retained.worker_pid, active.worker_pid);
      assert.equal(retained.activity.at(-1).pid, activity.pid);
      assert.deepEqual(calls().map(({ phase }) => phase),
        index === 2 ? ['plan', 'worker', 'worker-b', 'review'] : stages.slice(0, index + 1).map(({ phase }) => phase));
      assert.ok(retained.answer.includes(stage.requirement));
      assert.equal(retained.submissions.length, (index + 1) * 2);
      if (stage.phase === 'worker') {
        await firstChild(page).getByText('実行中').waitFor();
        await secondChild(page).getByText('未着手').waitFor();
        assert.equal(await firstChild(page).getAttribute('aria-pressed'), 'true');
      }
      fs.writeFileSync(path.join(root, 'release-' + stage.phase), '');
      if (stage.phase === 'worker') {
        await firstChild(page).getByText('完了').waitFor();
        await secondChild(page).getByText('実行中').waitFor();
        await openCommand(page, 'fixture-worker-command');
        await secondChild(page).focus();
        await page.keyboard.press('Space');
        assert.equal(await secondChild(page).getAttribute('aria-pressed'), 'true');
        assert.equal(await childDetails(page).getByText('fixture-worker-command-output').count(), 0);
        fs.writeFileSync(path.join(root, 'release-worker-b'), '');
      }
      console.log('PASS %s: composer reply, retained run and process', stage.phase);
    }

    const completed = await waitFor('same run completes', async () => {
      const run = await currentRun();
      return run.status === 'complete' && run;
    });
    assert.equal(completed.id, original.id);
    assert.equal(completed.review_summary, finalReview);
    await waitFor('completed run saved to disk', () => savedRuns()[0]?.status === 'complete');
    const [savedRun] = savedRuns();
    assert.equal(savedRuns().length, 1);
    assert.equal(savedRun.id, original.id);
    assert.equal(savedRun.review_summary, finalReview);
    const savedWorker = savedRun.activity.find(({ phase }) => phase === 'worker');
    assert.equal(savedWorker.pid, completed.activity.find(({ phase }) => phase === 'worker').pid);
    const [liveCall] = savedWorker.events.filter((event) => event.kind === 'tool_call' && JSON.stringify(event).includes('fixture-worker-live-command'));
    assert.ok(liveCall);
    const [liveResult] = savedWorker.events.filter((event) => event.kind === 'tool_result' && JSON.stringify(event).includes('QA 照合項目Bの途中結果'));
    assert.ok(liveResult);
    assert.equal(liveCall.id, 'worker-live-command');
    assert.equal(liveResult.tool_use_id, liveCall.id);
    console.log('PASS disk record contains the original run, matching live tool ID and supplemental result in final review');
    assert.deepEqual(calls().map(({ phase }) => phase), ['plan', 'worker', 'worker-b', 'review', 'review']);
    const [, worker, secondWorker, firstReview, latestReview] = calls();
    assert.equal(secondWorker.pid, completed.worker_pid);
    assert.equal(completed.activity.find(({ phase }) => phase === 'worker').external_session_id, 'fixture-worker');
    assert.ok(worker.args.includes('gpt-6.2-sol'));
    assert.ok(worker.args.includes('model_reasoning_effort="low"'));
    assert.ok(worker.prompt.includes(stages[0].requirement));
    assert.ok(firstReview.prompt.includes(stages[1].requirement));
    assert.ok(!firstReview.prompt.includes(stages[2].requirement));
    for (const { question, requirement } of stages) {
      assert.equal(latestReview.prompt.split(requirement).length, 2);
      assert.ok(calls().every(({ prompt }) => !prompt.includes(question)));
    }
    await submit(completedQuestion);
    await message(completedReply).waitFor();
    assert.equal((await currentRun()).id, original.id);
    assert.equal(calls().length, 5);
    console.log('PASS final review received all requirements, post-completion question retained run');

    const submissionIds = [];
    const retryRequest = async (route) => {
      if (route.request().method() !== 'POST') return route.continue();
      const body = route.request().postDataJSON();
      if (body.message !== reasonQuestion) return route.continue();
      submissionIds.push(body.trigger_log_id);
      if (submissionIds.length !== 1) return route.continue();
      const result = await route.fetch();
      assert.equal((await result.json()).status, 'ok');
      await route.abort();
    };
    await page.route('**/api/orchestrator', retryRequest);
    await submit(reasonQuestion);
    await waitFor('composer restores the original input after response loss', async () =>
      (await composer.inputValue()) === reasonQuestion);
    await submit(reasonQuestion);
    await message(reasonQuestion).waitFor();
    const waiting = await waitFor('question worker active without a reply', async () =>
      (await currentRun()).submissions.find(({ question, pid, reply }) => question === reasonQuestion && pid && !reply));
    assert.equal(waiting.reply, '');
    assert.equal(await message('作業結果を確認しています。').count(), 0);
    if (screenshot) await page.screenshot({ path: screenshot.replace(/\.png$/, '-pending.png') });
    fs.writeFileSync(path.join(root, 'release-question'), '');
    await message(reasonAnswer).waitFor();
    await page.unroute('**/api/orchestrator', retryRequest);
    assert.equal(submissionIds.length, 2);
    assert.equal(submissionIds[0], submissionIds[1]);
    assert.equal((await currentRun()).id, original.id);
    assert.equal(calls().filter(({ phase }) => phase === 'question').length, 1);
    console.log('PASS same reason question and run after a lost response and composer retry');

    const followUps = stages.flatMap(({ question, reply, requirement }) => [question, reply, requirement]);
    const expected = [objective, ...followUps, finalReview, completedQuestion, completedReply, reasonQuestion, reasonAnswer];
    const reviewIn = (timeline) => timeline
      .locator(`[data-turn-id="${completed.submissions.at(-1).id}"]`)
      .getByText(finalReview, { exact: true });
    const readOrder = async (timeline) => {
      const entries = [];
      for (const entry of expected) {
        const rendered = entry === finalReview ? reviewIn(timeline) : timeline.getByText(entry, { exact: true });
        await rendered.waitFor();
        assert.equal(await rendered.count(), 1, entry);
        entries.push(await rendered.elementHandle());
      }
      return timeline.evaluate((_, elements) => elements.map((element, index) => ({ element, index }))
        .sort((a, b) => a.element.compareDocumentPosition(b.element) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1)
        .map(({ index }) => index), entries).then((order) => order.map((index) => expected[index]));
    };
    const liveOrder = await readOrder(conversation);
    await waitFor('workspace persisted completed progress reply', () => {
      const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
      const logs = workspace.quickSessions.find(({ id }) => id === completed.session_id)?.sessionLogs;
      return logs && [stages[1].question, stages[1].requirement, finalReview]
        .every((expected) => logs.some(({ content }) => content === expected))
        && [stages[1].reply, completedReply].every((expected) =>
          logs.some(({ content }) => content.startsWith(expected)));
    });
    // A fresh browser context proves the history came from the bridge, without a localStorage fallback.
    const reopened = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    await reopened.goto(base);
    const history = reopened.locator('.chiasma-chat-timeline-scroll');
    const actual = await readOrder(history);
    assert.match(await reopened.getByRole('button', { name: '実行設定とモデルを選択' }).getAttribute('class'), /is-orchestrator/);
    if (screenshot) {
      await reviewIn(history).scrollIntoViewIfNeeded();
      await reopened.screenshot({ path: screenshot });
    }
    assert.deepEqual(actual, liveOrder, 'Reload must preserve the displayed conversation order');
    assert.deepEqual(actual, expected, 'History after reload must place the final review after its last supplement');
    assert.equal(await history.getByText(staleReview, { exact: true }).count(), 0);
    await history.getByRole('button', { name: 'QAサブタスクの個別ログを開く' }).click();
    await openCommand(reopened, 'fixture-worker-command');
    await secondChild(reopened).click();
    await openCommand(reopened, 'fixture-worker-b-command');
    assert.equal(await childDetails(reopened).getByText('fixture-worker-command-output').count(), 0);
    await firstChild(reopened).click();
    await childDetails(reopened).getByText('fixture-worker-command-output', { exact: true }).waitFor();
    assert.equal(await childDetails(reopened).getByText('fixture-worker-b-command-output').count(), 0);
    if (screenshot) await reopened.screenshot({ path: screenshot.replace(/\.png$/, '-worker.png') });
    console.log('PASS persisted conversation order and selection of two separate worker logs after reload');
    await reopened.close();

    const firstAttempt = completed.activity.find(({ phase }) => phase === 'worker');
    const failedAttempt = {
      ...firstAttempt,
      pid: firstAttempt.pid + 1,
      status: 'failed',
      events: [
        ...JSON.parse(JSON.stringify(firstAttempt.events).replaceAll('fixture-worker-command', 'fixture-failed-command'))
          .filter(({ kind }) => kind === 'tool_call' || kind === 'tool_result'),
        { kind: 'turn_failed', error: 'QA 初回の失敗理由' },
      ],
    };
    const retry = {
      ...completed,
      activity: completed.activity.flatMap((item) => item === firstAttempt ? [failedAttempt, item] : [item]),
    };
    const legacy = {
      ...completed,
      id: 'fixture-archived-run',
      title: 'QA 旧形式の実行',
      objective: 'QA 旧形式の実行',
      status: 'paused',
      paused_status: 'ready_subtask',
      trigger_log_id: '',
      submissions: [],
      activity: undefined,
      subtasks: [
        { ...completed.subtasks[0], title: 'QA 旧形式の子', summary: 'QA 旧形式の結果' },
        { ...completed.subtasks[1], title: 'QA 再開対象の子', status: 'pending', summary: '' },
      ],
      review_summary: '',
    };
    const archived = await browser.newPage({ viewport: { width: 1120, height: 900 } });
    await archived.addInitScript(() => localStorage.setItem('chiasma-right-width', '260'));
    await archived.route('**/api/orchestrator?session_id=*', (route) => route.fulfill({ json: { runs: [retry, legacy] } }));
    const actions = [];
    await archived.route('**/api/orchestrator/action', async (route) => {
      actions.push(route.request().postDataJSON());
      await delay(150);
      legacy.status = 'queued';
      await route.fulfill({ json: { status: 'ok', run: legacy } });
    });
    await archived.goto(base);
    const currentTurn = archived.locator('.chat-turn').filter({ has: archived.getByText(objective, { exact: true }) });
    await currentTurn.getByRole('button', { name: 'サブエージェントを見る' }).click();
    await childDetails(archived).getByText('実行 1 · 失敗').click();
    await childDetails(archived).getByText('QA 初回の失敗理由', { exact: true }).waitFor();
    await openCommand(archived, 'fixture-failed-command');
    await openCommand(archived, 'fixture-worker-command');
    if (screenshot) await archived.screenshot({ path: screenshot.replace(/\.png$/, '-retry.png') });
    const legacyTurn = archived.locator('.chat-turn').filter({ has: archived.getByText(legacy.objective, { exact: true }) });
    await legacyTurn.getByRole('button', { name: 'サブエージェントを見る' }).click();
    await childDetails(archived).getByText('QA 旧形式の結果', { exact: true }).waitFor();
    await childDetails(archived).getByText('作業ログの記録なし', { exact: true }).waitFor();
    assert.equal(await childDetails(archived).getByText(/fixture-(worker|failed)-command/).count(), 0);
    await archived.getByRole('button', { name: /QA 再開対象の子/ }).click();
    const resume = childDetails(archived).getByRole('button', { name: '計画を再開' });
    await resume.focus();
    if (process.env.CHIASMA_TEST_RESUME_SCREENSHOT) await archived.screenshot({ path: process.env.CHIASMA_TEST_RESUME_SCREENSHOT });
    await resume.evaluate((button) => { button.click(); button.click(); });
    await childDetails(archived).getByRole('status').filter({ hasText: '先行作業の完了待ち' }).waitFor();
    assert.deepEqual(actions, [{ id: legacy.id, action: 'resume' }]);
    await archived.locator('.composer-run-status').filter({ hasText: '計画の順番待ち' }).waitFor();
    retry.status = 'needs_input';
    retry.question = '隔離アプリを操作できますか？';
    legacy.status = 'complete';
    await archived.locator('.composer-run-status').filter({ hasText: '確認待ち' }).waitFor();
    await archived.getByRole('button', { name: '実行を停止', exact: true }).waitFor();
    await archived.close();
    console.log('PASS archived retry order, failure details and one resume request from an unanchored subagent pane');

    const verifyDelegation = async (phase, objective, goal = false) => {
      await page.getByRole('button', { name: /新しいセッション$/ }).click();
      if (goal) {
        await page.getByRole('button', { name: '継続ゴール', exact: true }).click();
      } else {
        await picker.click();
        await page.getByRole('button', { name: '通常実行', exact: true }).click();
        await page.keyboard.press('Escape');
      }
      await composer.fill(objective);
      await composer.press('Enter');
      const turn = conversation.locator('.chat-turn').filter({ has: page.getByText(objective, { exact: true }) });
      const childAt = (container, id) => container.locator(`[data-subagent-id="${id}"]`);
      for (const { id } of delegated) {
        await childAt(turn, id).locator('summary').getByText('実行中', { exact: true }).waitFor();
      }
      await turn.locator('summary.chat-turn-history-toggle').getByText('作業ログ', { exact: true }).first().click();
      const nativeCommand = turn.locator('details.chat-tool-card').filter({
        has: page.getByText('command_execution fixture-' + phase + '-command', { exact: true }),
      });
      await nativeCommand.locator('summary').getByText('実行中').waitFor();
      await nativeCommand.locator('summary').click();
      await nativeCommand.getByText('結果を待っています', { exact: true }).waitFor();
      const call = calls().find((entry) => entry.phase === phase);
      assert.ok(call.args.includes('gpt-6.2-astra'));
      assert.ok(call.args.includes('agents.default_subagent_model="gpt-6.2-sol"'));
      assert.ok(call.args.includes('agents.default_subagent_reasoning_effort="low"'));
      if (phase === 'standard') {
        let dropped = false;
        await page.route('**/api/session/run', async (route) => {
          if (dropped || route.request().postDataJSON().prompt !== '停止しないで続けて') return route.continue();
          const response = await route.fetch();
          if ((await response.json()).status !== 'ok') return route.fulfill({ response });
          dropped = true;
          await route.abort();
        });
        await composer.fill('停止しないで続けて');
        await send.click();
        await page.getByRole('status').filter({ hasText: '送信待ち 1件' }).waitFor();
        assert.equal(calls().filter((entry) => entry.phase === 'standard-followup').length, 0);
        process.kill(call.pid, 0);
        if (process.env.CHIASMA_TEST_QUEUE_SCREENSHOT) {
          await page.screenshot({ path: process.env.CHIASMA_TEST_QUEUE_SCREENSHOT });
        }
        fs.writeFileSync(path.join(root, 'release-standard-followup'), '');
      }
      fs.writeFileSync(path.join(root, 'release-' + phase), '');
      await nativeCommand.getByText('fixture-' + phase + '-command-output', { exact: true }).waitFor();
      assert.equal(await nativeCommand.locator('summary').getByText('実行中').count(), 0);
      const verifyResult = async (container) => {
        for (const child of delegated) {
          const childCard = childAt(container, child.id);
          await childCard.locator('summary').getByText(child.status === 'completed' ? '完了' : '失敗', { exact: true }).waitFor();
          await childCard.getByText(child.message, { exact: true }).waitFor();
          await childCard.locator('summary').click();
          await childCard.locator('summary').getByText(child.prompt, { exact: true }).waitFor();
          await childCard.locator('code').filter({ hasText: child.id }).waitFor();
          await childCard.getByRole('list', { name: '状態の履歴' }).getByText('実行中', { exact: true }).waitFor();
        }
        assert.equal(await container.getByText(`QA 親の最終回答 ${phase}`, { exact: true }).count(), 1);
      };
      await turn.getByText(`QA 親の最終回答 ${phase}`, { exact: true }).waitFor();
      await verifyResult(turn);
      if (phase === 'standard') {
        await message('追送を受け取りました').waitFor();
        await page.unroute('**/api/session/run');
        assert.equal(calls().filter((entry) => entry.phase === 'standard-followup').length, 1);
      }
      await waitFor('workspace persisted selected session', () => {
        const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
        const session = workspace.quickSessions.find(({ title }) => title === objective);
        return session && workspace.uiSessionState.selectedQuickId === session.id &&
          (goal || session.sessionLogs?.some((entry) => entry.content === `QA 親の最終回答 ${phase}`));
      });
      const restored = await browser.newPage({ viewport: { width: 1280, height: 900 } });
      await restored.goto(base);
      const restoredTurn = restored.locator('.chat-turn').filter({ hasText: objective });
      await verifyResult(restoredTurn);
      for (const child of delegated) {
        await restoredTurn.getByRole('button', { name: child.prompt + 'の個別ログを開く' }).click();
        await childDetails(restored).getByText(child.message, { exact: true }).waitFor();
      }
      assert.equal(await childDetails(restored).getByText(delegated[0].message).count(), 0);
      assert.equal(await childList(restored).getByRole('button').count(), 2);
      if (screenshot) await restored.screenshot({ path: screenshot.replace(/\.png$/, `-${phase}.png`) });
      await restored.close();
      console.log('PASS %s: child settings, distinct IDs, one failure, restored attribution', phase);
    };
    await verifyDelegation('standard', standardObjective);
    await verifyDelegation('goal-worker', goalObjective, true);
    await page.locator('.sidebar-session-list .session-item-btn').filter({ hasText: objective }).click();
    await firstChild(page).waitFor();
    assert.equal(await childList(page).getByRole('button', { name: /独立した確認/ }).count(), 0);
    await page.locator('.sidebar-session-list .session-item-btn').filter({ hasText: goalObjective }).click();
    await childList(page).getByRole('button', { name: /独立した確認B/ }).waitFor();
    assert.equal(await firstChild(page).count(), 0);
    console.log('PASS open pane follows session switches without mixing children');
    for (const mode of ['通常実行', 'オーケストレーター']) {
      await page.getByRole('button', { name: /新しいセッション$/ }).click();
      await picker.click();
      await page.getByRole('button', { name: mode, exact: true }).click();
      await page.keyboard.press('Escape');
      const phase = mode === '通常実行' ? 'standard' : 'plan';
      fs.unlinkSync(path.join(root, 'release-' + phase));
      const count = calls().length;
      await composer.fill(mode === '通常実行' ? standardObjective + ' 停止確認' : '明示停止を確認する');
      await composer.press('Enter');
      const launched = await waitFor('started before explicit stop', () => calls().slice(count).find((call) => call.phase === phase));
      if (phase === 'plan') {
        await picker.click();
        await page.getByRole('button', { name: '通常実行', exact: true }).click();
        await page.keyboard.press('Escape');
      }
      for (const text of queuedMessages) {
        await composer.fill(text);
        await send.click();
        await conversation.locator('.chat-turn').filter({ has: page.getByText(text, { exact: true }) })
          .getByRole('status').filter({ hasText: '送信待ち' }).waitFor();
      }
      const pendingStatus = page.locator('.composer-run-status').filter({ hasText: '送信待ち 2件' });
      await pendingStatus.waitFor();
      const savedSession = () => {
        const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
        return workspace.quickSessions.find((s) => s.id === workspace.uiSessionState.selectedQuickId);
      };
      await waitFor('both follow-ups persisted before stop', () =>
        savedSession()?.sessionLogs.filter((l) => l.queuedTurn && queuedMessages.includes(l.content)).length === 2);
      if (phase === 'plan') {
        await page.reload();
        await pendingStatus.waitFor();
        assert.equal(calls().length, count + 1);
        await page.getByRole('button', { name: '実行を停止', exact: true }).click();
      } else {
        assert.equal(calls().length, count + 1);
        await composer.fill('いったん停止して');
        await send.click();
      }
      await message('実行を停止しました。送信待ちのメッセージを順に送ります。').waitFor();
      await waitFor('explicit stop ends active process', () => {
        try { process.kill(launched.pid, 0); return false; } catch { return true; }
      });
      for (const text of queuedMessages) await message(received(text)).waitFor();
      assert.deepEqual(calls().slice(count + 1).map((call) => call.message), queuedMessages);
      await waitFor('each sent follow-up and reply persisted under the same turn', () => {
        const logs = savedSession()?.sessionLogs || [];
        return queuedMessages.every((text) => {
          const users = logs.filter((l) => l.role === 'user' && l.content === text);
          return users.length === 1 && !users[0].queuedTurn && !users[0].cancelledBeforeStart &&
            logs.filter((l) => l.turnId === users[0].id && l.content === received(text)).length === 1;
        });
      });
      if (phase === 'plan') assert.equal(savedRuns().at(-1).status, 'paused');
    }
    console.log('PASS stop by text or button preserves two follow-ups in order, including after reload; the plan stays paused');

    const delayedObjective = standardObjective + ' 起動応答を遅らせる';
    let startedRequest;
    let receiptDelivered = false;
    let unblockResponse;
    const heldResponse = new Promise((resolve) => { unblockResponse = resolve; });
    const holdStart = async (route) => {
      const data = route.request().postDataJSON();
      if (data.prompt !== delayedObjective || startedRequest) return route.continue();
      const response = await route.fetch();
      if ((await response.json()).status === 'ok') {
        startedRequest = data.turn_request_id;
        await heldResponse;
      }
      await route.fulfill({ response });
      if (startedRequest === data.turn_request_id) receiptDelivered = true;
    };
    const beforeStopRace = calls().length;
    await page.route('**/api/session/run', holdStart);
    try {
      await composer.fill(delayedObjective);
      await send.click();
      await waitFor('bridge started the turn before the receipt reached the client', () => startedRequest);
      await waitFor('original process is running', () => calls().slice(beforeStopRace).some((c) => c.phase === 'standard'));
      await composer.fill(delayedFollowup);
      await send.click();
      await page.locator('.composer-run-status').filter({ hasText: '送信待ち 2件' }).waitFor();
      const stopped = page.waitForResponse((response) => response.url().endsWith('/api/session/stop'));
      await page.getByRole('button', { name: '実行を停止', exact: true }).click();
      assert.equal((await (await stopped).json()).last_started_request, startedRequest);
      await message(received(delayedFollowup)).waitFor();
    } finally {
      unblockResponse();
      await page.unroute('**/api/session/run', holdStart);
    }
    await waitFor('original receipt reached the client after stop', () => receiptDelivered);
    await waitFor('late receipt left the successor and its response intact', () => {
      const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
      const current = workspace.quickSessions.find((s) => s.id === workspace.uiSessionState.selectedQuickId);
      return current?.status === 'idle' && current.sessionLogs.some((l) => l.content === received(delayedFollowup)) &&
        !current.sessionLogs.some((l) => l.queuedTurn);
    });
    assert.deepEqual(calls().slice(beforeStopRace).map((c) => c.phase), ['standard', 'queued-message']);
    console.log('PASS stopping before launch acknowledgement cannot replay the stopped turn or overwrite its successor');

    await page.close();
    const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
    const selected = workspace.quickSessions.find((s) => s.id === workspace.uiSessionState.selectedQuickId);
    const legacyId = selected.id + '-u-' + Date.now();
    const imagePath = path.join(repo, '.chiasma', 'attachments', 'clipboard.png');
    fs.mkdirSync(path.dirname(imagePath), { recursive: true });
    fs.copyFileSync(path.join(project, 'src-tauri/icons/icon.png'), imagePath);
    selected.sessionLogs.push({
      id: legacyId, role: 'user', timestamp: '', content: legacyMessage, cancelledBeforeStart: true,
      images: [{ id: 'legacy-image', name: 'clipboard.png', savedPath: imagePath }],
    });
    workspace.workspaceSaveVersion++;
    fs.writeFileSync(stateFile, JSON.stringify(workspace));

    const legacyPage = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    await legacyPage.goto(base);
    const unsentTurn = legacyPage.locator(`[data-turn-id="${legacyId}"]`);
    await unsentTurn.getByText('停止時に未送信').waitFor();
    const retryButton = unsentTurn.getByRole('button', { name: '通常送信で再送' });
    await retryButton.scrollIntoViewIfNeeded();
    if (process.env.CHIASMA_TEST_DELIVERY_SCREENSHOT) await legacyPage.screenshot({ path: process.env.CHIASMA_TEST_DELIVERY_SCREENSHOT });
    const legacyCalls = () => calls().filter((call) => call.message === legacyMessage);
    assert.equal(legacyCalls().length, 0);
    await retryButton.evaluate((button) => { button.click(); button.click(); });
    await unsentTurn.getByText(received(legacyMessage), { exact: true }).waitFor();
    assert.equal(legacyCalls().length, 1);
    const args = legacyCalls()[0].args;
    assert.equal(args[args.indexOf('-i') + 1], imagePath);
    assert.equal(savedRuns().at(-1).status, 'paused');
    console.log('PASS a legacy unsent turn stays unsent until an explicit retry and delivers its original attachment once');

  } catch (error) {
    if (browser && screenshot) {
      const diagnosticPage = browser.contexts().flatMap((context) => context.pages())[0];
      if (diagnosticPage) await diagnosticPage.screenshot({ path: screenshot.replace(/\.png$/, '-error.png') });
    }
    if (fs.existsSync(bridgeLog)) console.error(fs.readFileSync(bridgeLog, 'utf8'));
    if (fs.existsSync(traceFile)) {
      const recent = fs.readFileSync(traceFile, 'utf8').trim().split('\n').filter(Boolean).slice(-6).map(JSON.parse);
      console.error('Recent fixture calls:', recent.map((c) => [c.phase, c.prompt.slice(-160)]));
    }
    if (fs.existsSync(stateFile)) {
      const workspace = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
      const current = workspace.quickSessions?.find((s) => s.id === workspace.uiSessionState?.selectedQuickId);
      console.error('Recent session entries:', current?.status, current?.sessionLogs?.slice(-12).map((l) =>
        [l.role, l.eventKind, l.content.slice(-90), l.queuedTurn ? 'queued' : l.turnId]));
    }
    throw error;
  } finally {
    await browser?.close();
    if (bridge?.pid && bridge.exitCode === null && bridge.signalCode === null) {
      const closed = once(bridge, 'exit');
      bridge.kill();
      await closed;
    }
    fs.rmSync(root, { recursive: true, force: true });
  }
}

const main = process.argv[2] === '--mock-codex' ? fakeCodex(process.argv.slice(3)) : verify();
main.catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
