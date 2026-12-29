#!/usr/bin/env node
// macOS only. Build the debug bridge with cargo build -p agent-kanban-desktop.
// Run with CHIASMA_TEST_BINARY (or CARGO_TARGET_DIR) if it is outside target/debug.
const assert = require('node:assert/strict');
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const objective = 'QA 二度の UI 更新をまたぐ実行';
const messages = ['QA 完了前に追加した発言', 'QA 完了後に追加した発言'];
const titles = ['QA 先行タスク', 'QA 後続タスク'];
const results = ['QA 先行 worker の結果', 'QA 後続 worker の結果'];
const review = 'QA すべてのタスクが完了';
const sessionId = 'qa-orchestrator-reload';

async function waitFor(label, check, timeout = 45000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const result = await check();
    if (result) return result;
    await delay(75);
  }
  throw Error('Timed out: ' + label);
}

async function mockCodex() {
  const [, , , command, ...args] = process.argv;
  if (command === '--version') return console.log('codex-cli 999.0.0');
  if (command !== 'exec') return;
  const prompt = args.at(-1);
  const phase = prompt.includes('サブタスクへ分解') ? 'plan'
    : prompt.includes('最終判定をJSONのみで返してください') ? 'review'
    : prompt.includes('担当 [implementer] ' + titles[0]) ? 'first'
    : prompt.includes('担当 [verifier] ' + titles[1]) ? 'second' : 'unexpected';
  const root = process.env.CHIASMA_TEST_FIXTURE;
  fs.appendFileSync(path.join(root, 'calls.jsonl'), JSON.stringify({ phase, pid: process.pid }) + '\n');
  assert.notEqual(phase, 'unexpected');
  const emit = (type, fields) => console.log(JSON.stringify({ type, ...fields }));
  emit('thread.started', { thread_id: 'qa-' + phase });
  assert.ok(prompt.includes(objective));
  let reply;
  if (phase === 'plan') {
    reply = JSON.stringify({
      summary: 'QA 実行計画',
      subtasks: titles.map((title, index) => ({
        title, role: index === 0 ? 'implementer' : 'verifier', prompt: '検証結果を報告する', after: [],
      })),
    });
  } else if (phase === 'review') {
    assert.ok(messages.every((text) => prompt.includes(text)));
    reply = JSON.stringify({ verdict: 'complete', summary: review });
  } else {
    await waitFor('release ' + phase, () => fs.existsSync(path.join(root, 'release-' + phase)), 120000);
    reply = results[phase === 'first' ? 0 : 1];
  }
  emit('item.completed', { item: { id: 'reply-' + phase, type: 'agent_message', text: reply } });
  emit('turn.completed', { usage: {} });
}

