use crate::DesktopAppState;
use agent_kanban_core::{
    harness2::{HarnessComponentKind, HarnessProfile},
    json::{escape_json_str, JsonValue},
    lock_or_recover,
};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectivityNodeStatus {
    Connected,
    Degraded,
    Disconnected,
}

impl ConnectivityNodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Degraded => "degraded",
            Self::Disconnected => "disconnected",
        }
    }

    pub fn min_status(self, other: Self) -> Self {
        match (self, other) {
            (Self::Disconnected, _) | (_, Self::Disconnected) => Self::Disconnected,
            (Self::Degraded, _) | (_, Self::Degraded) => Self::Degraded,
            _ => Self::Connected,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConnectivityNode {
    pub id: String,
    pub title: String,
    pub layer: String,
    pub status: ConnectivityNodeStatus,
    pub summary: String,
    pub detail: Option<String>,
    pub fix_target: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ConnectivityEdge {
    pub from: String,
    pub to: String,
    pub label: String,
    pub status: ConnectivityNodeStatus,
}

#[derive(Debug, Clone)]
pub struct ConnectivityReport {
    pub overall: &'static str,
    pub nodes: Vec<ConnectivityNode>,
    pub edges: Vec<ConnectivityEdge>,
}

impl ConnectivityReport {
    pub fn to_json_string(&self) -> String {
        let nodes_json: Vec<String> = self
            .nodes
            .iter()
            .map(|n| {
                let detail = n
                    .detail
                    .as_ref()
                    .map(|d| format!(r#","detail":"{}""#, escape_json_str(d)))
                    .unwrap_or_default();
                let fix_target = n
                    .fix_target
                    .as_ref()
                    .map(|f| format!(r#","fixTarget":"{}""#, escape_json_str(f)))
                    .unwrap_or_default();
                format!(
                    r#"{{"id":"{}","title":"{}","layer":"{}","status":"{}","summary":"{}"{}{}}}"#,
                    escape_json_str(&n.id),
                    escape_json_str(&n.title),
                    escape_json_str(&n.layer),
                    n.status.as_str(),
                    escape_json_str(&n.summary),
                    detail,
                    fix_target
                )
            })
            .collect();
        let edges_json: Vec<String> = self
            .edges
            .iter()
            .map(|e| {
                format!(
                    r#"{{"from":"{}","to":"{}","label":"{}","status":"{}"}}"#,
                    escape_json_str(&e.from),
                    escape_json_str(&e.to),
                    escape_json_str(&e.label),
                    e.status.as_str()
                )
            })
            .collect();
        format!(
            r#"{{"overall":"{}","nodes":[{}],"edges":[{}]}}"#,
            self.overall,
            nodes_json.join(","),
            edges_json.join(",")
        )
    }

    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::parse(&self.to_json_string()).unwrap_or(JsonValue::Null)
    }
}

#[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
pub fn inspect_connectivity(state: &DesktopAppState) -> ConnectivityReport {
    let repo_path = state.current_repo_path();
    let repo_root = Path::new(&repo_path);
    let now = crate::now_epoch_secs();

    // 1. L2 Repo Instructions & Harness²
    let native_files = HarnessProfile::discover_repo_instruction_files(repo_root);
    let (has_scripts, has_guardrails, has_memory, profile_ver) = {
        let profile = lock_or_recover(&state.harness_profile);
        let scripts = profile
            .get_component(&HarnessComponentKind::Scripts)
            .map(|c| !c.content.trim().is_empty())
            .unwrap_or(false);
        let guardrails = profile
            .get_component(&HarnessComponentKind::Guardrails)
            .map(|c| !c.content.trim().is_empty())
            .unwrap_or(false);
        let memory = profile
            .get_component(&HarnessComponentKind::Memory)
            .map(|c| !c.content.trim().is_empty())
            .unwrap_or(false);
        (scripts, guardrails, memory, profile.total_version())
    };
    let repo_node = if !native_files.is_empty() || has_scripts || has_guardrails {
        let mut active_parts = Vec::new();
        if has_scripts {
            active_parts.push("検証スクリプト");
        }
        if has_guardrails {
            active_parts.push("ガードレール");
        }
        if has_memory {
            active_parts.push("メモリ");
        }
        let parts_label = if active_parts.is_empty() {
            "自動プロファイル待機中".to_string()
        } else {
            active_parts.join("・")
        };
        ConnectivityNode {
            id: "repo_instructions".to_string(),
            title: "リポジトリ規約 & 自動プロファイル".to_string(),
            layer: "L2".to_string(),
            status: ConnectivityNodeStatus::Connected,
            summary: format!(
                "規約ガイド {}件 / Harness² v{}（{}）",
                native_files.len(),
                profile_ver,
                parts_label
            ),
            detail: if native_files.is_empty() {
                Some("自動プロファイル済み Harness² が有効です（CLAUDE.md / AGENTS.md 未検出）".to_string())
            } else {
                Some(format!("検出された規約ファイル: {}", native_files.join(", ")))
            },
            fix_target: None,
        }
    } else {
        ConnectivityNode {
            id: "repo_instructions".to_string(),
            title: "リポジトリ規約 & 自動プロファイル".to_string(),
            layer: "L2".to_string(),
            status: ConnectivityNodeStatus::Degraded,
            summary: "リポジトリ規約ファイルおよび Harness² スクリプトが未設定です".to_string(),
            detail: Some("AGENTS.md / CLAUDE.md を追加するか Harness² Propose を実行してください".to_string()),
            fix_target: Some("harness".to_string()),
        }
    };

    // 2. L3 Epic Context Spine
    let kanban_mcp_enabled = lock_or_recover(&state.tool_registry).is_enabled("kanban_mcp");
    let chiasma_dir_ok = repo_root.join(".chiasma").is_dir() || repo_root.is_dir();
    let active_cooldowns = lock_or_recover(&state.model_cooldowns)
        .values()
        .filter(|c| c.until_epoch > now)
        .count();
    let (epic_count, session_count) = {
        let spine = lock_or_recover(&state.context_spine);
        (spine.epics.len(), spine.sessions.len())
    };
    let epic_node = if !chiasma_dir_ok {
        ConnectivityNode {
            id: "epic_context_spine".to_string(),
            title: "Epic 共有ホワイトボード".to_string(),
            layer: "L3".to_string(),
            status: ConnectivityNodeStatus::Disconnected,
            summary: ".chiasma/context-spine.json を保存するリポジトリにアクセスできません".to_string(),
            detail: Some(repo_path.clone()),
            fix_target: Some("workspace".to_string()),
        }
    } else if !kanban_mcp_enabled {
        ConnectivityNode {
            id: "epic_context_spine".to_string(),
            title: "Epic 共有ホワイトボード".to_string(),
            layer: "L3".to_string(),
            status: ConnectivityNodeStatus::Degraded,
            summary: format!("{}件の Epic を保持中（kanban_mcp が無効です）", epic_count),
            detail: Some("chiasma_epic_read / upsert を利用するにはツール設定で kanban_mcp を有効化してください".to_string()),
            fix_target: Some("tools".to_string()),
        }
    } else {
        ConnectivityNode {
            id: "epic_context_spine".to_string(),
            title: "Epic 共有ホワイトボード".to_string(),
            layer: "L3".to_string(),
            status: ConnectivityNodeStatus::Connected,
            summary: format!("{}件の Epic を MCP ＆ /api/epic/board で同期中", epic_count),
            detail: Some("保存先: .chiasma/context-spine.json".to_string()),
            fix_target: None,
        }
    };

    // 3. L4 Cross-Provider Continuity
    let toolchains = state.get_toolchains();
    let available_agents: Vec<String> = toolchains
        .iter()
        .filter(|t| t.available && matches!(t.id.as_str(), "claude_code" | "codex" | "antigravity"))
        .map(|t| t.id.clone())
        .collect();
    let continuity_node = if available_agents.is_empty() {
        ConnectivityNode {
            id: "cross_provider_continuity".to_string(),
            title: "異種モデル間 TurnDigest 同期".to_string(),
            layer: "L4".to_string(),
            status: ConnectivityNodeStatus::Degraded,
            summary: format!(
                "セッション台帳 {}件を追跡中（利用可能な CLI プロバイダ未検出）",
                session_count
            ),
            detail: Some("claude / codex / antigravity のいずれかの CLI を設定してください".to_string()),
            fix_target: Some("providers".to_string()),
        }
    } else if !kanban_mcp_enabled {
        ConnectivityNode {
            id: "cross_provider_continuity".to_string(),
            title: "異種モデル間 TurnDigest 同期".to_string(),
            layer: "L4".to_string(),
            status: ConnectivityNodeStatus::Degraded,
            summary: format!(
                "セッション台帳 {}件 / 利用可能 [{}]（chiasma_read_turn_context 無効）",
                session_count,
                available_agents.join(", ")
            ),
            detail: Some("過去の生ログ参照には kanban_mcp の有効化が必要です".to_string()),
            fix_target: Some("tools".to_string()),
        }
    } else {
        ConnectivityNode {
            id: "cross_provider_continuity".to_string(),
            title: "異種モデル間 TurnDigest 同期".to_string(),
            layer: "L4".to_string(),
            status: ConnectivityNodeStatus::Connected,
            summary: format!(
                "セッション台帳 {}件 / 差分カプセル同期稼働中（{}）",
                session_count,
                available_agents.join(", ")
            ),
            detail: Some("A -> B -> A 差分カプセル同期と外部変更ファイル通知が有効です".to_string()),
            fix_target: None,
        }
    };

    // 4. Autonomy Engine Parity (Direct / Orchestrator / Goal / Subagent)
    let bridge_port = state.bridge_port_number();
    let has_token = !state.auth_token.trim().is_empty();
    let parity_node = if bridge_port > 0 && has_token {
        ConnectivityNode {
            id: "autonomy_engine_parity".to_string(),
            title: "自走エンジン配線統一".to_string(),
            layer: "Engines".to_string(),
            status: ConnectivityNodeStatus::Connected,
            summary: format!(
                "ローカルブリッジ 127.0.0.1:{} 稼働中（Direct / Orchestrator / Goal / Subagent 共通）",
                bridge_port
            ),
            detail: Some(
                "CHIASMA_BRIDGE_URL・認証トークン・HarnessCrossCompiler・決定論検証ゲートが有効です"
                    .to_string(),
            ),
            fix_target: None,
        }
    } else {
        ConnectivityNode {
            id: "autonomy_engine_parity".to_string(),
            title: "自走エンジン配線統一".to_string(),
            layer: "Engines".to_string(),
            status: ConnectivityNodeStatus::Disconnected,
            summary: "ローカルブリッジのポートまたは認証トークンが未初期化です".to_string(),
            detail: None,
            fix_target: Some("server".to_string()),
        }
    };

    // 5. L1 Multi-Model Failover & Cooldown Ledger
    let failover_node = if available_agents.is_empty() {
        ConnectivityNode {
            id: "multi_model_failover".to_string(),
            title: "モデル健全性 & フェイルオーバー".to_string(),
            layer: "L1".to_string(),
            status: ConnectivityNodeStatus::Disconnected,
            summary: "実行・フェイルオーバーに利用できる CLI プロバイダがありません".to_string(),
            detail: None,
            fix_target: Some("providers".to_string()),
        }
    } else if active_cooldowns > 0 {
        ConnectivityNode {
            id: "multi_model_failover".to_string(),
            title: "モデル健全性 & フェイルオーバー".to_string(),
            layer: "L1".to_string(),
            status: ConnectivityNodeStatus::Degraded,
            summary: format!(
                "クールダウン中のモデル {}件 / 利用可能プロバイダ {}件",
                active_cooldowns,
                available_agents.len()
            ),
            detail: Some("クールダウン解除または auto_failover ポリシーで自動切替できます".to_string()),
            fix_target: Some("providers".to_string()),
        }
    } else {
        ConnectivityNode {
            id: "multi_model_failover".to_string(),
            title: "モデル健全性 & フェイルオーバー".to_string(),
            layer: "L1".to_string(),
            status: ConnectivityNodeStatus::Connected,
            summary: format!(
                "クールダウン 0件 / {}件のプロバイダが待機中（{}）",
                available_agents.len(),
                available_agents.join(", ")
            ),
            detail: Some("レート制限分類・フェイルオーバーポリシー（手動 / 自動切替 / 回復待機）が有効です".to_string()),
            fix_target: None,
        }
    };

    let edges = vec![
        ConnectivityEdge {
            from: "repo_instructions".to_string(),
            to: "epic_context_spine".to_string(),
            label: "L2 -> L3".to_string(),
            status: repo_node.status.min_status(epic_node.status),
        },
        ConnectivityEdge {
            from: "epic_context_spine".to_string(),
            to: "cross_provider_continuity".to_string(),
            label: "L3 -> L4".to_string(),
            status: epic_node.status.min_status(continuity_node.status),
        },
        ConnectivityEdge {
            from: "cross_provider_continuity".to_string(),
            to: "autonomy_engine_parity".to_string(),
            label: "L4 -> Engines".to_string(),
            status: continuity_node.status.min_status(parity_node.status),
        },
        ConnectivityEdge {
            from: "multi_model_failover".to_string(),
            to: "autonomy_engine_parity".to_string(),
            label: "L1 -> Engines".to_string(),
            status: failover_node.status.min_status(parity_node.status),
        },
    ];

    let nodes = vec![
        repo_node,
        epic_node,
        continuity_node,
        parity_node,
        failover_node,
    ];
    let overall = if nodes
        .iter()
        .any(|n| n.status == ConnectivityNodeStatus::Disconnected)
    {
        "broken"
    } else if nodes
        .iter()
        .any(|n| n.status == ConnectivityNodeStatus::Degraded)
    {
        "degraded"
    } else {
        "healthy"
    };

    ConnectivityReport {
        overall,
        nodes,
        edges,
    }
}
