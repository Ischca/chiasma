#!/usr/bin/env node
// Launches the Chiasma bridge (`--server-only`) for headless UI verification in a fully isolated sandbox.
//
// Why: the bridge picks the active repository from its cwd, and a linked worktree resolves back to the
// main checkout. Starting it from the repo or a worktree (or with the parent session's inherited
// `CHIASMA_*` env) writes test sessions into the real `.chiasma/workspace-state.json`.
// This helper always uses a fresh temp repo as cwd, a fresh temp HOME / CHIASMA_HOME_DIR, strips every
// inherited `CHIASMA_*` variable, and serves a freshly bundled UI from a temp dist dir.
//
// CLI:  node scripts/isolated-ui-bridge.cjs [--seed-state <file>] [--port <N>] [--keep]
//       Prints CHIASMA_QA_* lines, then runs until Ctrl-C / SIGTERM and removes the sandbox.
// API:  const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');
//       const qa = await startIsolatedBridge({ seedState, env }); ... await qa.stop();
// Overrides: CHIASMA_TEST_BINARY (bridge binary), CHIASMA_TEST_ESBUILD (esbuild binary).
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const project = path.resolve(__dirname, '..');
const SANDBOX_PREFIX = 'chiasma-qa-';
const BUILD_MANIFEST_PREFIX = Buffer.from('CHIASMA_BUILD_MANIFEST_DIR=');
const MAX_MANIFEST_PATH_BYTES = 4096;

function canonicalPath(targetPath) {
  const resolved = path.resolve(targetPath);
  try {
    return fs.realpathSync(resolved);
  } catch {
    return resolved;
  }
}

function detectMainCheckoutRoot(projectDir) {
  const worktreesMarker = `${path.sep}.worktrees${path.sep}`;
  if (projectDir.includes(worktreesMarker)) {
    return canonicalPath(projectDir.split(worktreesMarker)[0]);
  }
  const dotGit = path.join(projectDir, '.git');
  try {
    if (!fs.statSync(dotGit).isFile()) return null;
    const match = fs.readFileSync(dotGit, 'utf8').match(/^gitdir:\s*(.+)$/m);
    if (!match) return null;
    const gitDir = canonicalPath(path.resolve(projectDir, match[1].trim()));
    const wtSegment = `${path.sep}.git${path.sep}worktrees${path.sep}`;
    if (gitDir.includes(wtSegment)) {
      return canonicalPath(gitDir.split(wtSegment)[0]);
    }
  } catch {
    return null;
  }
  return null;
}

function readBinarySourceRoot(binaryPath) {
  const bytes = fs.readFileSync(binaryPath);
  let offset = 0;
  while (offset < bytes.length) {
    const start = bytes.indexOf(BUILD_MANIFEST_PREFIX, offset);
    if (start === -1) return null;
    const valueStart = start + BUILD_MANIFEST_PREFIX.length;
    const end = bytes.indexOf(0x0a, valueStart);
    if (end !== -1 && end > valueStart && end - valueStart <= MAX_MANIFEST_PATH_BYTES) {
      const manifestDir = bytes.subarray(valueStart, end).toString('utf8');
      if (path.isAbsolute(manifestDir) && !/[\x00-\x1f\x7f]/.test(manifestDir)) {
        return canonicalPath(path.dirname(manifestDir));
      }
    }
    offset = valueStart;
  }
  return null;
}

function buildGuidance(isWorktree) {
  if (isWorktree) {
    return (
      'Build a worktree-local binary first:\n' +
      '  CARGO_TARGET_DIR="$PWD/target" cargo build -p agent-kanban-desktop\n' +
      'or pass CHIASMA_TEST_BINARY=/path/to/agent-kanban-desktop built from this checkout.'
    );
  }
  return (
    'Build the debug bridge binary first:\n' +
    '  cargo build -p agent-kanban-desktop\n' +
    '(or `./scripts/build-macos-app.sh --debug --server-only`), or set CHIASMA_TEST_BINARY.'
  );
}

function resolveBinaryCandidates(projectDir, env) {
  const currentCheckout = canonicalPath(projectDir);
  const mainRoot = detectMainCheckoutRoot(projectDir);
  const isWorktree = Boolean(mainRoot && mainRoot !== currentCheckout);
  const explicit = env.CHIASMA_TEST_BINARY;
  if (explicit) {
    return { candidates: [path.resolve(explicit)], isWorktree, ignoredSharedTarget: null };
  }
  const localBinary = path.resolve(projectDir, 'target/debug/agent-kanban-desktop');
  const cargoTargetDir = env.CARGO_TARGET_DIR ? path.resolve(projectDir, env.CARGO_TARGET_DIR) : null;
  const cargoTargetBinary = cargoTargetDir
    ? path.join(cargoTargetDir, 'debug/agent-kanban-desktop')
    : null;
  const isMainSharedTarget = Boolean(
    isWorktree &&
      cargoTargetDir &&
      canonicalPath(cargoTargetDir) === canonicalPath(path.join(mainRoot, 'target')),
  );
  // Never fall back from a worktree to the main checkout's target/ or reuse an inherited
  // shared main CARGO_TARGET_DIR, which can hold stale binaries built from another checkout.
  const ordered = isMainSharedTarget ? [localBinary] : [cargoTargetBinary, localBinary];
  const seen = new Set();
  const candidates = ordered.filter((candidate) => {
    if (!candidate || seen.has(candidate)) return false;
    seen.add(candidate);
    return true;
  });
  return {
    candidates,
    isWorktree,
    ignoredSharedTarget: isMainSharedTarget ? canonicalPath(cargoTargetDir) : null,
  };
}