function driveWebView({ objective, messages, titles, results, review }) {
  const log = (message) => window.webkit.messageHandlers.agentKanbanNativeBrowser.postMessage({
    action: 'jsError', message: '[JOINT-QA] ' + message,
  });
  const query = (selector) => document.querySelector(selector);
  const all = (selector) => Array.from(document.querySelectorAll(selector));
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const wait = async (label, check) => {
    for (let attempt = 0; attempt < 500; attempt++) {
      const result = check();
      if (result) return result;
      await pause(75);
    }
    throw Error('Timed out: ' + label);
  };
  const texts = (selector) => all(selector).map((element) => element.textContent.trim());
  const userMessages = () => texts('.chat-user-bubble').filter((text) => [objective, ...messages].includes(text));
  const row = (title) => all('.subagent-pane-row').find((button) =>
    button.querySelector('.subagent-pane-row-title').textContent === title);
  const status = (title) => row(title)?.querySelector('.subagent-pane-state')?.textContent;
  const expectTasks = async (expected) => {
    if (!query('.subagent-pane-row')) {
      const open = await wait('subagent pane button', () => query('.chat-subagent-open'));
      open.click();
    }
    await wait('task states ' + expected, () => titles.every((title, index) => status(title) === expected[index]));
    const actualTitles = texts('.subagent-pane-row-title');
    if (
      actualTitles.length !== titles.length ||
      new Set(actualTitles).size !== titles.length ||
      !titles.every((title) => actualTitles.includes(title))
    ) {
      throw Error('Task order/duplicates: ' + JSON.stringify(actualTitles));
    }
  };
  const expectResult = async (index) => {
    row(titles[index]).click();
    const selector = '.subagent-pane-detail .subagent-pane-result p';
    await wait('worker result ' + index, () => texts(selector).includes(results[index]));
    if (texts(selector).filter((text) => text === results[index]).length !== 1) throw Error('Duplicate worker result');
  };
  const composer = () => query('textarea[aria-label="メッセージ"]');
  const submit = async (text) => {
    const target = await wait('composer', composer);
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(target, text);
    target.dispatchEvent(new Event('input', { bubbles: true }));
    const send = await wait('send', () => query('button[aria-label="送信"]:not(:disabled)'));
    send.click();
    await wait('submitted ' + text, () => userMessages().includes(text) && composer().value === '');
  };
  const expectMessages = (expected) => {
    if (JSON.stringify(userMessages()) !== JSON.stringify(expected)) throw Error('Message order/duplicates');
  };
  const drive = async () => {
    await wait('hydrated execution mode', () => query('button[aria-label^="実行設定とモデルを選択"].is-orchestrator'));
    if (window.qaRevision === 0) {
      await submit(objective);
      await expectTasks(['実行中', '未着手']);
      await submit(messages[0]);
      expectMessages([objective, messages[0]]);
      log('FIRST_VISIBLE');
    } else if (window.qaRevision === 1) {
      await wait('first message restored', () => userMessages().includes(messages[0]));
      expectMessages([objective, messages[0]]);
      await expectTasks(['実行中', '未着手']);
      log('FIRST_RELOADED');
      await expectTasks(['完了', '実行中']);
      await expectResult(0);
      await submit(messages[1]);
      expectMessages([objective, ...messages]);
      log('SECOND_VISIBLE');
    } else {
      await wait('both messages restored', () => userMessages().includes(messages[1]));
      expectMessages([objective, ...messages]);
      await expectTasks(['完了', '実行中']);
      await expectResult(0);
      log('SECOND_RELOADED');
      await expectTasks(['完了', '完了']);
      await expectResult(1);
      await wait('review rendered once', () => texts('.chat-assistant-body').filter((text) => text === review).length === 1);
      expectMessages([objective, ...messages]);
      log('COMPLETE');
    }
  };
  window.addEventListener('load', () => drive().catch((error) => log('FAIL ' + error.message)));
}

const quote = (value) => "'" + value.replaceAll("'", "'\\''") + "'";

