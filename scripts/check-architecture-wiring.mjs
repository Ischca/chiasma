#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function readText(relPath) {
  return fs.readFileSync(path.join(ROOT, relPath), "utf8");
}

function exists(relPath) {
  return fs.existsSync(path.join(ROOT, relPath));
}

function walkFiles(dirRel, exts) {
  const results = [];
  const startDir = path.join(ROOT, dirRel);
  if (!fs.existsSync(startDir)) return results;
  const stack = [startDir];
  while (stack.length > 0) {
    const cur = stack.pop();
    for (const entry of fs.readdirSync(cur, { withFileTypes: true })) {
      const full = path.join(cur, entry.name);
      if (entry.isDirectory()) {
        if (entry.name === "node_modules" || entry.name === "target") continue;
        stack.push(full);
      } else if (exts.some((ext) => entry.name.endsWith(ext))) {
        results.push(path.relative(ROOT, full));
      }
    }
  }
  return results.sort();
}

function escapeRegExp(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

let failures = 0;

function pass(section, msg) {
  console.log(`[PASS] [${section}] ${msg}`);
}

function fail(section, msg) {
  failures += 1;
  console.error(`[FAIL] [${section}] ${msg}`);
}

// ---------------------------------------------------------------------------
// (a) Required guardrail & architecture doc files
// ---------------------------------------------------------------------------
const requiredDocs = [
  "AGENTS.md",
  "CLAUDE.md",
  ".agents/rules/architecture-and-cohesion-guardrails.md",
  ".agents/rules/ui-design-and-ux-guardrails.md",
  ".agents/rules/maintainability-and-performance-guardrails.md",
  ".agents/skills/architecture-connectivity-audit/SKILL.md",
  "docs/ARCHITECTURE_SPINE.md",
  "docs/MAINTAINABILITY_GUIDELINES.md",
];

let missingDocs = 0;
for (const doc of requiredDocs) {
  if (!exists(doc)) {
    fail("docs", `Missing required file: ${doc}`);
    missingDocs += 1;
  }
}
if (missingDocs === 0) {
  pass("docs", `All ${requiredDocs.length} required guardrail & architecture files exist`);
}

// ---------------------------------------------------------------------------
// (b) MCP tools defined/registered in mcp.rs must be handled in mcp.rs or harness_routes.rs
// ---------------------------------------------------------------------------
const mcpRs = readText("crates/agent-kanban-core/src/mcp.rs");
const harnessRoutesRs = readText("src-tauri/src/server/harness_routes.rs");

const definedTools = new Set();

// 1) McpToolDefinition { name: "..." }
for (const m of mcpRs.matchAll(/McpToolDefinition\s*\{\s*name:\s*"([^"]+)"/g)) {
  definedTools.add(m[1]);
}

// 2) AgentCapabilityEntry { ... tools: vec![ ... ] ... mcp_command: None } (exclude external mcp_command binaries like cua-driver)
for (const m of mcpRs.matchAll(/AgentCapabilityEntry\s*\{([\s\S]*?)\n\s*\}/g)) {
  const block = m[1];
  if (!/mcp_command:\s*None\b/.test(block)) continue;
  const toolsMatch = block.match(/tools:\s*vec!\[([\s\S]*?)\]/);
  if (!toolsMatch) continue;
  for (const t of toolsMatch[1].matchAll(/"([^"]+)"/g)) {
    definedTools.add(t[1]);
  }
}

// Extract handle_tool_call body from mcp.rs (so we don't match list_tools / tests)
const handleIdx = mcpRs.indexOf("pub fn handle_tool_call(");
const handleBody = handleIdx >= 0 ? mcpRs.slice(handleIdx) : mcpRs;

// Extract route_harness /mcp match block from harness_routes.rs
const mcpMatchIdx = harnessRoutesRs.indexOf('("POST", "/mcp")');
const mcpMatchEnd = harnessRoutesRs.indexOf('("GET", "/api/tools/registry")');
const harnessMcpBody =
  mcpMatchIdx >= 0 && mcpMatchEnd > mcpMatchIdx
    ? harnessRoutesRs.slice(mcpMatchIdx, mcpMatchEnd)
    : harnessRoutesRs;

const unhandledTools = [];
for (const tool of [...definedTools].sort()) {
  const armPattern = new RegExp(`"${escapeRegExp(tool)}"(?:\\s*\\|\\s*"[^"]+")*\\s*=>`);
  const inMcp = armPattern.test(handleBody);
  const inHarness = armPattern.test(harnessMcpBody);
  if (!inMcp && !inHarness) {
    unhandledTools.push(tool);
  }
}

