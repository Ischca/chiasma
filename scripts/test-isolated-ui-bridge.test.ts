import { afterEach, describe, expect, it } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const {
  readBinarySourceRoot,
  resolveBinary,
}: {
  readBinarySourceRoot: (binaryPath: string) => string | null;
  resolveBinary: (options?: {
    projectDir?: string;
    env?: Record<string, string | undefined>;
  }) => { binary: string; sourceRoot: string };
} = require("./isolated-ui-bridge.cjs");

const tempDirs: string[] = [];

function makeTempRoot(): string {
  const dir = fs.realpathSync(
    fs.mkdtempSync(path.join(os.tmpdir(), "chiasma-qa-bridge-test-"))
  );
  tempDirs.push(dir);
  return dir;
}

function writeFakeBinary(filePath: string, checkoutRoot?: string): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const prefix = Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x00, 0x01, 0x02]);
  const suffix = Buffer.from([0x00, 0xfe, 0xed]);
  const payload = checkoutRoot
    ? Buffer.concat([
        prefix,
        Buffer.from(
          `CHIASMA_BUILD_MANIFEST_DIR=${path.join(checkoutRoot, "src-tauri")}\n`
        ),
        suffix,
      ])
    : Buffer.concat([prefix, Buffer.from("legacy-binary-no-marker"), suffix]);
  fs.writeFileSync(filePath, payload, { mode: 0o755 });
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("readBinarySourceRoot", () => {
  it("extracts the checkout root from an embedded manifest marker", () => {
    const root = makeTempRoot();
    const checkout = path.join(root, "repo");
    fs.mkdirSync(checkout, { recursive: true });
    const bin = path.join(root, "bin/agent-kanban-desktop");
    writeFakeBinary(bin, checkout);

    expect(readBinarySourceRoot(bin)).toBe(checkout);
  });

  it("skips bogus prefix occurrences and finds the valid absolute path", () => {
    const root = makeTempRoot();
    const checkout = path.join(root, "repo");
    fs.mkdirSync(checkout, { recursive: true });
    const bin = path.join(root, "bin/agent-kanban-desktop");
    fs.mkdirSync(path.dirname(bin), { recursive: true });
    fs.writeFileSync(
      bin,
      Buffer.concat([
        Buffer.from("CHIASMA_BUILD_MANIFEST_DIR=relative/path\n"),
        Buffer.from("CHIASMA_BUILD_MANIFEST_DIR=\n"),
        Buffer.from(
          `CHIASMA_BUILD_MANIFEST_DIR=${path.join(checkout, "src-tauri")}\n`
        ),
      ])
    );

    expect(readBinarySourceRoot(bin)).toBe(checkout);
  });

  it("returns null for a binary without build metadata", () => {
    const root = makeTempRoot();
    const bin = path.join(root, "bin/agent-kanban-desktop");
    writeFakeBinary(bin);

    expect(readBinarySourceRoot(bin)).toBeNull();
  });
});

