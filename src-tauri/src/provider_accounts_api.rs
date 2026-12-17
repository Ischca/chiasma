//! `/api/providers/accounts/*` のハンドラと、状態 JSON に載せるアカウント表示モデル。
//!
//! フロントから受け取るのは `agent`・`account_id`・表示名だけ。パスは登録情報から引く。

use crate::provider_accounts::{
    self as accounts, AccountEnv, AccountKind, AccountRecord, DefaultDirs, DEFAULT_ACCOUNT_ID,
};
use crate::providers::{providers_to_json_string, ProviderAuthQuotaStatus};
use crate::DesktopAppState;
use agent_kanban_core::json::{escape_json_str, JsonValue as J};
use std::{process::Command, time::Duration};

/// 1アカウント分の状態（`accounts[]` の要素）。
#[derive(Debug, Clone)]
pub struct AccountView {
    pub id: String,
    pub label: String,
    pub kind: AccountKind,
    pub active: bool,
    pub logged_in: bool,
    pub account_email: Option<String>,
    pub plan_label: Option<String>,
    pub remaining_percent: Option<u32>,
    pub usage_summary: String,
    pub login_command: String,
}

impl AccountView {
    #[must_use]
    pub fn json(&self) -> J {
        let opt_str = |v: &Option<String>| v.clone().map(J::Str).unwrap_or(J::Null);
        let fields = [
            ("id", J::Str(self.id.clone())),
            ("label", J::Str(self.label.clone())),
            ("kind", J::Str(self.kind.as_str().to_string())),
            ("active", J::Bool(self.active)),
            ("logged_in", J::Bool(self.logged_in)),
            ("account_email", opt_str(&self.account_email)),
            ("plan_label", opt_str(&self.plan_label)),
            (
                "remaining_percent",
                self.remaining_percent
                    .map(|n| J::Number(f64::from(n)))
                    .unwrap_or(J::Null),
            ),
            ("usage_summary", J::Str(self.usage_summary.clone())),
            ("login_command", J::Str(self.login_command.clone())),
            ("removable", J::Bool(self.kind == AccountKind::Managed)),
        ];
        J::Object(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
}

/// プロバイダー状態に追加するアカウント情報。
#[derive(Debug, Clone)]
pub struct ProviderAccountsInfo {
    pub active_account_id: String,
    pub multi_account_supported: bool,
    pub multi_account_unsupported_reason: Option<String>,
    pub accounts: Vec<AccountView>,
}

impl Default for ProviderAccountsInfo {
    fn default() -> Self {
        Self {
            active_account_id: DEFAULT_ACCOUNT_ID.to_string(),
            multi_account_supported: true,
            multi_account_unsupported_reason: None,
            accounts: Vec::new(),
        }
    }
}

/// 1アカウント分の状態に、登録情報とログインコマンドを添えたもの。
pub struct AccountProbe {
    pub record: AccountRecord,
    pub status: ProviderAuthQuotaStatus,
    pub login_command: String,
}

/// アカウントごとの状態を1つのプロバイダー状態にまとめる。既存フィールドはアクティブなアカウントの値。
#[must_use]
pub fn assemble_provider_status(
    agent: &str,
    probes: Vec<AccountProbe>,
    active_id: &str,
) -> ProviderAuthQuotaStatus {
    let active_idx = probes
        .iter()
        .position(|p| p.record.id == active_id)
        .unwrap_or(0);
    let active_id = probes[active_idx].record.id.clone();
    let views = probes
        .iter()
        .map(|p| AccountView {
            id: p.record.id.clone(),
            label: p.record.label.clone(),
            kind: p.record.kind,
            active: p.record.id == active_id,
            logged_in: p.status.logged_in,
            account_email: p.status.account_email.clone(),
            plan_label: p.status.plan_label.clone(),
            remaining_percent: p.status.remaining_percent,
            usage_summary: p.status.usage_summary.clone(),
            login_command: p.login_command.clone(),
        })
        .collect();
    let active = probes.into_iter().nth(active_idx);
    let Some(AccountProbe {
        mut status,
        login_command,
        ..
    }) = active
    else {
        unreachable!("probes is non-empty")
    };
    status.login_command_hint = login_command;
    status.accounts_info = ProviderAccountsInfo {
        active_account_id: active_id,
        multi_account_supported: accounts::multi_account_unsupported_reason(agent).is_none(),
        multi_account_unsupported_reason: accounts::multi_account_unsupported_reason(agent)
            .map(str::to_string),
        accounts: views,
    };
    status
}

fn err_json(message: &str) -> String {
    format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(message))
}

fn body_field(body: &str, key: &str) -> String {
    J::parse(body)
        .ok()
        .and_then(|v| v.get(key).and_then(J::as_str).map(str::to_string))
        .unwrap_or_default()
}

fn refreshed_providers(state: &DesktopAppState) -> Vec<ProviderAuthQuotaStatus> {
    state.invalidate_provider_status_cache();
    let providers = state.get_provider_statuses(false);
    state.notify_chia_provider_statuses_updated(&providers);
    providers
}

fn require_agent(agent: &str) -> Result<(), String> {
    if accounts::is_known_agent(agent) {
        Ok(())
    } else {
        Err(format!("未対応のエージェントです: {agent}"))
    }
}

/// `POST /api/providers/accounts/add`
#[must_use]
pub fn handle_add(state: &DesktopAppState, body: &str) -> String {
    let agent = body_field(body, "agent");
    let label = body_field(body, "label");
    let result = require_agent(&agent)
        .and_then(|()| accounts::add_account(&state.chiasma_home_dir(), &DefaultDirs::detect(), &agent, &label));
    let record = match result {
        Ok(r) => r,
        Err(e) => return err_json(&e),
    };
    let providers = refreshed_providers(state);
    let account = providers
        .iter()
        .find(|p| p.id == agent)
        .and_then(|p| p.accounts_info.accounts.iter().find(|a| a.id == record.id))
        .map(AccountView::json)
        .unwrap_or(J::Null);
    format!(
        r#"{{"status":"ok","account":{},"providers":{}}}"#,
        account.to_json_string(),
        providers_to_json_string(&providers)
    )
}

/// `POST /api/providers/accounts/activate`
#[must_use]
pub fn handle_activate(state: &DesktopAppState, body: &str) -> String {
    let agent = body_field(body, "agent");
    let account_id = body_field(body, "account_id");
    let result = require_agent(&agent)
        .and_then(|()| accounts::activate_account(&state.chiasma_home_dir(), &agent, &account_id));
    if let Err(e) = result {
        return err_json(&e);
    }
    format!(
        r#"{{"status":"ok","providers":{}}}"#,
        providers_to_json_string(&refreshed_providers(state))
    )
}

/// `POST /api/providers/accounts/remove`（ベストエフォートでログアウトしてから削除する）
#[must_use]
pub fn handle_remove(state: &DesktopAppState, body: &str) -> String {
    let agent = body_field(body, "agent");
    let account_id = body_field(body, "account_id");
    if let Err(e) = require_agent(&agent) {
        return err_json(&e);
    }
    let home = state.chiasma_home_dir();
    if account_id == DEFAULT_ACCOUNT_ID {
        return err_json("デフォルトのアカウントは削除できません");
    }
    if let Ok(env) = accounts::resolve_account_env(&home, &DefaultDirs::detect(), &agent, &account_id) {
        best_effort_logout(state, &agent, &env);
    }
    if let Err(e) = accounts::remove_account(&home, &agent, &account_id) {
        return err_json(&e);
    }
    format!(
        r#"{{"status":"ok","providers":{}}}"#,
        providers_to_json_string(&refreshed_providers(state))
    )
}

fn best_effort_logout(state: &DesktopAppState, agent: &str, env: &AccountEnv) {
    let Some(args) = accounts::logout_args(agent) else {
        return;
    };
    let bin = agent_kanban_core::lock_or_recover(&state.toolchains)
        .iter()
        .find(|t| t.id == agent && t.available)
        .and_then(|t| t.binary_path.clone());
    let Some(bin) = bin else { return };
    let mut cmd = Command::new(bin);
    cmd.args(args);
    for (k, v) in &env.env {
        cmd.env(k, v);
    }
    let _ = agent_kanban_core::run_command_bounded(cmd, Duration::from_secs(8), 64 * 1024);
}

/// `POST /api/providers/login-terminal`（`account_id` 省略時はアクティブなアカウント）
#[must_use]
pub fn handle_login_terminal(state: &DesktopAppState, body: &str) -> String {
    let agent = body_field(body, "agent");
    let account_id = Some(body_field(body, "account_id")).filter(|s| !s.is_empty());
    match crate::providers::launch_login_in_external_terminal(
        &state.chiasma_home_dir(),
        &agent,
        account_id.as_deref(),
    ) {
        Ok(command) => format!(r#"{{"status":"ok","command":"{}"}}"#, escape_json_str(&command)),
        Err(e) => err_json(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ProviderAuthQuotaStatus;

    fn status(logged_in: bool, email: &str) -> ProviderAuthQuotaStatus {
        let mut s = crate::providers::blank_status_for_tests("claude_code");
        s.logged_in = logged_in;
        s.account_email = Some(email.to_string());
        s.usage_summary = email.to_string();
        s
    }

    fn probe(id: &str, kind: AccountKind, logged_in: bool) -> AccountProbe {
        AccountProbe {
            record: AccountRecord {
                id: id.to_string(),
                label: id.to_string(),
                kind,
            },
            status: status(logged_in, id),
            login_command: format!("login-{id}"),
        }
    }

    #[test]
    fn assemble_uses_active_account_for_top_level_fields() {
        let merged = assemble_provider_status(
            "claude_code",
            vec![
                probe("default", AccountKind::Default, true),
                probe("a1", AccountKind::Managed, false),
            ],
            "a1",
        );
        assert_eq!(merged.account_email.as_deref(), Some("a1"));
        assert!(!merged.logged_in);
        assert_eq!(merged.login_command_hint, "login-a1");
        let info = &merged.accounts_info;
        assert_eq!(info.active_account_id, "a1");
        assert!(info.multi_account_supported && info.multi_account_unsupported_reason.is_none());
        assert_eq!(info.accounts.len(), 2);
        assert!(info.accounts[1].active && !info.accounts[0].active);

        let fallback = assemble_provider_status(
            "claude_code",
            vec![probe("default", AccountKind::Default, true)],
            "gone",
        );
        assert_eq!(fallback.accounts_info.active_account_id, "default");
    }

    #[test]
    fn status_json_has_account_fields() {
        let merged = assemble_provider_status(
            "antigravity",
            vec![probe("default", AccountKind::Default, true)],
            "default",
        );
        let json = J::parse(&merged.json().to_json_string()).unwrap();
        assert_eq!(json.get("active_account_id").and_then(J::as_str), Some("default"));
        assert_eq!(json.get("multi_account_supported").and_then(J::as_bool), Some(false));
        assert!(json
            .get("multi_account_unsupported_reason")
            .and_then(J::as_str)
            .is_some());
        let acct = &json.get("accounts").and_then(J::as_array).unwrap()[0];
        for key in [
            "id", "label", "kind", "active", "logged_in", "account_email", "plan_label",
            "remaining_percent", "usage_summary", "login_command", "removable",
        ] {
            assert!(acct.get(key).is_some(), "missing {key}");
        }
        assert_eq!(acct.get("kind").and_then(J::as_str), Some("default"));
        assert_eq!(acct.get("removable").and_then(J::as_bool), Some(false));

        let plain = ProviderAccountsInfo::default();
        assert!(plain.accounts.is_empty() && plain.multi_account_supported);
    }
}