if (unhandledTools.length > 0) {
  for (const tool of unhandledTools) {
    fail("mcp", `MCP tool "${tool}" is defined/registered in mcp.rs but has no handler in mcp.rs or harness_routes.rs`);
  }
} else {
  pass("mcp", `All ${definedTools.size} MCP tools in mcp.rs have active handlers`);
}

// Verify KanbanMcpServer::list_tools() exposes all definedTools (18)
const listToolsStart = mcpRs.indexOf("pub fn list_tools()");
const listToolsEnd = mcpRs.indexOf("pub fn handle_tool_call_with_registry(");
const listToolsBody =
  listToolsStart >= 0 && listToolsEnd > listToolsStart
    ? mcpRs.slice(listToolsStart, listToolsEnd)
    : "";
const listedTools = new Set();
for (const m of listToolsBody.matchAll(/McpToolDefinition\s*\{\s*name:\s*"([^"]+)"/g)) {
  listedTools.add(m[1]);
}
const missingFromListTools = [...definedTools].filter((t) => !listedTools.has(t)).sort();
if (missingFromListTools.length > 0 || listedTools.size !== definedTools.size) {
  fail(
    "mcp",
    `KanbanMcpServer::list_tools() exposes ${listedTools.size}/${definedTools.size} tools (missing: ${missingFromListTools.join(", ") || "none"})`
  );
} else {
  pass("mcp", `KanbanMcpServer::list_tools() exposes all ${definedTools.size} tools`);
}

// ---------------------------------------------------------------------------
// (c) Every /api/... path called via fetch/apiFetch in src/ exists in src-tauri/src/server/
// ---------------------------------------------------------------------------
const serverFiles = walkFiles("src-tauri/src/server", [".rs"]);
const exactRoutes = new Set();
const prefixRoutes = new Set();