function resolveBinary(options = {}) {
  const projectDir = options.projectDir || project;
  const env = options.env || process.env;
  const currentCheckout = canonicalPath(projectDir);
  const { candidates, isWorktree, ignoredSharedTarget } = resolveBinaryCandidates(projectDir, env);
  const found = candidates.find((candidate) => fs.existsSync(candidate));
  if (!found) {
    const sharedNote = ignoredSharedTarget
      ? '\nIgnored shared main checkout CARGO_TARGET_DIR (' + ignoredSharedTarget + ') to avoid using another checkout\'s binary.'
      : '';
    throw new Error(
      'Bridge binary not found (tried: ' + candidates.join(', ') + ').' + sharedNote + '\n' + buildGuidance(isWorktree),
    );
  }
  let sourceRoot;
  try {
    sourceRoot = readBinarySourceRoot(found);
  } catch (error) {
    const code = error && error.code ? error.code : String(error);
    throw new Error(
      'Refusing to start bridge binary because its build source could not be read (' + code + '):\n' +
        '  binary:  ' + found + '\n' +
        '  current: ' + currentCheckout + '\n' +
        buildGuidance(isWorktree),
    );
  }
  if (!sourceRoot) {
    throw new Error(
      'Refusing to start bridge binary without build source metadata:\n' +
        '  binary:  ' + found + '\n' +
        '  current: ' + currentCheckout + '\n' +
        'Rebuild from this checkout so the build source can be verified.\n' +
        buildGuidance(isWorktree),
    );
  }
  if (sourceRoot !== currentCheckout) {
    throw new Error(
      'Refusing to start bridge binary built from another checkout:\n' +
        '  binary:   ' + found + '\n' +
        '  built in: ' + sourceRoot + '\n' +
        '  current:  ' + currentCheckout + '\n' +
        buildGuidance(isWorktree),
    );
  }
  return { binary: found, sourceRoot };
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

/** Environment for the bridge: inherited `CHIASMA_*` are dropped so nothing points at the parent session. */
function isolatedEnv({ home, repo, ui, port, extra }) {
  const inherited = Object.entries(process.env).filter(([key]) => !key.startsWith('CHIASMA_'));
  return {
    ...Object.fromEntries(inherited),
    HOME: home,
    CFFIXED_USER_HOME: home,
    CODEX_HOME: path.join(home, '.codex'),
    CHIASMA_HOME_DIR: path.join(home, '.chiasma'),
    CHIASMA_WORKSPACE_ROOT: repo,
    CHIASMA_DEV_PREVIEW: '1',
    CHIASMA_DIST_DIR: ui,
    CHIASMA_PORT: String(port),
    ...extra,
  };
}

function assertInsideSandbox(root, paths) {
  for (const [name, value] of Object.entries(paths)) {
    if (!path.resolve(value).startsWith(root + path.sep)) {
      throw new Error(`Refusing to start: ${name} (${value}) is outside the sandbox ${root}`);
    }
  }
}

function initRepo(repo) {
  fs.mkdirSync(path.join(repo, '.chiasma'), { recursive: true });
  const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
  git('init', '-qb', 'main');
  git('-c', 'core.hooksPath=/dev/null', '-c', 'user.name=Chiasma QA', '-c', 'user.email=qa@example.invalid',
    '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '-m', 'Chiasma QA fixture');
}

function bundleUi(ui) {
  fs.mkdirSync(ui, { recursive: true });
  execFileSync(process.env.CHIASMA_TEST_ESBUILD || path.join(project, 'node_modules/.bin/esbuild'),
    ['src/main.tsx', '--bundle', '--jsx=automatic', '--log-level=warning', '--outfile=' + path.join(ui, 'bundle.js')],
    { cwd: project, stdio: ['ignore', 'inherit', 'inherit'] });
  // esbuild emits bundle.css next to bundle.js from main.tsx's CSS imports (including styles/*.css).
  fs.writeFileSync(path.join(ui, 'index.html'), `<!doctype html>
<html lang="ja"><head><meta charset="utf-8"><link rel="stylesheet" href="/bundle.css"></head>
<body><div id="root"></div><script src="/bundle.js"></script></body></html>`);
}

async function waitForBridge(base, bridge, bridgeLog) {
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    if (bridge.exitCode !== null) break;
    try {
      if ((await fetch(base)).ok) return;
    } catch {
      // Not listening yet.
    }
    await delay(100);
  }
  const log = fs.existsSync(bridgeLog) ? fs.readFileSync(bridgeLog, 'utf8').slice(-2000) : '';
  throw new Error('Isolated bridge did not become ready at ' + base + '\n' + log);
}

/**
 * Starts an isolated bridge. Every path the bridge can write to (repo, HOME, CHIASMA_HOME_DIR, dist) lives
 * under one `chiasma-qa-*` temp root, which `stop()` removes unless `keep` is set.
 * @param {{ seedState?: object | string, env?: Record<string, string>, port?: number, keep?: boolean }} [options]
 */
async function startIsolatedBridge(options = {}) {
  const { binary, sourceRoot: binarySourceRoot } = resolveBinary();
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), SANDBOX_PREFIX)));
  const repo = path.join(root, 'repo');
  const home = path.join(root, 'home');
  const ui = path.join(root, 'ui');
  const bridgeLog = path.join(root, 'bridge.log');
  const stateFile = path.join(repo, '.chiasma', 'workspace-state.json');
  let bridge;
  const stop = async () => {
    if (bridge && bridge.exitCode === null && bridge.signalCode === null) {
      const exited = once(bridge, 'exit');
      bridge.kill('SIGTERM');
      const killTimer = setTimeout(() => bridge.kill('SIGKILL'), 5_000);
      await exited;
      clearTimeout(killTimer);
    }
    if (!options.keep) fs.rmSync(root, { recursive: true, force: true });
  };
  try {
    fs.mkdirSync(path.join(home, '.chiasma'), { recursive: true });
    initRepo(repo);
    if (options.seedState !== undefined) {
      const seed = typeof options.seedState === 'string'
        ? fs.readFileSync(options.seedState, 'utf8')
        : JSON.stringify(options.seedState);
      fs.writeFileSync(stateFile, seed);
    }
    bundleUi(ui);
    const port = options.port || await availablePort();
    const env = isolatedEnv({ home, repo, ui, port, extra: options.env || {} });
    assertInsideSandbox(root, {
      cwd: repo, HOME: env.HOME, CHIASMA_HOME_DIR: env.CHIASMA_HOME_DIR,
      CHIASMA_WORKSPACE_ROOT: env.CHIASMA_WORKSPACE_ROOT, CHIASMA_DIST_DIR: env.CHIASMA_DIST_DIR,
    });
    const log = fs.openSync(bridgeLog, 'w');
    try {
      bridge = spawn(binary, ['--server-only'], { cwd: repo, env, stdio: ['ignore', log, log] });
      bridge.on('error', (error) => fs.appendFileSync(bridgeLog, String(error) + '\n'));
    } finally {
      fs.closeSync(log);
    }
    const base = 'http://127.0.0.1:' + port;
    await waitForBridge(base, bridge, bridgeLog);
    return { root, repo, home, ui, port, base, stateFile, bridgeLog, binary, binarySourceRoot, bridge, stop };
  } catch (error) {
    await stop();
    throw error;
  }
}

