import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const SCRIPT_PATH = resolve(import.meta.dir, "verify-release-tag.sh");

interface CmdResult {
  status: number;
  stdout: string;
  stderr: string;
}

function runCmd(
  cmd: string,
  args: string[],
  env: Record<string, string | undefined>
): CmdResult {
  const res = spawnSync(cmd, args, {
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
  return {
    status: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.stderr ?? "",
  };
}

describe("verify-release-tag.sh", () => {
  let rootDir = "";
  let homeDir = "";
  let remoteDir = "";
  let clientDir = "";
  let maintPubPath = "";
  let maintFp = "";
  let otherPubPath = "";
  let allowedSignersPath = "";
  let bothAllowedSignersPath = "";
  let revocationPath = "";
  let releaseCommitSha = "";
  let validTagOid = "";
  let isolatedEnv: Record<string, string> = {};

  beforeAll(() => {
    rootDir = mkdtempSync(join(tmpdir(), "chiasma-verify-tag-test-"));
    homeDir = join(rootDir, "home");
    remoteDir = join(rootDir, "remote.git");
    const workDir = join(rootDir, "work");
    clientDir = join(rootDir, "client");
    isolatedEnv = { HOME: homeDir };

    spawnSync("mkdir", ["-p", homeDir]);

    const maintKeyPath = join(rootDir, "maint_key");
    const otherKeyPath = join(rootDir, "other_key");
    maintPubPath = `${maintKeyPath}.pub`;
    otherPubPath = `${otherKeyPath}.pub`;

    expect(
      runCmd("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "maint@test", "-f", maintKeyPath], isolatedEnv).status
    ).toBe(0);
    expect(
      runCmd("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "other@test", "-f", otherKeyPath], isolatedEnv).status
    ).toBe(0);

    const fpOut = runCmd("ssh-keygen", ["-lf", maintPubPath], isolatedEnv);
    expect(fpOut.status).toBe(0);
    maintFp = fpOut.stdout.trim().split(/\s+/)[1] ?? "";
    expect(maintFp.startsWith("SHA256:")).toBe(true);

    const maintPub = readFileSync(maintPubPath, "utf8").trim();
    const otherPub = readFileSync(otherPubPath, "utf8").trim();

    allowedSignersPath = join(rootDir, "verified_allowed_signers");
    writeFileSync(allowedSignersPath, `maint@test ${maintPub}\n`);

    bothAllowedSignersPath = join(rootDir, "both_allowed_signers");
    writeFileSync(
      bothAllowedSignersPath,
      `maint@test ${maintPub}\nother@test ${otherPub}\n`
    );

    revocationPath = join(rootDir, "revoked_keys");
    writeFileSync(revocationPath, `${otherPub}\n`);

    expect(runCmd("git", ["init", "-q", "--bare", "-b", "main", remoteDir], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["init", "-q", "-b", "main", workDir], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["-C", workDir, "config", "user.name", "Maintainer"], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["-C", workDir, "config", "user.email", "maint@test"], isolatedEnv).status).toBe(0);

    writeFileSync(join(workDir, "README.md"), "release\n");
    expect(runCmd("git", ["-C", workDir, "add", "README.md"], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["-C", workDir, "commit", "-q", "-m", "release commit"], isolatedEnv).status).toBe(0);
    releaseCommitSha = runCmd("git", ["-C", workDir, "rev-parse", "HEAD"], isolatedEnv).stdout.trim();

    // 1. Valid signed tag
    expect(
      runCmd(
        "git",
        ["-C", workDir, "-c", "gpg.format=ssh", "-c", `user.signingkey=${maintKeyPath}`, "tag", "-s", "v0.1.0", "-m", "v0.1.0"],
        isolatedEnv
      ).status
    ).toBe(0);
    validTagOid = runCmd("git", ["-C", workDir, "rev-parse", "refs/tags/v0.1.0^{tag}"], isolatedEnv).stdout.trim();

    // 1b. Renamed tag pointing to v0.1.0's signed tag object (tag name mismatch attack)
    expect(runCmd("git", ["-C", workDir, "update-ref", "refs/tags/v0.2.0", validTagOid], isolatedEnv).status).toBe(0);

    // 2. Tag signed by another key
    expect(
      runCmd(
        "git",
        ["-C", workDir, "-c", "gpg.format=ssh", "-c", `user.signingkey=${otherKeyPath}`, "tag", "-s", "v0.1.0-other", "-m", "other"],
        isolatedEnv
      ).status
    ).toBe(0);

    // 2b. Remote tag signed by another key that conflicts with an existing local tag
    expect(
      runCmd(
        "git",
        ["-C", workDir, "-c", "gpg.format=ssh", "-c", `user.signingkey=${otherKeyPath}`, "tag", "-s", "v0.1.0-conflict", "-m", "remote evil conflict"],
        isolatedEnv
      ).status
    ).toBe(0);

    // 3. Unsigned annotated tag and lightweight tag
    expect(runCmd("git", ["-C", workDir, "tag", "-a", "v0.1.0-unsigned-ann", "-m", "unsigned"], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["-C", workDir, "tag", "v0.1.0-lightweight"], isolatedEnv).status).toBe(0);

    expect(runCmd("git", ["-C", workDir, "push", "-q", remoteDir, "main", "--tags"], isolatedEnv).status).toBe(0);
    expect(runCmd("git", ["clone", "-q", remoteDir, clientDir], isolatedEnv).status).toBe(0);
  });

  afterAll(() => {
    if (rootDir) {
      rmSync(rootDir, { recursive: true, force: true });
    }
  });

  it("verifies a valid SSH-signed tag via --public-key and prints target commit SHA", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).toBe(0);
    expect(res.stdout).toContain("VERIFIED_TAG=v0.1.0");
    expect(res.stdout).toContain(`VERIFIED_TAG_OID=${validTagOid}`);
    expect(res.stdout).toContain(`VERIFIED_COMMIT=${releaseCommitSha}`);
    expect(res.stdout).toContain(`VERIFIED_FINGERPRINT=${maintFp}`);
    expect(res.stdout).toContain(`checkout ${releaseCommitSha}`);
    const leftoverRefs = runCmd("git", ["-C", clientDir, "for-each-ref", "refs/chiasma-verify/"], isolatedEnv).stdout.trim();
    expect(leftoverRefs).toBe("");
  });

  it("verifies a valid SSH-signed tag via --allowed-signers with matching fingerprint", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0",
        "--allowed-signers",
        allowedSignersPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).toBe(0);
    expect(res.stdout).toContain(`VERIFIED_COMMIT=${releaseCommitSha}`);
  });

  it("rejects verification when --expected-fingerprint is omitted (no trust from key file alone)", () => {
    const res = runCmd(
      SCRIPT_PATH,
      ["--repo", clientDir, "--tag", "v0.1.0", "--public-key", maintPubPath],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(res.stderr).toContain("--expected-fingerprint is required");
  });

  it("rejects verification when public key fingerprint does not match expected fingerprint", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0",
        "--public-key",
        otherPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(res.stderr).toContain("fingerprint mismatch");
  });

  it("rejects unsigned annotated and lightweight tags", () => {
    const annRes = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0-unsigned-ann",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(annRes.status).not.toBe(0);

    const lightRes = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0-lightweight",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(lightRes.status).not.toBe(0);
  });

  it("rejects a tag signed by another key even if both keys appear in allowed_signers", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0-other",
        "--allowed-signers",
        bothAllowedSignersPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
  });

  it("rejects a tag signed by a revoked key listed in --revocation-file", () => {
    const maintRevocation = join(rootDir, "maint_revoked_keys");
    writeFileSync(maintRevocation, readFileSync(maintPubPath, "utf8"));

    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
        "--revocation-file",
        maintRevocation,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
  });

  it("rejects when git fetch --tags fails", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--remote",
        "nonexistent-remote",
        "--tag",
        "v0.1.0",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(res.stderr).toContain("does not exist on remote");
  });

  it("rejects invalid tag names with refs/ prefix or revision suffixes", () => {
    for (const badTag of ["refs/tags/v0.1.0", "v0.1.0^{commit}", "v0.1.0..main", "-v0.1.0", "v0.1.0 bad"]) {
      const res = runCmd(
        SCRIPT_PATH,
        [
          "--repo",
          clientDir,
          "--no-fetch",
          "--tag",
          badTag,
          "--public-key",
          maintPubPath,
          "--expected-fingerprint",
          maintFp,
        ],
        isolatedEnv
      );
      expect(res.status).not.toBe(0);
    }
  });

  it("rejects a tag whose signed tag object name does not match the requested --tag", () => {
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.2.0",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(res.stderr).toContain("Signed tag name mismatch");
  });

  it("rejects a locally created signed tag that does not exist on the remote during normal fetch", () => {
    expect(
      runCmd("git", ["-C", clientDir, "update-ref", "refs/tags/v0.1.0-local-only", validTagOid], isolatedEnv).status
    ).toBe(0);
    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0-local-only",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(res.stderr).toContain("does not exist on remote");
  });

  it("does not overwrite existing local tag or HEAD when remote tag verification fails, and cleans up temp refs", () => {
    // Point local refs/tags/v0.1.0-conflict to the valid maintainer tag object
    expect(runCmd("git", ["-C", clientDir, "update-ref", "refs/tags/v0.1.0-conflict", validTagOid], isolatedEnv).status).toBe(0);
    const originalHead = runCmd("git", ["-C", clientDir, "rev-parse", "HEAD"], isolatedEnv).stdout.trim();

    const res = runCmd(
      SCRIPT_PATH,
      [
        "--repo",
        clientDir,
        "--tag",
        "v0.1.0-conflict",
        "--public-key",
        maintPubPath,
        "--expected-fingerprint",
        maintFp,
      ],
      isolatedEnv
    );
    expect(res.status).not.toBe(0);
    expect(runCmd("git", ["-C", clientDir, "rev-parse", "refs/tags/v0.1.0-conflict"], isolatedEnv).stdout.trim()).toBe(validTagOid);
    expect(runCmd("git", ["-C", clientDir, "rev-parse", "HEAD"], isolatedEnv).stdout.trim()).toBe(originalHead);
    expect(runCmd("git", ["-C", clientDir, "for-each-ref", "refs/chiasma-verify/"], isolatedEnv).stdout.trim()).toBe("");
  });
});
