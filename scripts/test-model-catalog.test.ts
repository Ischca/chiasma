import { expect, test } from "bun:test";
import {
  getModelSpecById,
  MASTER_MODEL_CATALOG,
  syncEnvironmentModelCatalog,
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
