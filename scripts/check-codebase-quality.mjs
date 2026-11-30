#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function readText(relPath) {
  return fs.readFileSync(path.join(ROOT, relPath), "utf8");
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

let failures = 0;

function pass(section, msg) {
  console.log(`[PASS] [${section}] ${msg}`);
}

function warn(section, msg) {
  console.warn(`[WARN] [${section}] ${msg}`);
}

function fail(section, msg) {
  failures += 1;
  console.error(`[FAIL] [${section}] ${msg}`);
}

const srcFiles = walkFiles("src", [".ts", ".tsx"]).filter(
  (f) => !f.endsWith(".test.ts") && !f.endsWith(".test.tsx")
);

// ---------------------------------------------------------------------------
// 1. TypeScript & debug hygiene in src/**/*.{ts,tsx} (0 @ts-ignore, 0 as any, 0 console.log)
// ---------------------------------------------------------------------------
let hygieneViolations = 0;
for (const file of srcFiles) {
  const text = readText(file);
  if (/@ts-(?:ignore|nocheck)\b/.test(text)) {
    fail("ts-hygiene", `${file} contains @ts-ignore or @ts-nocheck`);
    hygieneViolations += 1;
  }
  if (/\bas\s+any\b/.test(text)) {
    fail("ts-hygiene", `${file} contains unsafe 'as any' type assertion`);
    hygieneViolations += 1;
  }
  if (/\bconsole\.log\s*\(/.test(text) || /^\s*debugger\s*;?\s*$/m.test(text)) {
    fail("ts-hygiene", `${file} contains console.log() or debugger statement`);
    hygieneViolations += 1;
  }
}
if (hygieneViolations === 0) {
  pass("ts-hygiene", "0 @ts-ignore/@ts-nocheck/as any/console.log/debugger violations in src/");
}

// ---------------------------------------------------------------------------
// 2. Unstable inline fallback props (?? [] / ?? {}) on memoized components
// ---------------------------------------------------------------------------
const MEMOIZED_TAGS = [
  "ChatTimeline",
  "RightFilesPane",
  "RightChangesPane",
  "PromptComposer",
  "TerminalPane",
  "LeftSidebar",
  "SettingsModal",
  "SettingsModalChrome",
  "SettingsBrowserTab",
  "SettingsAgentsTab",
  "SettingsAgentCapabilitiesCard",
  "CenterHeader",
  "EpicDetailKanbanBoard",
  "EpicsOverviewBoard",
  "EpicsGroupedList",
  "RightWorkspaceDock",
  "RightBrowserNavbar",
  "RightBrowserBody",
  "NewSessionLandingView",
  "ComposerModelAndTargetStrip",
  "ComposerEnvironmentStrip",
  "QuickSessionStage",
  "FocusedSubSessionStage",
  "SidebarEpicRow",
  "SidebarQuickRow",
  "A2UISurfaceRenderer",
  "A2UIActionReceiptView",
];
const memoTagStartRe = new RegExp(
  `<(${MEMOIZED_TAGS.join("|")})\\b([\\s\\S]*?)\\/>`,
  "g"
);
const inlineFallbackLineRe = /^\s*[a-zA-Z0-9_]+\s*=\s*\{[^}]*\?\?\s*(?:\[\]|\{\})\s*\}/m;
let memoPropViolations = 0;
for (const file of srcFiles.filter((f) => f.endsWith(".tsx"))) {
  const text = readText(file);
  for (const m of text.matchAll(memoTagStartRe)) {
    if (inlineFallbackLineRe.test(m[2])) {
      fail(
        "memo-props",
        `${file} passes unstable inline '?? []' or '?? {}' prop to <${m[1]}>`
      );
      memoPropViolations += 1;
    }
  }
}
if (memoPropViolations === 0) {
  pass("memo-props", "No unstable inline ?? [] / ?? {} props passed to memoized components");
}

// ---------------------------------------------------------------------------
// 3. Zero production .unwrap() across ALL Rust modules (src-tauri/src & crates/agent-kanban-core/src)
// ---------------------------------------------------------------------------
const rustFiles = [
  ...walkFiles("src-tauri/src", [".rs"]),
  ...walkFiles("crates/agent-kanban-core/src", [".rs"]),
];
let unwrapViolations = 0;
for (const file of rustFiles) {
  const text = readText(file);
  const testStart = text.indexOf("\n#[cfg(test)]");
  const prodBody = testStart >= 0 ? text.slice(0, testStart) : text;
  const lines = prodBody.split("\n");
  for (let i = 0; i < lines.length; i++) {
    if (/\.unwrap\(\)/.test(lines[i])) {
      fail("rust-safety", `${file}:${i + 1} uses .unwrap() in production Rust code`);
      unwrapViolations += 1;
    }
  }
}
if (unwrapViolations === 0) {
  pass("rust-safety", `All ${rustFiles.length} Rust modules have 0 production .unwrap() calls`);
}

// ---------------------------------------------------------------------------
// 4. Refactoring sensor (Warn only): large Rust/TS files (> 500 lines)
// ---------------------------------------------------------------------------
let largeCount = 0;
for (const file of [...srcFiles, ...rustFiles]) {
  const lineCount = readText(file).split("\n").length;
  if (lineCount > 500) {
    largeCount += 1;
  }
}
if (largeCount > 0) {
  warn(
    "size-sensor",
    `${largeCount} TS/Rust source file(s) exceed 500 lines (non-blocking refactoring sensor; see ESLint max-lines & Clippy too_many_lines)`
  );
} else {
  pass("size-sensor", "All TS/Rust source files are <= 500 lines");
}

// ---------------------------------------------------------------------------
// 5. CSS modularization index check (src/styles.css <= 50 lines)
// ---------------------------------------------------------------------------
const cssFiles = walkFiles("src", [".css"]);
const stylesIndexLines = readText("src/styles.css").split("\n").length;
if (stylesIndexLines > 50) {
  fail(
    "css-budget",
    `src/styles.css has ${stylesIndexLines} lines (budget: 50). Keep CSS modular under src/styles/.`
  );
} else {
  pass("css-budget", `src/styles.css index is ${stylesIndexLines} lines across ${cssFiles.length} CSS files`);
}

console.log("");
if (failures > 0) {
  console.error(`Codebase quality lint failed with ${failures} error(s).`);
  process.exit(1);
} else {
  console.log("Codebase quality lint passed with 0 errors.");
  process.exit(0);
}
