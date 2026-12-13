import { describe, expect, it } from "bun:test";
import { extractRoleEfforts, mergeGlobalSettings, type RoleEfforts } from "../src/lib/globalSettings";
import type { ReasoningEffort } from "../src/types/kanban";

// Typed as a record so adding a ReasoningEffort member fails the typecheck until it is listed here.
const EFFORT_SET: Record<ReasoningEffort, true> = {
  off: true, minimal: true, dynamic: true, low: true, medium: true, high: true, xhigh: true, max: true, ultra: true, persistent: true,
};
const ALL_EFFORTS = Object.keys(EFFORT_SET) as ReasoningEffort[];

const ROLES = [
  ["worker", "defaultWorkerEffort"],
  ["conductor", "defaultConductorEffort"],
  ["reviewer", "defaultReviewerEffort"],
  ["lightweight", "lightweightEffort"],
] as const;

function roundTrip(raw: Record<string, unknown>): RoleEfforts {
  const parsed: unknown = JSON.parse(JSON.stringify(raw));
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) throw new Error("not an object");
  return extractRoleEfforts(mergeGlobalSettings(Object.fromEntries(Object.entries(parsed)), null));
}

describe("role effort restore", () => {
  for (const [role, key] of ROLES) {
    for (const effort of ALL_EFFORTS) {
      it(`restores ${key}=${effort}`, () => {
        expect(roundTrip({ [key]: effort })[role]).toBe(effort);
      });
      it(`restores ${key}=${effort} from a legacy workspace-state`, () => {
        const merged = mergeGlobalSettings(null, { [key]: effort });
        expect(extractRoleEfforts(merged)[role]).toBe(effort);
      });
    }
  }

  it("restores all four roles independently", () => {
    const out = roundTrip({
      defaultWorkerEffort: "low",
      defaultConductorEffort: "max",
      defaultReviewerEffort: "ultra",
      lightweightEffort: "high",
    });
    expect(out).toEqual({ worker: "low", conductor: "max", reviewer: "ultra", lightweight: "high" });
  });

  it("omits roles with invalid values", () => {
    for (const bad of ["", "HIGH", null, 3, {}, "extreme"]) {
      for (const [role, key] of ROLES) {
        expect(extractRoleEfforts({ [key]: bad })[role]).toBeUndefined();
      }
    }
  });

  it("omits roles whose key is missing", () => {
    expect(extractRoleEfforts({})).toEqual({});
    expect(extractRoleEfforts({ defaultWorkerEffort: "high" })).toEqual({ worker: "high" });
  });
});
