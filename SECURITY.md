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

## Official Source & Authenticity Verification / 公式性と真正性の検証方針

### 1. Official Repository & Current Status / 公式リポジトリと現在の状況
- **Official Repository / 公式リポジトリ**: `https://github.com/Ischca/chiasma` (Owner: `Ischca`)
- **Current Status / 現在の状態**:
  - No official pre-built binaries or [GitHub Releases](https://github.com/Ischca/chiasma/releases) are published yet. / 公式のビルド済みバイナリおよび GitHub Releases は現在未公開です。
  - Maintainer signing keys and signed release tags are **not yet configured**. Local builds via `scripts/build-macos-app.sh` default to ad-hoc signing (`-`). / メンテナーの署名鍵および署名付きリリースタグは**未導入**です。`scripts/build-macos-app.sh` によるローカルビルドは既定でアドホック署名（`-`）です。
- **Identifying Unofficial Forks & Fake Distributions / 非公式フォーク・偽配布物の見分け方**:
  - Any fork or clone can copy `README.md` and `SECURITY.md`. Never judge authenticity by file contents alone; verify the repository owner (`Ischca`) and URL (`https://github.com/Ischca/chiasma`). / フォークやクローンは `README.md` や `SECURITY.md` をそのまま複製できるため、文書の内容だけで公式性を判断しないでください。
  - Treat any pre-built binary currently distributed online as unofficial and untrusted. / 現時点で配布されているビルド済みバイナリは公式配布物ではないため、実行しないでください。

### 2. Verifying Signed Release Tags (Once Introduced) / 署名付きタグの検証手順（導入後の手順）
> **Note**: Signed tags and trusted public keys are not yet published. The procedure below documents the verification workflow to be used once maintainer signing is enabled.
> **注意**: 署名付きタグと信頼済み公開鍵は現在未公開です。以下は署名導入後に使用する検証手順です。

1. **Build or verify your trusted key list out-of-band / GitHub 外の独立経路で確認した鍵のみを信頼**:
   - If a GitHub account is compromised, files in the repository (including any bundled `allowed_signers`) and keys on the GitHub profile could also be altered. Do **not** blindly trust keys fetched from the repository itself; compare the public key fingerprint against an independent channel outside GitHub (to be linked here once published) and use only keys you have verified out-of-band.
   - GitHub アカウントが乗っ取られた場合、リポジトリ内のファイル（同梱された `allowed_signers` を含む）やプロフィールの公開鍵も改ざんされ得ます。リポジトリ内の鍵を無条件に信頼せず、GitHub 外の独立した確認経路（公開後に記載）で照合した公開鍵のみを手元の信頼済み鍵一覧に登録して使用してください。
2. **Fetch tags and verify signatures (stop on any error) / タグ取得と署名検証（失敗時は即中断）**:
   - Using an SSH `allowed_signers` file containing only keys verified out-of-band (and an optional `gpg.ssh.revocationFile` to reject revoked keys):
     ```bash
     git fetch --tags origin && \
     git -c gpg.ssh.allowedSignersFile="/path/to/verified_allowed_signers" \
         -c gpg.ssh.revocationFile="/path/to/revoked_keys" \
         verify-tag "vX.Y.Z"
     ```
     *(If no revocation file is maintained locally, omit `-c gpg.ssh.revocationFile=...` and remove any revoked key directly from `verified_allowed_signers`.)*
   - Or, if using a GPG key verified against the out-of-band fingerprint and checked for revocation (refreshing keys/revocations before verifying):
     ```bash
     git fetch --tags origin && \
     gpg --refresh-keys && \
     git verify-tag "vX.Y.Z"
     ```
   - Chaining with `&&` ensures verification stops immediately if fetching tags, refreshing revocation status, or verifying the signature fails. / `&&` で連結しているため、タグ取得・失効情報更新・署名検証のいずれかが失敗した場合は即座に停止します。
3. **Confirm signer identity and fingerprint match out-of-band records / 署名者とフィンガープリントの一致を確認**:
   - Before checking out any code, inspect the `git verify-tag` output and confirm that it reports a good/valid, non-revoked signature matching the maintainer identity and public key fingerprint verified via the independent channel outside GitHub. If anything fails or does not match, **stop immediately and do not check out the tag**.
   - チェックアウトする前に `git verify-tag` の出力を確認し、GitHub 外の独立経路で照合したメンテナー ID・公開鍵フィンガープリントと一致する有効（未失効）な署名であることを確認してください。一致しない場合やエラーが出た場合は**直ちに中止し、チェックアウトしないでください**。
4. **Check out only the verified tag / 確認済みタグのソースのみをチェックアウト**:
   - Only after the signature and fingerprint match are confirmed, switch to the exact commit referenced by that verified tag:
     ```bash
     git checkout "tags/vX.Y.Z"
     ```
   - Build or inspect only the source checked out at `"tags/vX.Y.Z"`. / 署名とフィンガープリントの一致を確認したあとにのみ、`git checkout "tags/vX.Y.Z"` でそのタグが指すコミットへ切り替えて利用してください。

### 3. Key Rotation & Revocation / 鍵の更新・失効手順
> **Important**: Removing a signing key from a GitHub account does **not** automatically invalidate local `git verify-tag` checks against previously cached `allowed_signers` files or local GPG keyrings.
> **重要**: GitHub アカウントから署名鍵を削除しただけでは、利用者の手元に保存された `allowed_signers` や GPG キーリングでのローカル検証は自動的には無効になりません。

When rotating a maintainer signing key or responding to a suspected compromise:
1. **Revoke / Remove Compromised Key**: Immediately remove the compromised signing key from the maintainer's GitHub account, revoke active sessions, and verify passkey / 2FA integrity. If using GPG, publish a revocation certificate. / 漏洩や紛失が疑われる場合は、直ちに GitHub アカウントから該当署名鍵を削除し、アクティブセッションの無効化とパスキー・2FA の健全性を確認します（GPG の場合は失効証明書を公開します）。
2. **Publish Notice Out-of-Band**: Announce the revocation of the old key fingerprint and publish the new key fingerprint on the independent verification channel outside GitHub. / GitHub 外の独立した確認経路で、旧鍵の失効と新鍵のフィンガープリントを告知します。
3. **Update Trusted Key Lists & Revocation Lists**: Update any repository-side verification metadata (`allowed_signers` / revocation list once introduced) and instruct users to remove the revoked key from their local `allowed_signers` (or add it to `gpg.ssh.revocationFile`) / refresh GPG keys (`gpg --refresh-keys`) before verifying tags. Sign subsequent release tags (`v*`) exclusively with the new key and document affected tag ranges. / リポジトリ側の検証メタデータを更新し、利用者にもローカルの `allowed_signers` からの除外（または `gpg.ssh.revocationFile` への追加）・GPG 鍵の更新（`gpg --refresh-keys`）を案内します。以降の新タグは新鍵のみで署名し、影響するタグ範囲も明記します。

### 4. Reporting Impersonation or Fake Artifacts / なりすまし・偽配布物の報告先
If you discover an impersonating repository, fake release, or suspicious signature:
- **Do NOT** discuss exploit details in public Issues. Report via GitHub Private Vulnerability Reporting:
  **https://github.com/Ischca/chiasma/security/advisories/new**
- For non-sensitive impersonation notices (e.g., pointing out a spoofed mirror), you may also alert the maintainer (`Ischca`) directly via the official repository.
