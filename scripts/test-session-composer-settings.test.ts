import { describe, expect, it } from "bun:test";
import { createDefaultExecutionConfig } from "../src/lib/modelCatalog";
import {
  MAX_SESSION_COMPOSER_SETTINGS,
  mergeSessionComposerSettings,
  migrateRowOverrides,
  parseSessionComposerSettings,
  pruneSessionComposerSettings,
  resolveSessionComposerSettings,
  toSessionSettingsKey,
  upsertSessionComposerSettings,
  type ComposerDefaults,
  type SessionComposerSettingsMap,
} from "../src/lib/sessionComposerSettings";

const defaults: ComposerDefaults = {
  executionConfig: createDefaultExecutionConfig({ mode: "orchestrator" }),
  goalMode: true,
  approvalMode: "ask_permission",
};
const stored = createDefaultExecutionConfig({
  standard: { agent: "codex", modelId: "gpt-5.4", effort: "low" },
});

describe("resolveSessionComposerSettings priority", () => {
  it("prefers the stored entry", () => {
    const entry = { executionConfig: stored, goalMode: false, approvalMode: "plan_only" as const, updatedAt: 1 };
    const out = resolveSessionComposerSettings(entry, { agent: "claude_code", modelId: "x", effort: "high" }, defaults);
    expect(out.executionConfig).toBe(stored);
    expect(out.approvalMode).toBe("plan_only");
  });

  it("keeps orchestrator mode, planner/subagent and goalMode of a seeded entry", () => {
    const entry = { executionConfig: defaults.executionConfig, goalMode: true, approvalMode: "ask_permission" as const, updatedAt: 1 };
    const out = resolveSessionComposerSettings(entry, { agent: "codex", modelId: "gpt-5.4", effort: "low" }, defaults);
    expect(out.executionConfig.mode).toBe("orchestrator");
    expect(out.executionConfig.orchestrator).toEqual(defaults.executionConfig.orchestrator);
    expect(out.executionConfig.subagent).toEqual(defaults.executionConfig.subagent);
    expect(out.goalMode).toBe(true);
  });

  it("falls back to the session's last-run model in standard mode without goal", () => {
    const out = resolveSessionComposerSettings(undefined, { agent: "codex", modelId: "gpt-5.4", effort: "low" }, defaults);
    expect(out.executionConfig.mode).toBe("standard");
    expect(out.executionConfig.standard).toEqual({ agent: "codex", modelId: "gpt-5.4", effort: "low" });
    expect(out.executionConfig.orchestrator).toEqual(defaults.executionConfig.orchestrator);
    expect(out.executionConfig.subagent).toEqual(defaults.executionConfig.subagent);
    expect(out.goalMode).toBe(false);
    expect(out.approvalMode).toBe("ask_permission");
  });

  it("uses global defaults when nothing is known", () => {
    expect(resolveSessionComposerSettings(undefined, undefined, defaults)).toEqual(defaults);
  });
});

describe("upsert, cap and prune", () => {
  it("strips quick:/sub: prefixes", () => {
    expect(toSessionSettingsKey("quick:abc")).toBe("abc");
    expect(toSessionSettingsKey("sub:abc")).toBe("abc");
    expect(toSessionSettingsKey("abc")).toBe("abc");
    const map = upsertSessionComposerSettings({}, "quick:abc", defaults, 5);
    expect(Object.keys(map)).toEqual(["abc"]);
  });

  it("is a no-op when nothing changed", () => {
    const map = upsertSessionComposerSettings({}, "a", defaults, 1);
    expect(upsertSessionComposerSettings(map, "a", defaults, 2)).toBe(map);
  });

  it("keeps only the newest entries over the cap", () => {
    let map: SessionComposerSettingsMap = {};
    for (let i = 0; i < MAX_SESSION_COMPOSER_SETTINGS + 5; i++) {
      map = upsertSessionComposerSettings(map, `s${i}`, { ...defaults, goalMode: i % 2 === 0 }, i + 1);
    }
    expect(Object.keys(map)).toHaveLength(MAX_SESSION_COMPOSER_SETTINGS);
    expect(map["s0"]).toBeUndefined();
    expect(map[`s${MAX_SESSION_COMPOSER_SETTINGS + 4}`]).toBeDefined();
  });

  it("drops entries for sessions that no longer exist", () => {
    let map = upsertSessionComposerSettings({}, "a", defaults, 1);
    map = upsertSessionComposerSettings(map, "b", defaults, 2);
    expect(Object.keys(pruneSessionComposerSettings(map, new Set(["b"])))).toEqual(["b"]);
  });

  it("merge keeps the newer entry", () => {
    const a = upsertSessionComposerSettings({}, "a", defaults, 10);
    const old = { a: { ...a["a"]!, goalMode: false, updatedAt: 1 } };
    expect(mergeSessionComposerSettings(a, old)["a"]!.goalMode).toBe(true);
  });
});

describe("restore type guard", () => {
  it("accepts valid entries and rejects malformed ones", () => {
    const parsed = parseSessionComposerSettings({
      ok: { executionConfig: stored, goalMode: true, approvalMode: "plan_only", updatedAt: 3 },
      badConfig: { executionConfig: { mode: "standard" }, goalMode: false, approvalMode: "auto_approve", updatedAt: 1 },
      notRecord: "x",
      badMode: { executionConfig: { ...stored, mode: "weird" }, updatedAt: 1 },
    });
    expect(Object.keys(parsed)).toEqual(["ok"]);
    expect(parsed["ok"]!.approvalMode).toBe("plan_only");
    expect(parsed["ok"]!.goalMode).toBe(true);
  });

  it("normalizes unknown approval, goal-with-orchestrator and missing updatedAt", () => {
    const parsed = parseSessionComposerSettings({
      a: { executionConfig: { ...stored, mode: "orchestrator" }, goalMode: true, approvalMode: "nope" },
    });
    expect(parsed["a"]).toMatchObject({ approvalMode: "auto_approve", goalMode: false, updatedAt: 0 });
  });

  it("returns an empty map for non-objects", () => {
    expect(parseSessionComposerSettings(null)).toEqual({});
    expect(parseSessionComposerSettings([1])).toEqual({});
  });
});

describe("legacy row override migration", () => {
  it("moves agent/model overrides into entries without overwriting existing ones", () => {
    const existing = upsertSessionComposerSettings({}, "keep", defaults, 9);
    const out = migrateRowOverrides(
      existing,
      { r1: "codex", keep: "codex", bad: "nope" },
      { r1: { modelId: "gpt-5.4", effort: "low" }, r2: { modelId: "m2", effort: "high" }, bad: { modelId: 3 } },
      defaults
    );
    expect(out["keep"]).toBe(existing["keep"]);
    expect(out["r1"]!.executionConfig.standard).toEqual({ agent: "codex", modelId: "gpt-5.4", effort: "low" });
    expect(out["r1"]!.executionConfig.mode).toBe("standard");
    expect(out["r2"]!.executionConfig.standard.modelId).toBe("m2");
    expect(out["bad"]).toBeUndefined();
  });
});
