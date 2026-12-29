//! 対応するプロバイダーと実行ファイル名。パスの探索、認証、実行権限はホストごとに扱う。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl Provider {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    #[must_use]
    pub const fn executable(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "agy",
        }
    }

    /// 未知の名前で別のプロバイダーを起動しない。
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::ClaudeCode, Self::Codex, Self::Antigravity]
            .into_iter()
            .find(|p| p.key() == key)
    }
}

#[cfg(test)]
mod tests {
    use super::Provider;

    #[test]
    fn only_known_keys_resolve_to_fixed_program_names() {
        for (key, program) in [
            ("claude_code", "claude"),
            ("codex", "codex"),
            ("antigravity", "agy"),
        ] {
            assert_eq!(
                Provider::from_key(key).map(Provider::executable),
                Some(program)
            );
        }
        for key in ["", "/tmp/codex", "claude", "agy", "codex --help", "Codex"] {
            assert_eq!(Provider::from_key(key), None);
        }
    }
}
