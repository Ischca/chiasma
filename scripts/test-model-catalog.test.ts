import { expect, test } from "bun:test";
import {
  getModelSpecById,
  inferModelSpecFromId,
  MASTER_MODEL_CATALOG,
  normalizeEffortForSpec,
  registerCustomModelId,
  setCustomModelIdsForCatalog,
  syncEnvironmentModelCatalog,
  toDynamicModelSpec,
  UNIFIED_MODEL_CATALOG,
} from "../src/lib/modelCatalog";

test("syncEnvironmentModelCatalog preserves canonical 2026 Claude/Codex/Gemini IDs without silent downgrade", () => {
  const envModels = [
    {
      id: "claude-opus-5-5",
      label: "Claude Opus 5.5",
      shortLabel: "Opus 5.5",
      agent: "claude_code",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "high",
      supportedInEnv: true,
      resolvedCliModel: "claude-opus-5-5",
    },
    {
      id: "claude-sonnet-5-5",
      label: "Claude Sonnet 5.5",
      shortLabel: "Sonnet 5.5",
      agent: "claude_code",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "medium",
      supportedInEnv: true,
      resolvedCliModel: "claude-sonnet-5-5",
    },
    {
      id: "claude-fable-5-1",
      label: "Claude Fable 5.1",
      shortLabel: "Fable 5.1",
      agent: "claude_code",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "high",
      supportedInEnv: true,
      resolvedCliModel: "claude-fable-5-1",
    },
    {
      id: "claude-haiku-5-5",
      label: "Claude Haiku 5.5",
      shortLabel: "Haiku 5.5",
      agent: "claude_code",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "low",
      supportedInEnv: true,
      resolvedCliModel: "claude-haiku-5-5",
    },
    {
      id: "gpt-6.3-astra",
      label: "GPT-6.3 Astra",
      shortLabel: "GPT-6.3 Astra",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
      defaultEffort: "xhigh",
      supportedInEnv: true,
    },
    {
      id: "gpt-6.2-astra",
      label: "GPT-6.2 Astra",
      shortLabel: "GPT-6.2 Astra",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
      defaultEffort: "xhigh",
      supportedInEnv: true,
    },
    {
      id: "gpt-6.2-sol",
      label: "GPT-6.2 Sol",
      shortLabel: "GPT-6.2 Sol",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
      defaultEffort: "high",
      supportedInEnv: true,
    },
    {
      id: "gpt-6.1-sol",
      label: "GPT-6.1 Sol",
      shortLabel: "GPT-6.1 Sol",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "high",
      supportedInEnv: true,
    },
    {
      id: "gpt-6-astra",
      label: "GPT-6 Astra",
      shortLabel: "GPT-6 Astra",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "xhigh",
      supportedInEnv: true,
    },
    {
      id: "gpt-6-luna",
      label: "GPT-6 Luna",
      shortLabel: "GPT-6 Luna",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max"],
      defaultEffort: "medium",
      supportedInEnv: true,
    },
    {
      id: "gemini-4-neon",
      label: "Gemini 4 Neon",
      shortLabel: "Neon",
      agent: "antigravity",
      efforts: ["low", "medium", "high", "xhigh"],
      defaultEffort: "high",
      supportedInEnv: true,
    },
    {
      id: "gemini-4-hydrogen",
      label: "Gemini 4 Hydrogen",
      shortLabel: "Hydrogen",
      agent: "antigravity",
      efforts: ["low", "medium", "high", "xhigh"],
      defaultEffort: "medium",
      supportedInEnv: true,
    },
  ];

  const count = syncEnvironmentModelCatalog(envModels);
  expect(count).toBe(envModels.length);

  for (const expected of envModels) {
    const resolved = getModelSpecById(expected.id);
    expect(resolved.id).toBe(expected.id);
    expect(resolved.shortLabel).toBe(expected.shortLabel);
  }

  expect(UNIFIED_MODEL_CATALOG.some((m) => m.id === "claude-opus-4-6")).toBe(false);
  expect(getModelSpecById("claude-opus-4-6").id).toBe("claude-opus-5-5");
  expect(getModelSpecById("claude-haiku-4-5").id).toBe("claude-haiku-5-5");
  expect(UNIFIED_MODEL_CATALOG.find((m) => m.agent === "codex")?.id).toBe("gpt-6.3-astra");
  const terra = MASTER_MODEL_CATALOG.find((m) => m.id === "gpt-6.1-terra");
  expect(terra?.agent).toBe("codex");
  expect(terra?.supportedEfforts).toContain("ultra");
  expect(terra?.supportedEfforts).not.toContain("persistent");
  expect(MASTER_MODEL_CATALOG.find((m) => m.agent === "codex")?.id).toBe("gpt-6.3-astra");
  expect(getModelSpecById("gpt-5.4").id).toBe("gpt-6.2-sol");
  expect(getModelSpecById("gpt-5.3-codex").id).toBe("gpt-6.2-astra");
});

