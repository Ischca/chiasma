//! CLI のインストール経路判定・更新コマンド選択・バージョン比較ロジック。

use std::path::Path;

/// CLI バイナリのインストール方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliInstallMethod {
    Native,
    Homebrew,
    Npm,
    Manual,
}

impl CliInstallMethod {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Homebrew => "homebrew",
            Self::Npm => "npm",
            Self::Manual => "manual",
        }
    }
}

/// CLI 更新の実行プラン。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliUpdatePlan {
    pub toolchain_id: String,
    pub install_method: CliInstallMethod,
    pub command: String,
    pub requires_sudo: bool,
    pub reason: String,
}

/// バイナリパス文字列からインストール方法を判定する（純粋関数）。
#[must_use]
pub fn detect_install_method_from_path(toolchain_id: &str, resolved_path: Option<&str>) -> CliInstallMethod {
    let lower = resolved_path.unwrap_or("").to_ascii_lowercase();
    if lower.contains("/cellar/")
        || lower.contains("/homebrew/")
        || lower.contains("/opt/homebrew/")
        || lower.contains("/linuxbrew/")
    {
        return CliInstallMethod::Homebrew;
    }
    if lower.contains("node_modules")
        || lower.contains("/.nvm/")
        || lower.contains("/.volta/")
        || lower.contains("/.fnm/")
        || lower.contains("/pnpm/")
        || lower.contains("/.bun/")
        || lower.contains("/npm/")
    {
        return CliInstallMethod::Npm;
    }
    if toolchain_id == "claude_code" && (lower.contains("/.local/bin/") || lower.contains("/.claude/")) {
        return CliInstallMethod::Native;
    }
    if toolchain_id == "antigravity" && lower.contains(".app/") {
        return CliInstallMethod::Manual;
    }
    if lower.starts_with("/usr/bin/") || lower.starts_with("/bin/") || lower.starts_with("/usr/sbin/") {
        return CliInstallMethod::Manual;
    }
    match toolchain_id {
        "claude_code" => CliInstallMethod::Native,
        "codex" => CliInstallMethod::Npm,
        _ => CliInstallMethod::Manual,
    }
}

/// 実体パス（シンボリックリンク解決済み）からインストール方法を判定する。
#[must_use]
pub fn detect_install_method(toolchain_id: &str, binary_path: Option<&str>) -> CliInstallMethod {
    let resolved = binary_path.map(|raw| {
        std::fs::canonicalize(raw)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| raw.to_string())
    });
    detect_install_method_from_path(toolchain_id, resolved.as_deref())
}

fn is_path_writable_by_current_user(binary_path: Option<&str>) -> bool {
    let Some(raw) = binary_path else {
        return true;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("/usr/bin/") || lower.starts_with("/bin/") || lower.starts_with("/usr/sbin/") {
        return false;
    }
    let path = Path::new(raw);
    let check_dir = path.parent().unwrap_or(path);
    if !check_dir.exists() {
        return true;
    }
    std::fs::metadata(check_dir)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(true)
}

/// インストール方法と書き込み権限から更新コマンドを決定する（純粋関数・テスト用）。
#[must_use]
pub fn build_cli_update_plan_with_writability(
    toolchain_id: &str,
    resolved_path: Option<&str>,
    dir_writable: bool,
) -> CliUpdatePlan {
    let method = detect_install_method_from_path(toolchain_id, resolved_path);
    let (base_cmd, can_require_sudo, reason) = match (toolchain_id, method) {
        ("claude_code", CliInstallMethod::Native) => (
            "claude update",
            false,
            "Claude Code ネイティブインストーラーで更新します",
        ),
        ("claude_code", CliInstallMethod::Homebrew) => (
            "brew upgrade claude-code",
            false,
            "Homebrew 経由で Claude Code を更新します",
        ),
        ("claude_code", _) => (
            "npm install -g @anthropic-ai/claude-code@latest",
            true,
            "npm グローバルパッケージとして Claude Code を更新します",
        ),
        ("codex", CliInstallMethod::Homebrew) => (
            "brew upgrade codex",
            false,
            "Homebrew 経由で OpenAI Codex CLI を更新します",
        ),
        ("codex", _) => (
            "npm install -g @openai/codex@latest",
            true,
            "npm グローバルパッケージとして OpenAI Codex CLI を更新します",
        ),
        ("antigravity", CliInstallMethod::Homebrew) => (
            "brew upgrade --cask antigravity",
            false,
            "Homebrew Cask 経由で Antigravity を更新します",
        ),
        ("antigravity", CliInstallMethod::Npm) => (
            "npm install -g @google/antigravity@latest",
            true,
            "npm 経由で Antigravity CLI を更新します",
        ),
        ("antigravity", _) => (
            "brew upgrade --cask antigravity",
            false,
            "Antigravity IDE アプリまたは Homebrew から更新してください",
        ),
        _ => (
            "",
            false,
            "自動更新に対応していないツールチェーンです",
        ),
    };

    let requires_sudo = can_require_sudo && !dir_writable;
    let command = if requires_sudo && !base_cmd.is_empty() {
        format!("sudo {base_cmd}")
    } else {
        base_cmd.to_string()
    };

    CliUpdatePlan {
        toolchain_id: toolchain_id.to_string(),
        install_method: method,
        command,
        requires_sudo,
        reason: reason.to_string(),
    }
}

/// 実環境向けの更新プランを構築する。
#[must_use]
pub fn build_cli_update_plan(toolchain_id: &str, binary_path: Option<&str>) -> CliUpdatePlan {
    let resolved = binary_path.map(|raw| {
        std::fs::canonicalize(raw)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| raw.to_string())
    });
    let writable = is_path_writable_by_current_user(resolved.as_deref().or(binary_path));
    build_cli_update_plan_with_writability(toolchain_id, resolved.as_deref(), writable)
}