async function verify() {
  assert.equal(process.platform, 'darwin');
  const project = path.resolve(__dirname, '..');
  const binary = path.resolve(process.env.CHIASMA_TEST_BINARY ||
    path.resolve(project, process.env.CARGO_TARGET_DIR || 'target', 'debug/agent-kanban-desktop'));
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-hot-reload-qa-')));
  const repo = path.join(root, 'repo');
  const userDir = path.join(root, 'user');
  const ui = path.join(root, 'ui');
  const fixtureBin = path.join(root, 'bin');
  const contents = path.join(root, 'Chiasma Hot Reload QA.app', 'Contents');
  const macos = path.join(contents, 'MacOS');
  const shell = path.join(macos, 'Chiasma');
  const bundle = path.join(ui, 'bundle.js');
  const stateFile = path.join(repo, '.chiasma', 'workspace-state.json');
  const runFile = path.join(repo, '.chiasma', 'orchestrator.json');
  const logFile = path.join(userDir, '.chiasma', 'logs', 'window-debug.log');
  const traceFile = path.join(root, 'calls.jsonl');
  const readLog = () => fs.existsSync(logFile) ? fs.readFileSync(logFile, 'utf8') : '';
  const read = (file) => JSON.parse(fs.readFileSync(file, 'utf8'));
  const calls = () => fs.readFileSync(traceFile, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse);
  const run = () => read(runFile)[0];
  const diskLogs = () => read(stateFile).quickSessions.find(({ id }) => id === sessionId).sessionLogs;
  const navigationCount = () => (readLog().match(/Main WebView didFinish navigation/g) || []).length;
  const phaseNames = () => calls().map(({ phase }) => phase);
  const advance = (phase) => fs.writeFileSync(path.join(root, 'release-' + phase), '');
  let app, bridgePid;
  const wait = (label, check) => waitFor(label, () => {
    const failure = readLog().split('\n').find((line) => line.includes('[JOINT-QA] FAIL'));
    if (failure) throw Error(failure);
    assert.equal(app.exitCode, null, 'QA app exited');
    return check();
  });
  const screen = (marker) => wait(marker, () => readLog().includes('[JOINT-QA] ' + marker));
  const reload = (revision) => fs.appendFileSync(bundle, '\nwindow.qaRevision = ' + revision + ';\n');
  try {
    for (const dir of [userDir, path.dirname(stateFile), ui, macos, fixtureBin, path.join(repo, 'src')]) {
      fs.mkdirSync(dir, { recursive: true });
    }
    const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
    git('init', '-qb', 'main');
    git('-c', 'core.hooksPath=/dev/null', '-c', 'user.name=QA', '-c', 'user.email=qa@example.invalid',
      '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-m', 'QA');
    fs.writeFileSync(path.join(repo, 'src/main.tsx'), '// Watch external bundle updates.\n');
    fs.writeFileSync(path.join(repo, 'Cargo.toml'), '');
    const bulk = Array.from({ length: 17 }, (_, index) => ({
      id: 'qa-bulk-' + index, role: 'assistant', timestamp: '', eventKind: 'tool_result',
      content: 'x'.repeat(1024 * 1024),
    }));
    const model = { agent: 'codex', modelId: 'gpt-6.2-sol', effort: 'low' };
    fs.writeFileSync(stateFile, JSON.stringify({
      workspaceRepository: repo, workspaceSaveVersion: 1, epics: [],
      quickSessions: [{
        id: sessionId, title: objective, agent: 'codex', status: 'idle', worktreeBranch: 'main',
        worktreePath: repo, worktreeMode: 'current_branch', dateGroup: '今日',
        pulseDigest: { conclusionLines: [], blockerReason: '', options: [] }, sessionLogs: bulk,
      }],
      autoLightweightSummarize: false, autoReflectionEnabled: false, notifyNeedsDecisionOnly: true,
      uiSessionState: {
        selectedQuickId: sessionId, centerMode: 'focus_card', approvalMode: 'auto',
        executionConfigVersion: Date.now(), executionConfig: {
          mode: 'orchestrator', standard: model, orchestrator: { planner: model, worker: model },
        },
      },
    }));
    fs.writeFileSync(traceFile, '');
    fs.writeFileSync(path.join(fixtureBin, 'codex'),
      '#!/bin/sh\nexec ' + quote(process.execPath) + ' ' + quote(__filename) + ' --mock-codex "$@"\n', { mode: 0o755 });
    fs.writeFileSync(path.join(macos, 'agent-kanban-desktop'),
      '#!/bin/sh\nexport PATH=' + quote(fixtureBin) + ':"$PATH"\nexec ' + quote(binary) + ' "$@"\n', { mode: 0o755 });
    execFileSync(process.env.CHIASMA_TEST_ESBUILD || path.join(project, 'node_modules/.bin/esbuild'),
      ['src/main.tsx', '--bundle', '--jsx=automatic', '--outfile=' + bundle], { cwd: project });
    fs.copyFileSync(path.join(project, 'src/styles.css'), path.join(ui, 'bundle.css'));
    reload(0);
    fs.writeFileSync(path.join(ui, 'index.html'),
      '<!doctype html><html lang="ja"><meta charset="utf-8"><link rel="stylesheet" href="/bundle.css">' +
      '<div id="root"></div><script>(' + driveWebView + ')(' +
      JSON.stringify({ objective, messages, titles, results, review }) + ');</script><script src="/bundle.js"></script>');
    fs.writeFileSync(path.join(contents, 'Info.plist'), '<?xml version="1.0"?><plist version="1.0"><dict>' +
      '<key>CFBundleIdentifier</key><string>dev.chiasma.hot-reload-qa.' + process.pid + '</string>' +
      '<key>CFBundleExecutable</key><string>Chiasma</string><key>CFBundlePackageType</key><string>APPL</string>' +
      '<key>CFBundleName</key><string>Chiasma Hot Reload QA</string></dict></plist>');
    execFileSync('swiftc', ['-module-cache-path', path.join(root, 'swift-cache'), '-framework', 'Cocoa',
      '-framework', 'WebKit', '-framework', 'Security', 'src-tauri/macos_window.swift', '-o', shell], { cwd: project });
    const socket = net.createServer().listen(0, '127.0.0.1');
    await once(socket, 'listening');
    const port = socket.address().port;
    await new Promise((resolve) => socket.close(resolve));
    const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('CHIASMA_')));
    Object.assign(env, {
      HOME: userDir, CFFIXED_USER_HOME: userDir, CODEX_HOME: path.join(userDir, '.codex'),
      CHIASMA_PORT: String(port), CHIASMA_DEV_PREVIEW: '1', CHIASMA_DEV_REPO_ROOT: repo,
      CHIASMA_WORKSPACE_ROOT: repo, CHIASMA_DIST_DIR: ui, CHIASMA_TEST_FIXTURE: root,
    });
    app = spawn(shell, [], { env, cwd: repo, stdio: ['ignore', 'ignore', 'inherit'] });
    bridgePid = Number(await wait('bridge PID', () => readLog().match(/Spawned backend server .* PID=(\d+) port=/)?.[1]));

    await screen('FIRST_VISIBLE');
    const original = run();
    assert.deepEqual(phaseNames(), ['plan', 'first']);
    reload(1);
    await screen('FIRST_RELOADED');
    assert.equal(navigationCount(), 2);
    assert.equal(run().worker_pid, original.worker_pid);
    assert.deepEqual(phaseNames(), ['plan', 'first']);
    const firstLog = diskLogs().find(({ content }) => content === messages[0]);
    assert.ok(firstLog?.id);
    console.log('PASS reload 1: first worker remains on PID %d, second remains pending', original.worker_pid);
    advance('first');

    await screen('SECOND_VISIBLE');
    assert.deepEqual(phaseNames(), ['plan', 'first', 'second']);
    const secondPid = run().worker_pid;
    reload(2);
    await screen('SECOND_RELOADED');
    assert.equal(navigationCount(), 3);
    assert.equal(run().worker_pid, secondPid);
    const savedBeforeCompletion = diskLogs();
    const firstResult = savedBeforeCompletion.find(({ content }) => content === results[0]);
    const secondLog = savedBeforeCompletion.find(({ content }) => content === messages[1]);
    assert.ok(firstResult?.id && secondLog?.id);
    assert.deepEqual(phaseNames(), ['plan', 'first', 'second']);
    console.log('PASS reload 2: first result visible, second worker remains on PID %d', secondPid);
    advance('second');

    await screen('COMPLETE');
    await wait('final state saved', () => diskLogs().some(({ content }) => content === results[1]) && run().status === 'complete');
    const saved = run();
    const logs = diskLogs();
    assert.equal(read(runFile).length, 1);
    assert.equal(saved.id, original.id);
    assert.equal(saved.review_summary, review);
    assert.deepEqual(saved.subtasks.map(({ title, status, summary }) => [title, status, summary]),
      titles.map((title, index) => [title, 'completed', results[index]]));
    const workers = saved.activity.filter(({ phase }) => phase === 'worker');
    assert.deepEqual(workers.map(({ pid, task_id }) => [pid, task_id]),
      saved.subtasks.map(({ id }, index) => [[original.worker_pid, secondPid][index], id]));
    workers.forEach(({ events }, index) => {
      assert.equal(events.filter(({ text }) => text === results[index]).length, 1);
    });
    const expectedOrder = [objective, messages[0], results[0], messages[1], results[1]];
    const savedConversation = logs.filter(({ content }) => expectedOrder.includes(content));
    assert.deepEqual(savedConversation.map(({ content }) => content), expectedOrder);
    assert.deepEqual(savedConversation.slice(1, 4).map(({ id }) => id), [firstLog.id, firstResult.id, secondLog.id]);
    assert.deepEqual(logs.filter(({ id }) => id.startsWith('qa-bulk-')), bulk);
    assert.deepEqual(phaseNames(), ['plan', 'first', 'second', 'review']);
    assert.equal(navigationCount(), 3);
    assert.equal((readLog().match(/external dist\/bundle\.js update detected/g) || []).length, 2);
    const bytes = fs.statSync(stateFile).size;
    assert.ok(bytes > 16 * 1024 * 1024);
    console.log('PASS persisted %d bytes, two ordered messages (%s, %s), two ordered worker results, one launch per phase',
      bytes, firstLog.id, secondLog.id);
  } catch (error) {
    console.error(readLog().split('\n').slice(-35).join('\n'));
    throw error;
  } finally {
    if (app?.exitCode === null && app.signalCode === null) {
      const exit = once(app, 'exit');
      app.kill();
      await Promise.race([exit, delay(1500)]);
    }
    const blockedWorkers = fs.existsSync(traceFile) ? calls().filter(({ phase }) =>
      (phase === 'first' || phase === 'second') && !fs.existsSync(path.join(root, 'release-' + phase))) : [];
    const pids = [...blockedWorkers.map(({ pid }) => pid), bridgePid].filter(Boolean);
    for (const pid of pids) {
      try { process.kill(pid, 'SIGTERM'); } catch (error) { if (error.code !== 'ESRCH') throw error; }
    }
    fs.rmSync(root, { recursive: true, force: true });
  }
}

(process.argv[2] === '--mock-codex' ? mockCodex() : verify()).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