test("persistent effort is exclusive to gpt-6.3-astra", () => {
  const astra = MASTER_MODEL_CATALOG.find((m) => m.id === "gpt-6.3-astra");
  expect(astra?.supportedEfforts).toContain("persistent");
  expect(astra?.defaultEffort).toBe("xhigh");
  const option = astra?.effortOptions.find((o) => o.id === "persistent");
  expect(option?.cliFlagPreview).toBe('-c model_reasoning_effort="persistent"');

  for (const id of ["gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra"]) {
    const spec = MASTER_MODEL_CATALOG.find((m) => m.id === id);
    expect(spec).toBeDefined();
    expect(spec?.supportedEfforts).not.toContain("persistent");
    expect(spec?.effortOptions.some((o) => o.id === "persistent")).toBe(false);
  }
  const holders = MASTER_MODEL_CATALOG.filter((m) => m.supportedEfforts.includes("persistent"));
  expect(holders.map((m) => m.id)).toEqual(["gpt-6.3-astra"]);

  if (!astra) throw new Error("gpt-6.3-astra missing");
  expect(normalizeEffortForSpec(astra, "persistent")).toBe("persistent");
  const sol = MASTER_MODEL_CATALOG.find((m) => m.id === "gpt-6.2-sol");
  if (!sol) throw new Error("gpt-6.2-sol missing");
  expect(normalizeEffortForSpec(sol, "persistent")).toBe(sol.defaultEffort);
});

test("environment-reported persistent effort is kept as a selectable option", () => {
  syncEnvironmentModelCatalog([
    {
      id: "gpt-6.3-astra",
      label: "GPT-6.3 Astra",
      shortLabel: "GPT-6.3 Astra",
      agent: "codex",
      efforts: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
      defaultEffort: "xhigh",
      supportedInEnv: true,
    },
  ]);
  const spec = getModelSpecById("gpt-6.3-astra");
  expect(spec.effortOptions.some((o) => o.id === "persistent")).toBe(true);
});

test("inferModelSpecFromId and toDynamicModelSpec infer metadata and preserve source", () => {
  const opus56 = inferModelSpecFromId("claude-opus-5-6");
  expect(opus56.agent).toBe("claude_code");
  expect(opus56.label).toBe("Opus 5.6");
  expect(opus56.tier).toBe("flagship");
  expect(opus56.defaultEffort).toBe("high");

  const gpt64 = inferModelSpecFromId("gpt-6.4-astra");
  expect(gpt64.agent).toBe("codex");
  expect(gpt64.label).toBe("GPT-6.4 Astra");
  expect(gpt64.tier).toBe("flagship");
  expect(gpt64.defaultEffort).toBe("xhigh");

  const dynamicSpec = toDynamicModelSpec(
    { id: "claude-opus-5-6", source: "remote", supportedInEnv: true },
    "claude-opus-5-6"
  );
  expect(dynamicSpec?.source).toBe("remote");
  expect(dynamicSpec?.label).toBe("Opus 5.6");
  expect(dynamicSpec?.agent).toBe("claude_code");
});