for (const file of serverFiles) {
  const text = readText(file);
  // Match ("METHOD", "/api/...") or | ("METHOD", "/api/...") or clean_path == "/api/..."
  for (const m of text.matchAll(/(?:"(?:GET|POST|PUT|DELETE|PATCH)"\s*,\s*"|clean_path\s*==\s*")(\/api\/[^"]+)"/g)) {
    exactRoutes.add(m[1]);
  }
  // Match strip_prefix("/api/...")
  for (const m of text.matchAll(/strip_prefix\("(\/api\/[^"]+)"\)/g)) {
    prefixRoutes.add(m[1]);
  }
}

const srcFiles = walkFiles("src", [".ts", ".tsx"]).filter(
  (f) => !f.endsWith(".test.ts") && !f.endsWith(".test.tsx")
);
const calledApiPaths = new Map(); // normalizedPath -> Set<file>

for (const file of srcFiles) {
  const text = readText(file);
  // Match fetch(...) or apiFetch(...) first argument
  for (const m of text.matchAll(/(?:apiFetch|fetch)\s*\(\s*(`[^`]+`|"[^"]+"|'[^']+')/g)) {
    const rawArg = m[1];
    const apiMatch = rawArg.match(/(\/api\/[a-zA-Z0-9_./${}-]+)/);
    if (!apiMatch) continue;
    let apiPath = apiMatch[1].split("?")[0];
    apiPath = apiPath.replace(/\$\{[^}]+\}/g, "*");
    if (!calledApiPaths.has(apiPath)) {
      calledApiPaths.set(apiPath, new Set());
    }
    calledApiPaths.get(apiPath).add(file);
  }
}

function isRouteImplemented(apiPath) {
  if (exactRoutes.has(apiPath)) return true;
  if (apiPath.includes("*")) {
    const prefix = apiPath.slice(0, apiPath.indexOf("*"));
    for (const p of prefixRoutes) {
      if (prefix.startsWith(p) || p.startsWith(prefix)) return true;
    }
  }
  for (const p of prefixRoutes) {
    if (apiPath.startsWith(p)) return true;
  }
  return false;
}

const missingRoutes = [];
for (const [apiPath, files] of [...calledApiPaths.entries()].sort((a, b) => a[0].localeCompare(b[0]))) {
  if (!isRouteImplemented(apiPath)) {
    missingRoutes.push({ apiPath, files: [...files] });
  }
}

if (missingRoutes.length > 0) {
  for (const { apiPath, files } of missingRoutes) {
    fail("api-routes", `Frontend calls "${apiPath}" (${files.join(", ")}) with no matching route in src-tauri/src/server/`);
  }
} else {
  pass("api-routes", `All ${calledApiPaths.size} frontend /api/... paths match routes in src-tauri/src/server/`);
}

// ---------------------------------------------------------------------------
// (d) Direct, Orchestrator/Goal, and Subagent pass CHIASMA_BRIDGE_URL & CHIASMA_BRIDGE_TOKEN
// ---------------------------------------------------------------------------
function checkBridgeEnv(label, content) {
  const hasUrl = content.includes("CHIASMA_BRIDGE_URL");
  const hasToken = content.includes("CHIASMA_BRIDGE_TOKEN");
  if (hasUrl && hasToken) {
    pass("bridge-env", `${label} passes CHIASMA_BRIDGE_URL & CHIASMA_BRIDGE_TOKEN`);
  } else {
    const missing = [!hasUrl && "CHIASMA_BRIDGE_URL", !hasToken && "CHIASMA_BRIDGE_TOKEN"].filter(Boolean);
    fail("bridge-env", `${label} is missing ${missing.join(" & ")}`);
  }
}

// 1) Direct (src-tauri/src/lib.rs)
const libRs = readText("src-tauri/src/lib.rs");
checkBridgeEnv("Direct (src-tauri/src/lib.rs)", libRs);

// 2) Orchestrator/Goal (src-tauri/src/goals.rs launch_agent_turn_with_harness)
const goalsRs = readText("src-tauri/src/goals.rs");
const launchFnMatch = goalsRs.match(/pub\(crate\)\s+fn\s+launch_agent_turn_with_harness[\s\S]*?(?=\n(?:pub(?:\(crate\))?\s+)?fn\s+)/);
if (!launchFnMatch) {
  fail("bridge-env", "Could not locate launch_agent_turn_with_harness in src-tauri/src/goals.rs");
} else {
  checkBridgeEnv("Orchestrator/Goal (src-tauri/src/goals.rs::launch_agent_turn_with_harness)", launchFnMatch[0]);
}

// 3) Subagent (src-tauri/src/server/session_routes.rs)
const sessionRoutesRs = readText("src-tauri/src/server/session_routes.rs");
const delegatesToDirect =
  sessionRoutesRs.includes("spawn_direct_worktree_session_with_options") &&
  libRs.includes("CHIASMA_BRIDGE_URL") &&
  libRs.includes("CHIASMA_BRIDGE_TOKEN");
if (
  (sessionRoutesRs.includes("CHIASMA_BRIDGE_URL") && sessionRoutesRs.includes("CHIASMA_BRIDGE_TOKEN")) ||
  delegatesToDirect
) {
  pass(
    "bridge-env",
    "Subagent (src-tauri/src/server/session_routes.rs) propagates CHIASMA_BRIDGE_URL & CHIASMA_BRIDGE_TOKEN"
  );
} else {
  fail(
    "bridge-env",
    "Subagent (src-tauri/src/server/session_routes.rs) does not pass or delegate CHIASMA_BRIDGE_URL & CHIASMA_BRIDGE_TOKEN"
  );
}

// 4) CLI / MCP stdio entrypoint (src-tauri/src/main.rs + env_config.rs) reads CHIASMA_BRIDGE_TOKEN
const mainRs = readText("src-tauri/src/main.rs");
const envConfigRs = readText("crates/agent-kanban-core/src/env_config.rs");
if (
  mainRs.includes("CHIASMA_BRIDGE_TOKEN") ||
  (mainRs.includes("BridgeEnvConfig") && envConfigRs.includes("CHIASMA_BRIDGE_TOKEN"))
) {
  pass("bridge-env", "CLI/MCP stdio (src-tauri/src/main.rs) reads CHIASMA_BRIDGE_TOKEN");
} else {
  fail("bridge-env", "CLI/MCP stdio (src-tauri/src/main.rs) does not read CHIASMA_BRIDGE_TOKEN");
}

// ---------------------------------------------------------------------------
// (e) Context Spine wiring across Direct, Orchestrator, and Goal
// ---------------------------------------------------------------------------
const orchestratorRs = readText("src-tauri/src/orchestrator.rs");
const spineChecks = [
  {
    file: "src-tauri/src/lib.rs",
    content: libRs,
    symbols: ["consume_spine_delta_capsule", "reconcile_direct_turn_spine"],
  },
  {
    file: "src-tauri/src/orchestrator.rs",
    content: orchestratorRs,
    symbols: ["consume_spine_delta_capsule", "record_managed_turn_digest"],
  },
  {
    file: "src-tauri/src/goals.rs",
    content: goalsRs,
    symbols: ["consume_spine_delta_capsule", "record_managed_turn_digest"],
  },
];

for (const { file, content, symbols } of spineChecks) {
  const missing = symbols.filter((sym) => !content.includes(sym));
  if (missing.length > 0) {
    fail("context-spine", `${file} is missing ${missing.join(" & ")}`);
  } else {
    pass("context-spine", `${file} wires ${symbols.join(" & ")}`);
  }
}

// ---------------------------------------------------------------------------
// (f) UI Guardrails: 0 raw <select>, 0 known regression strings, and 0 Unicode button icons in src/**/*.tsx
// ---------------------------------------------------------------------------
const tsxFiles = srcFiles.filter((f) => f.endsWith(".tsx"));
const forbiddenUiStrings = [
  "思考量を選択",
  "成果物・変更パネル",
  "lightweight-summarizer-badge",
];
const unicodeButtonIconPattern =
  />\s*(?:＋|×|⌄|›|‹|←|→|•••|↺|↑|↵|−|⋮⋮)\s*</g;

let uiViolations = 0;
for (const file of tsxFiles) {
  const text = readText(file);
  if (/<select[\s>]/.test(text)) {
    fail("ui-guardrails", `${file} contains raw <select> element (use custom popover instead)`);
    uiViolations += 1;
  }
  for (const forbidden of forbiddenUiStrings) {
    if (text.includes(forbidden)) {
      fail("ui-guardrails", `${file} contains forbidden UI regression string "${forbidden}"`);
      uiViolations += 1;
    }
  }
  const iconMatches = text.match(unicodeButtonIconPattern);
  if (iconMatches && iconMatches.length > 0) {
    fail(
      "ui-guardrails",
      `${file} contains ${iconMatches.length} Unicode button icon(s) (${iconMatches.slice(0, 3).join(", ")}) — use <Icon* /> SVG components instead`
    );
    uiViolations += 1;
  }
}

if (uiViolations === 0) {
  pass(
    "ui-guardrails",
    `All ${tsxFiles.length} non-test .tsx files in src/ pass UI guardrails (0 raw <select>, 0 regression strings, 0 Unicode button icons)`
  );
}

// ---------------------------------------------------------------------------
// (f) Backend HTTP Route <-> Consumer Parity (Orphan Route Gate)
// ---------------------------------------------------------------------------
const EXTERNAL_COMPANION_ALLOWLIST = new Set([
  "/api/browser/inspect-element",
  "/api/cua/status",
  "/api/hot-reload/rebuild",
  "/api/hot-reload/status",
  "/api/models",
  "/api/models/catalog",
  "/api/session/input",
  "/api/session/spawn",
  "/api/terminal/exec",
  "/api/harness/propose-probe-compose",
]);

const allFrontendText = srcFiles.map((f) => readText(f)).join("\n");
const nonServerRustFiles = walkFiles("src-tauri/src", [".rs"]).filter(
  (f) => !f.replace(/\\/g, "/").startsWith("src-tauri/src/server/")
);
const nonServerRustText = nonServerRustFiles.map((f) => readText(f)).join("\n");
const harnessRoutesText = readText("src-tauri/src/server/harness_routes.rs");

const orphanedRoutes = [];
for (const route of [...exactRoutes].sort()) {
  if (EXTERNAL_COMPANION_ALLOWLIST.has(route)) continue;
  const inFrontend = allFrontendText.includes(route);
  const inNonServerRust = nonServerRustText.includes(route);
  // Also allow MCP forwarders inside harness_routes.rs /mcp match block
  const inMcpForwarder = harnessMcpBody.includes(route);
  // Check if route is called via another server route (e.g., workspace_routes/worktree_routes)
  const routeOccurrences = serverFiles.reduce((acc, f) => {
    const t = readText(f);
    return acc + (t.split(route).length - 1);
  }, 0);
  if (!inFrontend && !inNonServerRust && !inMcpForwarder && routeOccurrences <= 1) {
    orphanedRoutes.push(route);
  }
}

if (orphanedRoutes.length > 0) {
  for (const route of orphanedRoutes) {
    fail("orphan-routes", `Backend route "${route}" in src-tauri/src/server/ has no frontend or MCP consumer`);
  }
} else {
  pass(
    "orphan-routes",
    `All ${exactRoutes.size} backend /api/... routes have active frontend/MCP consumers or documented companion allowlist`
  );
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------
console.log("");
if (failures > 0) {
  console.error(`Architecture wiring check failed with ${failures} error(s).`);
  process.exit(1);
} else {
  console.log("Architecture wiring check passed with 0 errors.");
  process.exit(0);
}
