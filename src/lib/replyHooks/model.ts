import { findCatalogModelSpec, normalizeEffortForSpec } from "../modelCatalog";
import type { ReasoningEffort } from "../../types/kanban";
import type { ReplyPolishSettings } from "./settings";

export interface ResolvedReplyPolishModel {
  readonly modelId: string;
  readonly effort: ReasoningEffort;
  /** True when the shared lightweight model is used (nothing chosen, or the choice is unavailable). */
  readonly followsLightweight: boolean;
  /** Set when a chosen model is missing from the catalog and the lightweight model was used instead. */
  readonly unavailableModelId?: string;
}

/**
 * Picks the model that polishes replies. Resolved at run time and never written back,
 * so a model that is only temporarily missing from the catalog stays selected.
 */
export function resolveReplyPolishModel(
  settings: Pick<ReplyPolishSettings, "modelId" | "effort">,
  lightweightModelId: string,
  lightweightEffort: ReasoningEffort,
): ResolvedReplyPolishModel {
  const fallback = { modelId: lightweightModelId, effort: lightweightEffort, followsLightweight: true };
  if (!settings.modelId) return fallback;
  const spec = findCatalogModelSpec(settings.modelId);
  if (!spec) return { ...fallback, unavailableModelId: settings.modelId };
  return {
    modelId: spec.id,
    effort: normalizeEffortForSpec(spec, settings.effort),
    followsLightweight: false,
  };
}
