#!/usr/bin/env node
// Launches the Chiasma bridge (`--server-only`) for headless UI verification in a fully isolated sandbox.
//
// Why: the bridge picks the active repository from its cwd, and a linked worktree resolves back to the
// main checkout. Starting it from the repo or a worktree (or with the parent session's inherited
// `CHIASMA_*` env) writes test sessions into the real `.chiasma/workspace-state.json`.
// This helper always uses a fresh temp repo as cwd, a fresh temp HOME / CHIASMA_HOME_DIR, strips every
// inherited `CHIASMA_*` variable, pins agent CLIs to a mock directory via `CHIASMA_AGENT_BIN_DIR`,
// verifies that the bridge binary was built from this checkout, and serves a freshly bundled UI from a temp dist dir.
//
// CLI:  node scripts/isolated-ui-bridge.cjs [--seed-state <file>] [--mock-bin-dir <dir>] [--port <N>] [--keep]
//       Prints CHIASMA_QA_* lines, then runs until Ctrl-C / SIGTERM and removes the sandbox.
// API:  const { startIsolatedBridge } = require('./isolated-ui-bridge.cjs');
//       const qa = await startIsolatedBridge({ seedState, mockBinDir, env }); ... await qa.stop();
// Overrides: CHIASMA_TEST_BINARY (bridge binary), CHIASMA_TEST_ESBUILD (esbuild binary),
//            CHIASMA_QA_MOCK_BIN_DIR (directory containing mock claude / codex / agy scripts).
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const project = path.resolve(__dirname, '..');
const SANDBOX_PREFIX = 'chiasma-qa-';
const AGENT_TOOLCHAIN_IDS = new Set(['claude_code', 'codex', 'antigravity']);

function realPathOrResolve(targetPath) {
  const resolved = path.resolve(targetPath);
  try {
    return fs.realpathSync(resolved);
  } catch {
    return resolved;
  }
}

function isPathInsideDir(targetPath, dirPath) {
  const resolvedTarget = realPathOrResolve(targetPath);
  const resolvedDir = realPathOrResolve(dirPath);
  return resolvedTarget === resolvedDir || resolvedTarget.startsWith(resolvedDir + path.sep);
}

function buildHintCommand(projectRoot) {
  if (projectRoot.includes(`${path.sep}.worktrees${path.sep}`)) {
    return 'CARGO_TARGET_DIR="$PWD/target" cargo build -p agent-kanban-desktop';
  }
  return 'cargo build -p agent-kanban-desktop';
}

function parseBuildInfo(stdout) {
  for (const rawLine of String(stdout || '').split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line.startsWith('{')) continue;
    try {
      const parsed = JSON.parse(line);
      if (parsed && typeof parsed.sourceRoot === 'string' && parsed.sourceRoot.length > 0) {
        return {
          sourceRoot: parsed.sourceRoot,
          manifestDir: typeof parsed.manifestDir === 'string' ? parsed.manifestDir : null,
        };
      }
    } catch {
      // Ignore non-JSON lines emitted by older binaries running --probe.
    }
  }
  return null;
}

