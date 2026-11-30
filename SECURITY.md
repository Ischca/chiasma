# Security Policy / セキュリティポリシー

## Supported Versions / サポート対象バージョン

| Version / ブランチ | Supported |
| --- | --- |
| `main` (latest `0.1.x`) | ✅ |
| Older commits / builds | ❌ |

## Reporting a Vulnerability / 脆弱性の報告方法

**Please do NOT report security vulnerabilities through public GitHub Issues or Pull Requests.**
**セキュリティ上の脆弱性を公開 Issue や Pull Request で報告しないでください。**

Instead, please submit a private report via GitHub Private Vulnerability Reporting:
以下の GitHub Private Vulnerability Reporting から非公開でご報告ください：

- **https://github.com/Ischca/chiasma/security/advisories/new**

Please include:
- A clear description of the issue and potential impact
- Steps to reproduce or a minimal proof of concept
- Affected files, endpoints, or provider adapters (if known)

## Security Architecture Notes

- Chiasma binds its local HTTP/MCP bridge (`LocalBridgeServer`) to loopback (`127.0.0.1`) with a per-launch `CHIASMA_BRIDGE_TOKEN` bearer secret.
- Agent sessions run inside isolated Git worktrees (`.worktrees/`) and should never bypass approval modes, sandbox restrictions, or credential boundaries.
- Never commit API keys, OAuth tokens, `.chiasma/` state, or personal filesystem paths.
