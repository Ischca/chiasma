export type A2UIRecord = Record<string, unknown>;

export type A2UIComponentKind =
  | "Column"
  | "Row"
  | "Card"
  | "Text"
  | "Badge"
  | "KeyValue"
  | "ProgressBar"
  | "Divider"
  | "Tabs"
  | "List"
  | "TextField"
  | "CheckBox"
  | "ChoicePicker"
  | "Slider"
  | "Button";

export interface A2UIActionSpec {
  name: string;
  userMessage?: string | undefined;
  context: A2UIRecord;
}

export interface A2UIComponentNode {
  id: string;
  kind: A2UIComponentKind;
  props: A2UIRecord;
  action?: A2UIActionSpec | undefined;
}

export interface A2UISurface {
  surfaceId: string;
  root: string;
  components: Record<string, A2UIComponentNode>;
  dataModel: A2UIRecord;
  ready: boolean;
}

export interface A2UIParseResult {
  surfaces: A2UISurface[];
  parseError?: string | undefined;
}

export interface A2UIUserActionPayload {
  name: string;
  surfaceId: string;
  sourceComponentId: string;
  timestamp: string;
  context: A2UIRecord;
  dataModel: A2UIRecord;
}

export interface A2UIActionReceipt {
  label: string;
  payload: A2UIUserActionPayload;
}

const KNOWN_KINDS = new Set<A2UIComponentKind>([
  "Column",
  "Row",
  "Card",
  "Text",
  "Badge",
  "KeyValue",
  "ProgressBar",
  "Divider",
  "Tabs",
  "List",
  "TextField",
  "CheckBox",
  "ChoicePicker",
  "Slider",
  "Button",
]);