function parseArgs(argv) {
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = () => {
      const next = argv[index + 1];
      if (next === undefined) throw new Error('Missing value for ' + arg);
      index += 1;
      return next;
    };
    if (arg === '--seed-state') options.seedState = path.resolve(value());
    else if (arg === '--port') options.port = Number(value());
    else if (arg === '--keep') options.keep = true;
    else if (arg === '-h' || arg === '--help') options.help = true;
    else throw new Error('Unknown option: ' + arg);
  }
  return options;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    console.log('Usage: node scripts/isolated-ui-bridge.cjs [--seed-state <workspace-state.json>] [--port <N>] [--keep]');
    return;
  }
  const qa = await startIsolatedBridge(options);
  console.log('CHIASMA_QA_BINARY=' + qa.binary);
  console.log('CHIASMA_QA_BINARY_SOURCE=' + qa.binarySourceRoot);
  console.log('CHIASMA_QA_URL=' + qa.base);
  console.log('CHIASMA_QA_ROOT=' + qa.root);
  console.log('CHIASMA_QA_REPO=' + qa.repo);
  console.log('CHIASMA_QA_STATE=' + qa.stateFile);
  console.log('CHIASMA_QA_LOG=' + qa.bridgeLog);
  console.log('[isolated-ui-bridge] Ready. Press Ctrl-C to stop' + (options.keep ? ' (sandbox is kept).' : ' and remove the sandbox.'));
  let stopping = false;
  const shutdown = async (code) => {
    if (stopping) return;
    stopping = true;
    await qa.stop();
    process.exit(code);
  };
  process.on('SIGINT', () => shutdown(0));
  process.on('SIGTERM', () => shutdown(0));
  qa.bridge.on('exit', (code) => {
    if (stopping) return;
    const log = fs.existsSync(qa.bridgeLog) ? fs.readFileSync(qa.bridgeLog, 'utf8').slice(-2000) : '';
    console.error('[isolated-ui-bridge] Bridge exited unexpectedly with code ' + code + '\n' + log);
    shutdown(code || 1);
  });
}

module.exports = { startIsolatedBridge, isolatedEnv, resolveBinary, readBinarySourceRoot };

if (require.main === module) {
  main().catch((error) => {
    console.error('[isolated-ui-bridge] ' + error.message);
    process.exit(1);
  });
}