function inspectBinaryOrigin(binary) {
  const probeDir = fs.mkdtempSync(path.join(os.tmpdir(), 'chiasma-qa-probe-'));
  try {
    const inherited = Object.entries(process.env).filter(([key]) => !key.startsWith('CHIASMA_'));
    const probeEnv = {
      ...Object.fromEntries(inherited),
      HOME: probeDir,
      CFFIXED_USER_HOME: probeDir,
      CHIASMA_HOME_DIR: path.join(probeDir, '.chiasma'),
      CHIASMA_AGENT_BIN_DIR: path.join(probeDir, 'empty-bin'),
    };
    const stdout = execFileSync(binary, ['--build-info', '--probe'], {
      cwd: probeDir,
      env: probeEnv,
      timeout: 10_000,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const info = parseBuildInfo(stdout);
    return {
      sourceRoot: info ? info.sourceRoot : null,
      manifestDir: info ? info.manifestDir : null,
      error: null,
    };
  } catch (error) {
    return {
      sourceRoot: null,
      manifestDir: null,
      error: error instanceof Error ? error.message : String(error),
    };
  } finally {
    try {
      fs.rmSync(probeDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    } catch {
      // Best-effort cleanup for probe temp dir (older binaries may still flush background probes briefly).
    }
  }
}

function resolveBinary(options = {}) {
  const expectedRoot = realPathOrResolve(options.projectRoot || project);
  const explicit = options.binary !== undefined ? options.binary : process.env.CHIASMA_TEST_BINARY;
  const cargoTargetDir = options.cargoTargetDir !== undefined ? options.cargoTargetDir : process.env.CARGO_TARGET_DIR;
  const rawCandidates = explicit
    ? [explicit]
    : [
        path.join(expectedRoot, 'target/debug/agent-kanban-desktop'),
        cargoTargetDir && path.resolve(expectedRoot, cargoTargetDir, 'debug/agent-kanban-desktop'),
      ].filter(Boolean);

  const candidates = [];
  const seen = new Set();
  for (const raw of rawCandidates) {
    const resolved = path.resolve(raw);
    const dedupKey = realPathOrResolve(resolved);
    if (seen.has(dedupKey)) continue;
    seen.add(dedupKey);
    candidates.push(resolved);
  }

  const existing = candidates.filter((candidate) => fs.existsSync(candidate));
  if (existing.length === 0) {
    throw new Error(
      'Bridge binary not found (tried: ' + candidates.join(', ') +
      '). Build this checkout with `' + buildHintCommand(expectedRoot) + '` or set CHIASMA_TEST_BINARY.'
    );
  }

  const inspect = options.inspectOrigin || inspectBinaryOrigin;
  const mismatched = [];
  for (const candidate of existing) {
    const origin = inspect(candidate);
    if (origin && origin.sourceRoot && realPathOrResolve(origin.sourceRoot) === expectedRoot) {
      return candidate;
    }
    mismatched.push({
      candidate,
      sourceRoot: origin ? origin.sourceRoot : null,
      error: origin ? origin.error : null,
    });
  }

  const details = mismatched.map(({ candidate, sourceRoot, error }) => {
    if (sourceRoot) return `${candidate} (built from ${sourceRoot})`;
    if (error) return `${candidate} (build origin check failed: ${error})`;
    return `${candidate} (missing --build-info metadata; rebuild required)`;
  }).join('\n    ');
  throw new Error(
    `Refusing to start bridge binary built from a different or unverified checkout.\n` +
    `  expected checkout: ${expectedRoot}\n` +
    `  found binaries:\n    ${details}\n` +
    `Build this checkout first:\n  ${buildHintCommand(expectedRoot)}`
  );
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

function resolveMockBinDir(root, options = {}) {
  const raw = options.mockBinDir || options.env?.CHIASMA_AGENT_BIN_DIR || process.env.CHIASMA_QA_MOCK_BIN_DIR;
  if (raw) {
    const resolved = path.resolve(raw);
    if (!fs.existsSync(resolved) || !fs.statSync(resolved).isDirectory()) {
      throw new Error(`Mock toolchain directory does not exist or is not a directory: ${resolved}`);
    }
    return { dir: realPathOrResolve(resolved), explicit: true };
  }
  const fallbackDir = path.join(root, 'mock-bin');
  fs.mkdirSync(fallbackDir, { recursive: true });
  return { dir: realPathOrResolve(fallbackDir), explicit: false };
}

/** Environment for the bridge: inherited `CHIASMA_*` are dropped so nothing points at the parent session. */
function isolatedEnv({ home, repo, ui, port, mockBinDir, extra = {} }) {
  const inherited = Object.entries(process.env).filter(([key]) => !key.startsWith('CHIASMA_'));
  const basePath = extra.PATH !== undefined ? extra.PATH : (process.env.PATH || '');
  const nextPath = mockBinDir
    ? (basePath ? mockBinDir + path.delimiter + basePath : mockBinDir)
    : basePath;
  const env = {
    ...Object.fromEntries(inherited),
    HOME: home,
    CFFIXED_USER_HOME: home,
    CODEX_HOME: path.join(home, '.codex'),
    CLAUDE_CONFIG_DIR: path.join(home, '.claude'),
    CHIASMA_HOME_DIR: path.join(home, '.chiasma'),
    CHIASMA_WORKSPACE_ROOT: repo,
    CHIASMA_DEV_PREVIEW: '1',
    CHIASMA_DIST_DIR: ui,
    CHIASMA_PORT: String(port),
    ...extra,
    PATH: nextPath,
  };
  if (mockBinDir) {
    env.CHIASMA_AGENT_BIN_DIR = mockBinDir;
  }
  return env;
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
      const response = await fetch(base);
      if (response.ok) return await response.text();
    } catch {
      // Not listening yet.
    }
    await delay(100);
  }
  const log = fs.existsSync(bridgeLog) ? fs.readFileSync(bridgeLog, 'utf8').slice(-2000) : '';
  throw new Error('Isolated bridge did not become ready at ' + base + '\n' + log);
}

function extractAuthToken(html) {
  const match = String(html || '').match(/window\.__CHIASMA_AUTH_TOKEN__\s*=\s*"([^"]+)"/);
  return match ? match[1] : null;
}

async function assertIsolatedToolchains(base, html, mockBinDir) {
  const token = extractAuthToken(html);
  const headers = token ? { 'X-Chiasma-Token': token } : {};
  const res = await fetch(base + '/api/toolchains', { headers });
  if (!res.ok) {
    throw new Error(`Failed to verify isolated toolchains via GET /api/toolchains (HTTP ${res.status})`);
  }
  const payload = await res.json();
  const toolchains = Array.isArray(payload?.toolchains) ? payload.toolchains : [];
  for (const tc of toolchains) {
    if (!AGENT_TOOLCHAIN_IDS.has(tc?.id) || !tc.available) continue;
    const binPath = typeof tc.binary_path === 'string' ? tc.binary_path : '';
    if (!binPath || !isPathInsideDir(binPath, mockBinDir)) {
      throw new Error(
        `Refusing to run isolated bridge with real agent binary: ${tc.id} resolved to ` +
        `${binPath || '(empty)'} (expected inside ${mockBinDir}). ` +
        `Rebuild the bridge binary for this checkout or pass --mock-bin-dir <dir>.`
      );
    }
  }
  return toolchains;
}

/**
 * Starts an isolated bridge. Every path the bridge can write to (repo, HOME, CHIASMA_HOME_DIR, dist) lives
 * under one `chiasma-qa-*` temp root, which `stop()` removes unless `keep` is set.
 * Agent CLIs (`claude`, `codex`, `agy`) are pinned to `mockBinDir` (or an empty sandbox `mock-bin/` by default).
 * @param {{ seedState?: object | string, mockBinDir?: string, env?: Record<string, string>, port?: number, keep?: boolean }} [options]
 */
async function startIsolatedBridge(options = {}) {
  const binary = resolveBinary();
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
    const mockBin = resolveMockBinDir(root, options);
    initRepo(repo);
    if (options.seedState !== undefined) {
      const seed = typeof options.seedState === 'string'
        ? fs.readFileSync(options.seedState, 'utf8')
        : JSON.stringify(options.seedState);
      fs.writeFileSync(stateFile, seed);
    }
    if (typeof options.onBeforeStart === 'function') {
      await options.onBeforeStart({ root, repo, home, ui, stateFile });
    }
    bundleUi(ui);
    const port = options.port || await availablePort();
    const env = isolatedEnv({ home, repo, ui, port, mockBinDir: mockBin.dir, extra: options.env || {} });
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
    const html = await waitForBridge(base, bridge, bridgeLog);
    const toolchains = await assertIsolatedToolchains(base, html, mockBin.dir);
    return {
      root, repo, home, ui, port, base, binary,
      mockBinDir: mockBin.dir, toolchains, stateFile, bridgeLog, bridge, stop,
    };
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
    else if (arg === '--mock-bin-dir') options.mockBinDir = path.resolve(value());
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
    console.log(
      'Usage: node scripts/isolated-ui-bridge.cjs [--seed-state <workspace-state.json>] ' +
      '[--mock-bin-dir <dir>] [--port <N>] [--keep]'
    );
    return;
  }
  const qa = await startIsolatedBridge(options);
  console.log('CHIASMA_QA_URL=' + qa.base);
  console.log('CHIASMA_QA_BINARY=' + qa.binary);
  console.log('CHIASMA_QA_MOCK_BIN_DIR=' + qa.mockBinDir);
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

module.exports = {
  startIsolatedBridge,
  isolatedEnv,
  resolveBinary,
  inspectBinaryOrigin,
  parseBuildInfo,
  assertIsolatedToolchains,
};

if (require.main === module) {
  main().catch((error) => {
    console.error('[isolated-ui-bridge] ' + error.message);
    process.exit(1);
  });
}