/// バージョン文字列から `(major, minor, patch)` を抽出する。
#[must_use]
pub fn parse_semver_triple(raw: &str) -> Option<(u64, u64, u64)> {
    for token in raw.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let trimmed = token.trim_matches('.');
        if !trimmed.contains('.') {
            continue;
        }
        let mut parts = trimmed.split('.');
        let Ok(major) = parts.next().unwrap_or("").parse::<u64>() else {
            continue;
        };
        let Ok(minor) = parts.next().unwrap_or("").parse::<u64>() else {
            continue;
        };
        let patch = parts
            .next()
            .and_then(|p| p.parse::<u64>().ok())
            .unwrap_or(0);
        return Some((major, minor, patch));
    }
    None
}

/// インストール済みバージョンが最新版より古いかを判定する。
#[must_use]
pub fn is_cli_version_outdated(installed: Option<&str>, latest: Option<&str>) -> bool {
    let (Some(inst), Some(lat)) = (installed, latest) else {
        return false;
    };
    match (parse_semver_triple(inst), parse_semver_triple(lat)) {
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_install_method_and_update_command() {
        let claude_native = build_cli_update_plan_with_writability(
            "claude_code",
            Some("/Users/dev/.local/bin/claude"),
            true,
        );
        assert_eq!(claude_native.install_method, CliInstallMethod::Native);
        assert_eq!(claude_native.command, "claude update");
        assert!(!claude_native.requires_sudo);

        let claude_brew = build_cli_update_plan_with_writability(
            "claude_code",
            Some("/opt/homebrew/Cellar/claude-code/2.1.0/bin/claude"),
            true,
        );
        assert_eq!(claude_brew.install_method, CliInstallMethod::Homebrew);
        assert_eq!(claude_brew.command, "brew upgrade claude-code");

        let codex_npm = build_cli_update_plan_with_writability(
            "codex",
            Some("/Users/dev/.nvm/versions/node/v22.0.0/lib/node_modules/@openai/codex/bin/codex"),
            true,
        );
        assert_eq!(codex_npm.install_method, CliInstallMethod::Npm);
        assert_eq!(codex_npm.command, "npm install -g @openai/codex@latest");
        assert!(!codex_npm.requires_sudo);

        let codex_sudo = build_cli_update_plan_with_writability(
            "codex",
            Some("/usr/local/lib/node_modules/@openai/codex/bin/codex"),
            false,
        );
        assert_eq!(codex_sudo.install_method, CliInstallMethod::Npm);
        assert!(codex_sudo.requires_sudo);
        assert_eq!(codex_sudo.command, "sudo npm install -g @openai/codex@latest");

        let agy_brew = build_cli_update_plan_with_writability(
            "antigravity",
            Some("/opt/homebrew/bin/agy"),
            true,
        );
        assert_eq!(agy_brew.install_method, CliInstallMethod::Homebrew);
        assert_eq!(agy_brew.command, "brew upgrade --cask antigravity");
    }

    #[test]
    fn test_is_cli_version_outdated() {
        assert!(is_cli_version_outdated(
            Some("2.0.1 (Claude Code)"),
            Some("2.1.0")
        ));
        assert!(!is_cli_version_outdated(
            Some("2.1.0 (Claude Code)"),
            Some("2.1.0")
        ));
        assert!(is_cli_version_outdated(
            Some("codex-cli 0.98.0"),
            Some("0.99.0")
        ));
        assert!(!is_cli_version_outdated(None, Some("2.1.0")));
    }
}