export function isRecord(value: unknown): value is A2UIRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function readStr(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

export function readNum(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

export function readBool(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

export function readStringList(value: unknown): string[] {
  const list = Array.isArray(value)
    ? value
    : isRecord(value) && Array.isArray(value["explicitList"])
      ? value["explicitList"]
      : [];
  const out: string[] = [];
  for (const item of list) {
    if (typeof item === "string" && item.trim()) out.push(item);
  }
  return out;
}

function normalizeComponentKind(rawKind: string): A2UIComponentKind {
  if (rawKind === "MultipleChoice") return "ChoicePicker";
  if (rawKind === "Modal") return "Card";
  if (rawKind === "Progress") return "ProgressBar";
  for (const k of KNOWN_KINDS) {
    if (k === rawKind) return k;
  }
  return "Text";
}

function parseContextEntries(rawCtx: unknown): A2UIRecord {
  if (isRecord(rawCtx)) return rawCtx;
  if (!Array.isArray(rawCtx)) return {};
  const out: A2UIRecord = {};
  for (const item of rawCtx) {
    if (isRecord(item) && typeof item["key"] === "string") {
      out[item["key"]] = item["value"];
    }
  }
  return out;
}

function parseActionSpec(raw: unknown): A2UIActionSpec | undefined {
  if (!isRecord(raw)) return undefined;
  const eventObj = isRecord(raw["event"]) ? raw["event"] : raw;
  const name = readStr(eventObj["name"]) ?? readStr(eventObj["actionName"]);
  if (!name) return undefined;
  const userMessage = readStr(eventObj["userMessage"]);
  const context = parseContextEntries(eventObj["context"]);
  return { name, userMessage, context };
}

function parseComponentItem(raw: unknown, idx: number): A2UIComponentNode | undefined {
  if (!isRecord(raw)) return undefined;
  const id = readStr(raw["id"])?.trim() || `comp-${idx}`;
  let kindRaw = readStr(raw["type"]) ?? "";
  let props: A2UIRecord = raw;

  if (typeof raw["component"] === "string") {
    kindRaw = raw["component"];
  } else if (isRecord(raw["component"])) {
    const entries = Object.entries(raw["component"]);
    const first = entries[0];
    if (first && isRecord(first[1])) {
      kindRaw = first[0];
      props = first[1];
    }
  }
  if (!kindRaw) return undefined;
  const kind = normalizeComponentKind(kindRaw);
  const action = parseActionSpec(props["action"] ?? raw["action"]);
  return { id, kind, props, action };
}

function getOrCreateSurface(map: Map<string, A2UISurface>, surfaceId: string): A2UISurface {
  const existing = map.get(surfaceId);
  if (existing) return existing;
  const created: A2UISurface = {
    surfaceId,
    root: "",
    components: {},
    dataModel: {},
    ready: false,
  };
  map.set(surfaceId, created);
  return created;
}

export function setA2UIDataPath(model: A2UIRecord, rawPath: string, value: unknown): A2UIRecord {
  const clean = rawPath.replace(/^bind:/, "").replace(/^\/+/, "");
  if (!clean) {
    return isRecord(value) ? { ...model, ...value } : model;
  }
  const parts = clean.split("/").filter(Boolean);
  if (parts.length === 0) return model;
  const rootCopy: A2UIRecord = { ...model };
  let cursor: A2UIRecord = rootCopy;
  for (let i = 0; i < parts.length - 1; i += 1) {
    const seg = parts[i];
    if (!seg) continue;
    const nextVal = cursor[seg];
    const cloned: A2UIRecord = isRecord(nextVal) ? { ...nextVal } : {};
    cursor[seg] = cloned;
    cursor = cloned;
  }
  const last = parts[parts.length - 1];
  if (last) cursor[last] = value;
  return rootCopy;
}

export function getA2UIDataPath(model: A2UIRecord, rawPath: string): unknown {
  const clean = rawPath.replace(/^bind:/, "").replace(/^\/+/, "");
  if (!clean) return model;
  const parts = clean.split("/").filter(Boolean);
  let cursor: unknown = model;
  for (const seg of parts) {
    if (!isRecord(cursor)) return undefined;
    cursor = cursor[seg];
  }
  return cursor;
}

export function extractBindingPath(raw: unknown): string | undefined {
  if (typeof raw === "string") {
    if (raw.startsWith("bind:")) return raw.slice(5);
    const interp = /^\$\{([^}]+)\}$/.exec(raw.trim());
    return interp?.[1];
  }
  if (isRecord(raw)) {
    return readStr(raw["path"]);
  }
  return undefined;
}

export function resolveA2UIValue(raw: unknown, model: A2UIRecord): unknown {
  if (raw === undefined || raw === null) return undefined;
  if (typeof raw === "string") {
    const path = extractBindingPath(raw);
    if (path !== undefined) return getA2UIDataPath(model, path);
    return raw.replace(/\$\{([^}]+)\}/g, (_, p: string) => {
      const resolved = getA2UIDataPath(model, p);
      return resolved === undefined || resolved === null
        ? ""
        : typeof resolved === "string" || typeof resolved === "number" || typeof resolved === "boolean"
          ? String(resolved)
          : JSON.stringify(resolved);
    });
  }
  if (typeof raw === "number" || typeof raw === "boolean") return raw;
  if (isRecord(raw)) {
    if ("literalString" in raw) return raw["literalString"];
    if ("literalNumber" in raw) return raw["literalNumber"];
    if ("literalBoolean" in raw) return raw["literalBoolean"];
    const path = readStr(raw["path"]);
    if (path !== undefined) return getA2UIDataPath(model, path);
  }
  return raw;
}

export function resolveA2UIText(raw: unknown, model: A2UIRecord, fallback = ""): string {
  const val = resolveA2UIValue(raw, model);
  if (typeof val === "string") return val;
  if (typeof val === "number" || typeof val === "boolean") return String(val);
  return fallback;
}

function isV08ValueMapEntry(item: unknown): boolean {
  return (
    isRecord(item) &&
    typeof item["key"] === "string" &&
    ("valueString" in item ||
      "valueNumber" in item ||
      "valueBoolean" in item ||
      "valueMap" in item)
  );
}

function extractV08EntryValue(item: A2UIRecord): unknown {
  if ("valueString" in item) return item["valueString"];
  if ("valueNumber" in item) return item["valueNumber"];
  if ("valueBoolean" in item) return item["valueBoolean"];
  if ("valueMap" in item) return normalizeDataValue(item["valueMap"]);
  return undefined;
}

function normalizeV08ValueMap(arr: unknown[]): A2UIRecord {
  const out: A2UIRecord = {};
  for (const item of arr) {
    if (isRecord(item) && typeof item["key"] === "string") {
      out[item["key"]] = extractV08EntryValue(item);
    }
  }
  return out;
}

function normalizeDataValue(raw: unknown): unknown {
  if (Array.isArray(raw)) {
    if (raw.length > 0 && raw.every(isV08ValueMapEntry)) {
      return normalizeV08ValueMap(raw);
    }
    return raw.map(normalizeDataValue);
  }
  if (!isRecord(raw)) return raw;
  if ("literalString" in raw) return raw["literalString"];
  if ("literalNumber" in raw) return raw["literalNumber"];
  if ("literalBoolean" in raw) return raw["literalBoolean"];
  const out: A2UIRecord = {};
  for (const [k, v] of Object.entries(raw)) {
    out[k] = normalizeDataValue(v);
  }
  return out;
}

function applyComponentsList(surface: A2UISurface, rawList: unknown): void {
  if (!Array.isArray(rawList)) return;
  for (let i = 0; i < rawList.length; i += 1) {
    const node = parseComponentItem(rawList[i], i);
    if (node) {
      surface.components[node.id] = node;
      if (!surface.root && i === 0) {
        surface.root = node.id;
      }
    }
  }
}

function applyDataUpdate(surface: A2UISurface, msg: A2UIRecord): void {
  const path = readStr(msg["path"]) ?? "/";
  const payload = "contents" in msg ? msg["contents"] : msg["value"];
  const normalized = normalizeDataValue(payload);
  surface.dataModel = setA2UIDataPath(surface.dataModel, path, normalized);
}

function applySurfaceUpdate(map: Map<string, A2UISurface>, obj: A2UIRecord): void {
  const upd = isRecord(obj["surfaceUpdate"])
    ? obj["surfaceUpdate"]
    : isRecord(obj["updateComponents"])
      ? obj["updateComponents"]
      : undefined;
  if (!upd) return;
  const sid = readStr(upd["surfaceId"]) || "surface-1";
  applyComponentsList(getOrCreateSurface(map, sid), upd["components"]);
}

function applyDataModelUpdate(map: Map<string, A2UISurface>, obj: A2UIRecord): void {
  const upd = isRecord(obj["dataModelUpdate"])
    ? obj["dataModelUpdate"]
    : isRecord(obj["updateDataModel"])
      ? obj["updateDataModel"]
      : undefined;
  if (!upd) return;
  const sid = readStr(upd["surfaceId"]) || "surface-1";
  applyDataUpdate(getOrCreateSurface(map, sid), upd);
}

function applyLifecycleUpdate(map: Map<string, A2UISurface>, obj: A2UIRecord): void {
  const begin = isRecord(obj["beginRendering"])
    ? obj["beginRendering"]
    : isRecord(obj["createSurface"])
      ? obj["createSurface"]
      : undefined;
  if (begin) {
    const sid = readStr(begin["surfaceId"]) || "surface-1";
    const s = getOrCreateSurface(map, sid);
    const rootId = readStr(begin["root"]);
    if (rootId) s.root = rootId;
    s.ready = true;
  }
  const del = isRecord(obj["deleteSurface"]) ? obj["deleteSurface"] : undefined;
  const delSid = del ? readStr(del["surfaceId"]) : undefined;
  if (delSid) map.delete(delSid);
}

function applyShorthandSurface(map: Map<string, A2UISurface>, obj: A2UIRecord): void {
  if (!Array.isArray(obj["components"])) return;
  const sid = readStr(obj["surfaceId"]) || "surface-1";
  const s = getOrCreateSurface(map, sid);
  if (isRecord(obj["dataModel"])) {
    const normalized = normalizeDataValue(obj["dataModel"]);
    if (isRecord(normalized)) s.dataModel = { ...s.dataModel, ...normalized };
  }
  applyComponentsList(s, obj["components"]);
  const rootId = readStr(obj["root"]);
  if (rootId) s.root = rootId;
  s.ready = true;
}

function applyProtocolMessage(map: Map<string, A2UISurface>, obj: A2UIRecord): void {
  applySurfaceUpdate(map, obj);
  applyDataModelUpdate(map, obj);
  applyLifecycleUpdate(map, obj);
  applyShorthandSurface(map, obj);
}

function tryParseJsonlLine(map: Map<string, A2UISurface>, clean: string): boolean {
  try {
    const obj: unknown = JSON.parse(clean);
    if (!isRecord(obj)) return false;
    applyProtocolMessage(map, obj);
    return true;
  } catch {
    return false;
  }
}

function tryParseSingleJson(map: Map<string, A2UISurface>, trimmed: string): boolean {
  try {
    const single: unknown = JSON.parse(trimmed);
    const items = Array.isArray(single) ? single : [single];
    for (const item of items) {
      if (isRecord(item)) applyProtocolMessage(map, item);
    }
    return true;
  } catch {
    return false;
  }
}

export function parseA2UIBlock(raw: string): A2UIParseResult {
  const trimmed = raw.trim();
  if (!trimmed) return { surfaces: [] };
  const map = new Map<string, A2UISurface>();
  if (tryParseSingleJson(map, trimmed)) {
    return { surfaces: finalizeSurfaces(map) };
  }

  let parsedLines = 0;
  for (const line of trimmed.split("\n")) {
    const clean = line.trim();
    if (clean && tryParseJsonlLine(map, clean)) {
      parsedLines += 1;
    }
  }
  return {
    surfaces: finalizeSurfaces(map),
    parseError: parsedLines === 0 ? "A2UI JSON の構文を解析できませんでした" : undefined,
  };
}

function finalizeSurfaces(map: Map<string, A2UISurface>): A2UISurface[] {
  const out: A2UISurface[] = [];
  for (const surface of map.values()) {
    if (Object.keys(surface.components).length === 0) continue;
    if (!surface.root) {
      const firstKey = Object.keys(surface.components)[0];
      if (firstKey) surface.root = firstKey;
    }
    if (surface.root && surface.components[surface.root]) {
      out.push({ ...surface, ready: true });
    }
  }
  return out;
}

export function resolveActionContext(rawContext: A2UIRecord, model: A2UIRecord): A2UIRecord {
  const out: A2UIRecord = {};
  for (const [k, v] of Object.entries(rawContext)) {
    out[k] = resolveA2UIValue(v, model);
  }
  return out;
}

export function formatA2UIUserActionMessage(
  label: string,
  payload: A2UIUserActionPayload
): string {
  const safeLabel = label.trim() || payload.name;
  const json = JSON.stringify({ label: safeLabel, userAction: payload });
  return `[A2UI操作] ${safeLabel}\n\`\`\`a2ui-action\n${json}\n\`\`\``;
}

export function parseA2UIActionBlock(raw: string): A2UIActionReceipt | undefined {
  try {
    const parsed: unknown = JSON.parse(raw.trim());
    if (!isRecord(parsed)) return undefined;
    const ua = isRecord(parsed["userAction"]) ? parsed["userAction"] : parsed;
    const name = readStr(ua["name"]);
    const surfaceId = readStr(ua["surfaceId"]) ?? "surface-1";
    const sourceComponentId = readStr(ua["sourceComponentId"]) ?? "";
    if (!name) return undefined;
    const label = readStr(parsed["label"]) ?? name;
    return {
      label,
      payload: {
        name,
        surfaceId,
        sourceComponentId,
        timestamp: readStr(ua["timestamp"]) ?? "",
        context: isRecord(ua["context"]) ? ua["context"] : {},
        dataModel: isRecord(ua["dataModel"]) ? ua["dataModel"] : {},
      },
    };
  } catch {
    return undefined;
  }
}