test("syncEnvironmentModelCatalog keeps local and custom models across syncs", () => {
  setCustomModelIdsForCatalog(["claude-opus-5-7"]);
  syncEnvironmentModelCatalog([
    {
      id: "claude-opus-5-5",
      label: "Opus 5.5",
      agent: "claude_code",
      supportedInEnv: true,
      source: "master",
    },
    {
      id: "claude-opus-5-6",
      label: "Opus 5.6",
      agent: "claude_code",
      supportedInEnv: true,
      source: "local",
    },
  ]);
  expect(UNIFIED_MODEL_CATALOG.find((m) => m.id === "claude-opus-5-5")?.source).toBe("master");
  expect(UNIFIED_MODEL_CATALOG.find((m) => m.id === "claude-opus-5-6")?.source).toBe("local");
  expect(UNIFIED_MODEL_CATALOG.find((m) => m.id === "claude-opus-5-7")?.source).toBe("custom");

  const registered = registerCustomModelId("gpt-6.5-astra", "codex");
  expect(registered?.source).toBe("custom");
  expect(registered?.label).toBe("GPT-6.5 Astra");
  expect(UNIFIED_MODEL_CATALOG.some((m) => m.id === "gpt-6.5-astra")).toBe(true);
});

test("syncEnvironmentModelCatalog preserves requiresCliUpdate for remote-only models", () => {
  syncEnvironmentModelCatalog([
    {
      id: "claude-opus-5-5",
      label: "Opus 5.5",
      agent: "claude_code",
      supportedInEnv: true,
      source: "master",
      requiresCliUpdate: false,
    },
    {
      id: "claude-opus-5-6",
      label: "Opus 5.6",
      agent: "claude_code",
      supportedInEnv: true,
      source: "remote",
      requiresCliUpdate: true,
    },
  ]);
  const opus55 = UNIFIED_MODEL_CATALOG.find((m) => m.id === "claude-opus-5-5");
  const opus56 = UNIFIED_MODEL_CATALOG.find((m) => m.id === "claude-opus-5-6");
  expect(opus55?.requiresCliUpdate).toBeUndefined();
  expect(opus56?.source).toBe("remote");
  expect(opus56?.requiresCliUpdate).toBe(true);
});

test("IDs merged into one row still resolve to that row", () => {
  setCustomModelIdsForCatalog([]);
  syncEnvironmentModelCatalog([
    { id: "claude-opus-5-5", agent: "claude_code", aliases: ["claude-opus-5-5", "opus"] },
    {
      id: "claude-fable-5-1",
      agent: "claude_code",
      aliases: ["claude-fable-5-1", "claude-fable-5", "fable"],
    },
    {
      id: "claude-opus-5-5-high",
      label: "Claude Opus 5.5 (Antigravity)",
      agent: "antigravity",
      efforts: ["low", "medium", "high"],
      defaultEffort: "high",
      aliases: ["claude-opus-5-5-low", "claude-opus-5-5-medium", "claude-opus-5-5-high"],
      source: "local",
    },
  ]);

  expect(getModelSpecById("claude-fable-5").id).toBe("claude-fable-5-1");
  expect(getModelSpecById("claude-opus-5-5").agent).toBe("claude_code");
  const viaAgy = getModelSpecById("claude-opus-5-5-low");
  expect(viaAgy.id).toBe("claude-opus-5-5-high");
  expect(viaAgy.agent).toBe("antigravity");
  expect(viaAgy.effortOptions.map((o) => o.cliFlagPreview)).toContain(
    "--model claude-opus-5-5-low --effort low"
  );
  const labels = UNIFIED_MODEL_CATALOG.filter((m) => m.source !== "custom").map((m) => m.label);
  expect(new Set(labels).size).toBe(labels.length);
});
