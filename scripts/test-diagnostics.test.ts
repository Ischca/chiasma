import { describe, expect, test } from "bun:test";
import {
  aggregateDiagnosticEntries,
  classifyDiagnostic,
  normalizeDiagnosticKey,
} from "../src/lib/diagnostics";
import { findFailureDiagnostic } from "../src/lib/executionError";
import type { SessionLogEntry } from "../src/types/kanban";

function stderrEntry(id: string, content: string, managedRun = 1): SessionLogEntry {
  return {
    id,
    role: "tool",
    timestamp: "",
    content,
    eventKind: "stderr_line",
    isError: false,
    managedRun,
  };
}

describe("diagnostics classification and deduplication", () => {
  test("classifies stdin notice, approval warning, config warning, mcp wait/auth, and turn failure", () => {
    expect(classifyDiagnostic("Reading prompt from stdin...")).toMatchObject({
      severity: "info",
      category: "stdin_info",
      label: "標準入力",
    });

    expect(classifyDiagnostic("Starting MCP server 'chiasma-mcp'")).toMatchObject({
      severity: "info",
      category: "mcp_wait",
      serviceName: "chiasma-mcp",
    });

    expect(
      classifyDiagnostic("WARNING: approval_policy=\"on-request\" conflicts with non-interactive exec")
    ).toMatchObject({
      severity: "warning",
      category: "approval_warning",
      label: "承認警告",
    });

    expect(
      classifyDiagnostic("Invalid optional setting in config.toml: model_reasoning_effort")
    ).toMatchObject({
      severity: "warning",
      category: "config_warning",
      label: "設定警告",
    });

    expect(
      classifyDiagnostic("MCP:notion startup failed: 401 Unauthorized (auth required)")
    ).toMatchObject({
      severity: "warning",
      category: "mcp_auth_or_startup",
      serviceName: "notion",
      recoveryHint: "再認証: codex mcp login notion（不要な場合は設定で無効化）",
    });

    expect(
      classifyDiagnostic("config.toml: unrecognized key network_access")
    ).toMatchObject({
      severity: "warning",
      category: "config_warning",
      recoveryHint: "config.toml の network_access は [sandbox_workspace_write] 配下へ移動してください",
    });

    expect(
      classifyDiagnostic("feature chronicle is under development")
    ).toMatchObject({
      severity: "warning",
      category: "config_warning",
      recoveryHint: "開発中フラグ (codex features list) の警告です。不要なら [features] から削除してください",
    });

    expect(classifyDiagnostic("プロセスが終了コード 1 で終了しました", true)).toMatchObject({
      severity: "error",
      category: "turn_failure",
      label: "実行失敗",
    });
  });

  test("reproduces 16 noisy diagnostics in one turn and collapses duplicates while preserving details", () => {
    const entries: SessionLogEntry[] = [
      stderrEntry("d1", "Reading prompt from stdin..."),
      stderrEntry("d2", "WARNING: approval_policy=\"on-request\" is ignored in exec"),
      stderrEntry("d3", "  Use ask_permission with app-server for interactive cards."),
      // 7 repeated timestamped notion MCP auth failures
      ...Array.from({ length: 7 }, (_, i) =>
        stderrEntry(
          `n-${i}`,
          `2026-12-14T00:43:1${i}.123Z WARN MCP:notion auth failed (pid=${1000 + i}, 120ms): 401 Unauthorized`
        )
      ),
      // 4 repeated suno MCP timeout warnings
      ...Array.from({ length: 4 }, (_, i) =>
        stderrEntry(
          `s-${i}`,
          `2026-12-14T00:43:2${i}.456Z WARN MCP:suno startup timed out after 5000ms`
        )
      ),
      // 2 repeated config.toml warnings
      stderrEntry("c-1", "2026-12-14T00:43:30.000Z config.toml: unknown key foo"),
      stderrEntry("c-2", "2026-12-14T00:43:31.000Z config.toml: unknown key foo"),
    ];
    expect(entries.length).toBe(16);

    const aggregated = aggregateDiagnosticEntries(entries);
    expect(aggregated.length).toBe(5);
    expect(aggregated[0]?.classification.severity).toBe("info");
    expect(aggregated[0]?.count).toBe(1);

    // Multi-line approval warning coalesced into 1 item
    expect(aggregated[1]?.classification.category).toBe("approval_warning");
    expect(aggregated[1]?.details[0]).toContain("Use ask_permission with app-server");

    // Notion and Suno are NOT merged together
    expect(aggregated[2]?.classification.serviceName).toBe("notion");
    expect(aggregated[2]?.count).toBe(7);
    expect(aggregated[2]?.details.length).toBe(7);

    expect(aggregated[3]?.classification.serviceName).toBe("suno");
    expect(aggregated[3]?.count).toBe(4);

    expect(aggregated[4]?.classification.category).toBe("config_warning");
    expect(aggregated[4]?.count).toBe(2);

    // Diagnostics alone never classify as execution failure
    expect(aggregated.every((item) => item.classification.severity !== "error")).toBe(true);
  });

  test("never mis-aggregates different turns or different services", () => {
    const notion = classifyDiagnostic("MCP:notion startup failed: 401 Unauthorized");
    const suno = classifyDiagnostic("MCP:suno startup failed: 401 Unauthorized");
    expect(normalizeDiagnosticKey("MCP:notion startup failed: 401 Unauthorized", notion)).not.toBe(
      normalizeDiagnosticKey("MCP:suno startup failed: 401 Unauthorized", suno)
    );

    const turn1 = aggregateDiagnosticEntries([
      stderrEntry("t1-1", "MCP:notion startup failed: 401 Unauthorized", 1),
    ]);
    const turn2 = aggregateDiagnosticEntries([
      stderrEntry("t2-1", "MCP:notion startup failed: 401 Unauthorized", 2),
    ]);
    expect(turn1.length).toBe(1);
    expect(turn2.length).toBe(1);
    expect(turn1[0]?.count).toBe(1);
    expect(turn2[0]?.count).toBe(1);
  });

  test("preserves findFailureDiagnostic root-cause detection for generic exit errors", () => {
    const logs: SessionLogEntry[] = [
      stderrEntry("s1", "Reading prompt from stdin...", 7),
      stderrEntry("s2", "ERROR: authentication required (401 Unauthorized)", 7),
      {
        id: "fail-1",
        role: "assistant",
        timestamp: "",
        content: "プロセスが終了コード 1 で終了しました",
        eventKind: "turn_failed",
        isError: true,
        managedRun: 7,
      },
    ];
    const found = findFailureDiagnostic(logs, logs[2]);
    expect(found?.id).toBe("s2");
  });
});