describe("resolveBinary", () => {
  it("does not fall back from a worktree to the main checkout target/", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    writeFakeBinary(path.join(main, "target/debug/agent-kanban-desktop"), main);

    expect(() => resolveBinary({ projectDir: worktree, env: {} })).toThrow(
      /Bridge binary not found[\s\S]*CARGO_TARGET_DIR="\$PWD\/target" cargo build -p agent-kanban-desktop/
    );
  });

  it("ignores an inherited shared main CARGO_TARGET_DIR in a worktree and guides local build", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    const mainTarget = path.join(main, "target");
    writeFakeBinary(path.join(mainTarget, "debug/agent-kanban-desktop"), main);

    expect(() =>
      resolveBinary({
        projectDir: worktree,
        env: { CARGO_TARGET_DIR: mainTarget },
      })
    ).toThrow(
      new RegExp(
        `Bridge binary not found[\\s\\S]*Ignored shared main checkout CARGO_TARGET_DIR \\(${mainTarget.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\)[\\s\\S]*CARGO_TARGET_DIR="\\$PWD\\/target"`
      )
    );
  });

  it("refuses a binary built from another checkout in a custom CARGO_TARGET_DIR", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    const customTarget = path.join(root, "custom-target");
    fs.mkdirSync(worktree, { recursive: true });
    writeFakeBinary(path.join(customTarget, "debug/agent-kanban-desktop"), main);

    expect(() =>
      resolveBinary({
        projectDir: worktree,
        env: { CARGO_TARGET_DIR: customTarget },
      })
    ).toThrow(
      new RegExp(
        `Refusing to start bridge binary built from another checkout:[\\s\\S]*built in: ${main.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}[\\s\\S]*current:  ${worktree.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}[\\s\\S]*CARGO_TARGET_DIR="\\$PWD\\/target"`
      )
    );
  });

  it("refuses a binary without build source metadata", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    writeFakeBinary(path.join(worktree, "target/debug/agent-kanban-desktop"));

    expect(() => resolveBinary({ projectDir: worktree, env: {} })).toThrow(
      /without build source metadata/
    );
  });

  it("prefers the worktree-local target over an inherited shared main CARGO_TARGET_DIR", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    writeFakeBinary(path.join(main, "target/debug/agent-kanban-desktop"), main);
    const localBin = path.join(worktree, "target/debug/agent-kanban-desktop");
    writeFakeBinary(localBin, worktree);

    const resolved = resolveBinary({
      projectDir: worktree,
      env: { CARGO_TARGET_DIR: path.join(main, "target") },
    });
    expect(resolved).toEqual({ binary: localBin, sourceRoot: worktree });
  });

  it("uses a custom worktree-specific CARGO_TARGET_DIR when built from this worktree", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    const customTarget = path.join(root, "custom-target");
    fs.mkdirSync(worktree, { recursive: true });
    const customBin = path.join(customTarget, "debug/agent-kanban-desktop");
    writeFakeBinary(customBin, worktree);

    const resolved = resolveBinary({
      projectDir: worktree,
      env: { CARGO_TARGET_DIR: customTarget },
    });
    expect(resolved).toEqual({ binary: customBin, sourceRoot: worktree });
  });

  it("accepts CHIASMA_TEST_BINARY built from this checkout and rejects another checkout", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    const goodBin = path.join(root, "explicit-good/agent-kanban-desktop");
    const badBin = path.join(root, "explicit-bad/agent-kanban-desktop");
    writeFakeBinary(goodBin, worktree);
    writeFakeBinary(badBin, main);

    expect(
      resolveBinary({
        projectDir: worktree,
        env: { CHIASMA_TEST_BINARY: goodBin },
      })
    ).toEqual({ binary: goodBin, sourceRoot: worktree });

    expect(() =>
      resolveBinary({
        projectDir: worktree,
        env: { CHIASMA_TEST_BINARY: badBin },
      })
    ).toThrow(/built from another checkout/);
  });

  it("detects a linked worktree outside .worktrees/ via its .git file", () => {
    const root = makeTempRoot();
    const main = path.join(root, "main-repo");
    const worktree = path.join(root, "external-wt");
    fs.mkdirSync(path.join(main, ".git/worktrees/external-wt"), {
      recursive: true,
    });
    fs.mkdirSync(worktree, { recursive: true });
    fs.writeFileSync(
      path.join(worktree, ".git"),
      `gitdir: ${path.join(main, ".git/worktrees/external-wt")}\n`
    );
    writeFakeBinary(path.join(main, "target/debug/agent-kanban-desktop"), main);
    const localBin = path.join(worktree, "target/debug/agent-kanban-desktop");
    writeFakeBinary(localBin, worktree);

    const resolved = resolveBinary({
      projectDir: worktree,
      env: { CARGO_TARGET_DIR: path.join(main, "target") },
    });
    expect(resolved).toEqual({ binary: localBin, sourceRoot: worktree });
  });

  it("detects when the main checkout target/ was overwritten by a worktree build", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    const mainBin = path.join(main, "target/debug/agent-kanban-desktop");
    writeFakeBinary(mainBin, worktree);

    expect(() => resolveBinary({ projectDir: main, env: {} })).toThrow(
      /built from another checkout/
    );
  });

  it("succeeds in the main checkout when the binary matches the main checkout", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    fs.mkdirSync(main, { recursive: true });
    const mainBin = path.join(main, "target/debug/agent-kanban-desktop");
    writeFakeBinary(mainBin, main);

    expect(resolveBinary({ projectDir: main, env: {} })).toEqual({
      binary: mainBin,
      sourceRoot: main,
    });
  });

  it("reports a readable error with build guidance when the binary cannot be read", () => {
    const root = makeTempRoot();
    const main = path.join(root, "repo");
    const worktree = path.join(main, ".worktrees/wt-a");
    fs.mkdirSync(worktree, { recursive: true });
    const unreadableDir = path.join(worktree, "target/debug/agent-kanban-desktop");
    fs.mkdirSync(unreadableDir, { recursive: true });

    expect(() => resolveBinary({ projectDir: worktree, env: {} })).toThrow(
      /build source could not be read \(EISDIR\)[\s\S]*CARGO_TARGET_DIR="\$PWD\/target"/
    );
  });
});
