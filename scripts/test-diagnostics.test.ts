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
      classifyDiagnostic('MCP server unavailable server_name="notion"')
    ).toMatchObject({
      severity: "warning",
      category: "mcp_auth_or_startup",
      serviceName: "notion",
    });

    expect(
      classifyDiagnostic("MCP client for `suno` failed to start: AuthRequired")
    ).toMatchObject({
      severity: "warning",
      category: "mcp_auth_or_startup",
      serviceName: "suno",
      recoveryHint:
        "codex mcp list で suno の登録を確認し、登録済みなら codex mcp login suno（未登録の自動検出MCPは codex mcp add suno --url <URL> 後に login、不要なら設定で無効化）",
    });

    expect(
      classifyDiagnostic("MCP client failed to start: AuthRequired").recoveryHint
    ).toContain("codex mcp list");

    expect(
      classifyDiagnostic("MCP server `storiiva` startup still pending; omitted from this turn")
    ).toMatchObject({
      severity: "info",
      category: "mcp_wait",
      label: "起動待ち",
      serviceName: "storiiva",
    });

    expect(
      classifyDiagnostic("config.toml: unrecognized key network_access")
    ).toMatchObject({
      severity: "warning",
      category: "config_warning",
      recoveryHint:
        "config.toml の無効なトップレベル network_access は削除してください（通信を明示的に許可したい場合のみ [sandbox_workspace_write] 配下へ移動）",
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

  test("reproduces anonymized 16-line real log with duplicates, trimmed config.toml lines, and wait notices", () => {
    // Models Rust `spawn_stderr_reader` output after `.trim()` on each line from the user report.
    const entries: SessionLogEntry[] = [
      stderrEntry("d01", "Reading prompt from stdin..."),
      stderrEntry("d02", "WARNING: approval_policy=\"on-request\" is ignored in non-interactive exec."),
      stderrEntry("d03", "- To approve commands interactively, use app-server."),
      stderrEntry("d04", "- To auto-approve inside worktree, pass auto_approve."),
      stderrEntry("d05", "- To run read-only, pass plan_only."),
      stderrEntry("d06", "WARNING: config.toml:2: unrecognized top-level key"),
      stderrEntry("d07", "user (/Users/example/.codex/config.toml): network_access = true is ignored."),
      stderrEntry("d08", "network_access = true"),
      stderrEntry("d09", "WARNING: config.toml:339: feature `chronicle` is under development"),
      stderrEntry("d10", "2026-12-14T00:40:01.100Z WARN MCP client for `notion` failed to start: AuthRequired"),
      stderrEntry("d11", "2026-12-14T00:40:01.150Z WARN MCP client for `notion` failed to start: AuthRequired"),
      stderrEntry("d12", "2026-12-14T00:40:01.200Z WARN MCP client for `suno` failed to start: AuthRequired"),
      stderrEntry("d13", "2026-12-14T00:40:01.250Z WARN MCP client for `suno` failed to start: AuthRequired"),
      stderrEntry("d14", '2026-12-14T00:40:01.300Z WARN MCP server unavailable server_name="suno"'),
      stderrEntry("d15", "2026-12-14T00:40:01.400Z INFO MCP server `storiiva` startup still pending; omitted from this turn"),
      stderrEntry("d16", "2026-12-14T00:40:01.500Z INFO MCP server `unreal-mcp` startup still pending; omitted from this turn"),
    ];
    expect(entries.length).toBe(16);

    const aggregated = aggregateDiagnosticEntries(entries);
    expect(aggregated.length).toBe(9);

    expect(aggregated[0]?.classification.severity).toBe("info");
    expect(aggregated[0]?.classification.category).toBe("stdin_info");

    // Approval warning + 3 `- To ...` lines coalesced into 1 item
    expect(aggregated[1]?.classification.category).toBe("approval_warning");
    expect(aggregated[1]?.details[0]).toContain("- To run read-only, pass plan_only.");

    // Config warning + trimmed `user (.../config.toml): ... is ignored.` + `network_access = true` coalesced into 1 item
    expect(aggregated[2]?.classification.category).toBe("config_warning");
    expect(aggregated[2]?.details[0]).toContain("user (/Users/example/.codex/config.toml): network_access = true is ignored.");
    expect(aggregated[2]?.details[0]).toContain("network_access = true");
    expect(aggregated[2]?.classification.recoveryHint).toContain("削除");
    expect(aggregated[2]?.classification.recoveryHint).toContain("[sandbox_workspace_write]");

    // Notion and Suno duplicate AuthRequired logs deduplicate separately, and `suno` unavailable stays distinct
    expect(aggregated.some((i) => i.classification.serviceName === "unavailable")).toBe(false);
    const notionAuth = aggregated.find(
      (i) => i.classification.serviceName === "notion" && i.details[0]?.includes("AuthRequired")
    );
    expect(notionAuth?.count).toBe(2);

    const sunoAuth = aggregated.find(
      (i) => i.classification.serviceName === "suno" && i.details[0]?.includes("AuthRequired")
    );
    expect(sunoAuth?.count).toBe(2);
    expect(sunoAuth?.classification.recoveryHint).toContain("codex mcp list");
    expect(sunoAuth?.classification.recoveryHint).toContain("codex mcp add suno");

    const sunoUnavailable = aggregated.find(
      (i) => i.classification.serviceName === "suno" && i.details[0]?.includes("unavailable")
    );
    expect(sunoUnavailable?.count).toBe(1);

    // Storiiva and unreal-mcp startup pending notices classify as `mcp_wait`
    expect(
      aggregated.find((i) => i.classification.serviceName === "storiiva")?.classification.category
    ).toBe("mcp_wait");
    expect(
      aggregated.find((i) => i.classification.serviceName === "unreal-mcp")?.classification.category
    ).toBe("mcp_wait");

    // Diagnostics alone never classify as execution failure
    expect(aggregated.every((item) => item.classification.severity !== "error")).toBe(true);
  });

  test("synthetic: never mis-aggregates different turns, different messages, or different services", () => {
    const notion = classifyDiagnostic("MCP:notion startup failed: 401 Unauthorized");
    const suno = classifyDiagnostic("MCP:suno startup failed: 401 Unauthorized");
    expect(normalizeDiagnosticKey("MCP:notion startup failed: 401 Unauthorized", notion)).not.toBe(
      normalizeDiagnosticKey("MCP:suno startup failed: 401 Unauthorized", suno)
    );

    const sunoAuth = classifyDiagnostic("MCP client for `suno` failed to start: AuthRequired");
    const sunoUnavailable = classifyDiagnostic('MCP server unavailable server_name="suno"');
    expect(
      normalizeDiagnosticKey("MCP client for `suno` failed to start: AuthRequired", sunoAuth)
    ).not.toBe(
      normalizeDiagnosticKey('MCP server unavailable server_name="suno"', sunoUnavailable)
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
