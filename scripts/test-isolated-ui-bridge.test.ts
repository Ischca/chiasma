import { afterEach, describe, expect, it } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const {
  isolatedEnv,
  parseBuildInfo,
  resolveBinary,
} = require("./isolated-ui-bridge.cjs") as {
  isolatedEnv: (args: {
    home: string;
    repo: string;
    ui: string;
    port: number;
    mockBinDir?: string;
    extra?: Record<string, string>;
  }) => Record<string, string>;
  parseBuildInfo: (stdout: string) => { sourceRoot: string; manifestDir: string | null } | null;
  resolveBinary: (options?: {
    projectRoot?: string;
    binary?: string;
    cargoTargetDir?: string;
    inspectOrigin?: (binary: string) => {
      sourceRoot: string | null;
      manifestDir: string | null;
      error: string | null;
    };
  }) => string;
};

const tempRoots: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));
  tempRoots.push(dir);
  return dir;
}

function writeFakeBinary(filePath: string, sourceRoot: string | null): string {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const script = sourceRoot
    ? `#!/bin/sh\necho '${JSON.stringify({ manifestDir: path.join(sourceRoot, "src-tauri"), sourceRoot })}'\n`
    : "#!/bin/sh\necho 'Detected Local Agent Toolchains:'\n";
  fs.writeFileSync(filePath, script, { mode: 0o755 });
  return filePath;
}

afterEach(() => {
  while (tempRoots.length > 0) {
    const dir = tempRoots.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("isolated-ui-bridge binary resolution", () => {
  it("does not silently fall back to the main checkout target/debug from a worktree", () => {
    const root = makeTempDir("chiasma-qa-resolve-");
    const mainTargetBin = writeFakeBinary(
      path.join(root, "target/debug/agent-kanban-desktop"),
      root
    );
    const worktreeRoot = path.join(root, ".worktrees/session-test");
    fs.mkdirSync(worktreeRoot, { recursive: true });

    expect(fs.existsSync(mainTargetBin)).toBe(true);
    expect(() =>
      resolveBinary({
        projectRoot: worktreeRoot,
        binary: "",
        cargoTargetDir: "",
      })
    ).toThrow(/Bridge binary not found.*CARGO_TARGET_DIR="\$PWD\/target" cargo build -p agent-kanban-desktop/);
  });

  it("refuses a shared CARGO_TARGET_DIR binary built from a different checkout", () => {
    const root = makeTempDir("chiasma-qa-mismatch-");
    const sharedTarget = path.join(root, "target");
    writeFakeBinary(path.join(sharedTarget, "debug/agent-kanban-desktop"), root);
    const worktreeRoot = path.join(root, ".worktrees/session-test");
    fs.mkdirSync(worktreeRoot, { recursive: true });

    expect(() =>
      resolveBinary({
        projectRoot: worktreeRoot,
        binary: "",
        cargoTargetDir: sharedTarget,
      })
    ).toThrow(/Refusing to start bridge binary built from a different or unverified checkout/);
  });

  it("refuses an older binary that lacks --build-info metadata", () => {
    const root = makeTempDir("chiasma-qa-legacy-");
    const worktreeRoot = path.join(root, ".worktrees/session-test");
    fs.mkdirSync(worktreeRoot, { recursive: true });
    writeFakeBinary(path.join(worktreeRoot, "target/debug/agent-kanban-desktop"), null);

    expect(() =>
      resolveBinary({
        projectRoot: worktreeRoot,
        binary: "",
        cargoTargetDir: "",
      })
    ).toThrow(/missing --build-info metadata/);
  });

  it("prefers the worktree binary even when CARGO_TARGET_DIR points to a foreign binary", () => {
    const root = makeTempDir("chiasma-qa-prefer-wt-");
    const sharedTarget = path.join(root, "target");
    writeFakeBinary(path.join(sharedTarget, "debug/agent-kanban-desktop"), root);
    const worktreeRoot = path.join(root, ".worktrees/session-test");
    fs.mkdirSync(worktreeRoot, { recursive: true });
    const wtBin = writeFakeBinary(
      path.join(worktreeRoot, "target/debug/agent-kanban-desktop"),
      worktreeRoot
    );

    const resolved = resolveBinary({
      projectRoot: worktreeRoot,
      binary: "",
      cargoTargetDir: sharedTarget,
    });
    expect(resolved).toBe(wtBin);
  });

  it("parses --build-info JSON lines and ignores non-JSON output", () => {
    expect(parseBuildInfo("Detected Local Agent Toolchains:\n")).toBeNull();
    expect(
      parseBuildInfo('{"manifestDir":"/repo/src-tauri","sourceRoot":"/repo"}\n')
    ).toEqual({
      manifestDir: "/repo/src-tauri",
      sourceRoot: "/repo",
    });
  });
});

describe("isolated-ui-bridge isolatedEnv", () => {
  it("pins CHIASMA_AGENT_BIN_DIR and prepends mockBinDir to PATH", () => {
    const env = isolatedEnv({
      home: "/tmp/qa/home",
      repo: "/tmp/qa/repo",
      ui: "/tmp/qa/ui",
      port: 43999,
      mockBinDir: "/tmp/qa/mock-bin",
      extra: { PATH: "/usr/bin:/bin" },
    });

    expect(env.CHIASMA_AGENT_BIN_DIR).toBe("/tmp/qa/mock-bin");
    expect(env.PATH).toBe(`/tmp/qa/mock-bin${path.delimiter}/usr/bin:/bin`);
    expect(env.CHIASMA_WORKSPACE_ROOT).toBe("/tmp/qa/repo");
    expect(env.CHIASMA_HOME_DIR).toBe("/tmp/qa/home/.chiasma");
  });
});
