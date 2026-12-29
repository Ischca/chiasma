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
  - Official pre-built binaries are produced only by [`.github/workflows/release.yml`](.github/workflows/release.yml) on GitHub-hosted runners when a maintainer pushes a protected `v*` tag. Each release is created as a draft and published by the maintainer manually. Only assets attached to a **published** release on [GitHub Releases](https://github.com/Ischca/chiasma/releases) are official. / 公式のビルド済みバイナリは、メンテナーが保護された `v*` タグを push したときに、GitHub ホストのランナー上で [`.github/workflows/release.yml`](.github/workflows/release.yml) だけが作ります。Release はまず下書き（draft）として作られ、公開はメンテナーが手動で行います。公式の配布物は [GitHub Releases](https://github.com/Ischca/chiasma/releases) で**公開済み**の Release に添付されたファイルだけです。
  - Maintainer signing keys and signed release tags are **not yet configured**. Local builds via `scripts/build-macos-app.sh` default to ad-hoc signing (`-`). / メンテナーの署名鍵および署名付きリリースタグは**未導入**です。`scripts/build-macos-app.sh` によるローカルビルドは既定でアドホック署名（`-`）です。
- **Identifying Unofficial Forks & Fake Distributions / 非公式フォーク・偽配布物の見分け方**:
  - Any fork or clone can copy `README.md` and `SECURITY.md`. Never judge authenticity by file contents alone; verify the repository owner (`Ischca`) and URL (`https://github.com/Ischca/chiasma`). / フォークやクローンは `README.md` や `SECURITY.md` をそのまま複製できるため、文書の内容だけで公式性を判断しないでください。
  - Treat any pre-built binary obtained elsewhere, or one that fails the checks in section 2, as unofficial and untrusted. / 公式 Releases 以外から入手したビルド済みバイナリや、2 章の確認に通らないバイナリは、公式の配布物ではありません。実行しないでください。

### 2. Verifying Release Downloads / 配布物の確かめ方
Run all checks below before opening the app. If any check fails, **delete the download and do not run it**. / アプリを開く前に、以下をすべて確認してください。1 つでも失敗したら、**ダウンロードしたファイルを削除し、実行しないでください**。

1. **Build provenance (attestation) / ビルド元の証明**:
   ```bash
   gh attestation verify Chiasma-vX.Y.Z-macos-arm64.zip --repo Ischca/chiasma
   ```
   This proves the archive was built by GitHub Actions in `Ischca/chiasma`. For a stricter check, also pin the release workflow and tag: / これで、ZIP が `Ischca/chiasma` の GitHub Actions でビルドされたことを確かめられます。より厳密に確かめるときは、リリース用ワークフローとタグも指定します。
   ```bash
   gh attestation verify Chiasma-vX.Y.Z-macos-arm64.zip --repo Ischca/chiasma \
     --signer-workflow Ischca/chiasma/.github/workflows/release.yml \
     --source-ref refs/tags/vX.Y.Z
   ```
2. **Checksum / チェックサムの照合**: Download `SHA256SUMS` from the same release into the same directory, then run: / 同じ Release から `SHA256SUMS` を ZIP と同じディレクトリにダウンロードし、次を実行します。
   ```bash
   shasum -a 256 -c SHA256SUMS
   ```
   The result must be `Chiasma-vX.Y.Z-macos-arm64.zip: OK`. A checksum only detects corruption or alteration; it does not prove who built the file, because `SHA256SUMS` comes from the same release page. Rely on step 1 for origin (`SHA256SUMS` itself also has an attestation: `gh attestation verify SHA256SUMS --repo Ischca/chiasma`). / 結果が `Chiasma-vX.Y.Z-macos-arm64.zip: OK` になることを確認してください。`SHA256SUMS` は同じ Release ページから入手するため、チェックサムで分かるのは破損や改変の有無だけで、誰がビルドしたかは分かりません。出所は手順 1 で確かめてください（`SHA256SUMS` 自体にも attestation があり、`gh attestation verify SHA256SUMS --repo Ischca/chiasma` で確かめられます）。
3. **Apple Developer ID signature & Team ID / Apple Developer ID 署名と Team ID の確認**: After unzipping, run: / ZIP を展開したあと、次を実行します。
   ```bash
   codesign --verify --deep --strict --verbose=2 Chiasma.app
   codesign -dv --verbose=4 Chiasma.app 2>&1 | grep -E '^(Authority|TeamIdentifier)='
   spctl --assess --type execute --verbose=4 Chiasma.app
   xcrun stapler validate Chiasma.app
   ```
   - For a Developer ID release, `Authority=Developer ID Application: ... (<TEAM_ID>)` and `TeamIdentifier=<TEAM_ID>` must show the same Team ID, `spctl` must report `accepted` with `source=Notarized Developer ID`, and `stapler validate` must succeed. Compare the Team ID with the one in the release notes and, once published, with the out-of-band channel below. / Developer ID 署名の Release では、`Authority=Developer ID Application: ... (<TEAM_ID>)` と `TeamIdentifier=<TEAM_ID>` に同じ Team ID が出ること、`spctl` が `accepted` と `source=Notarized Developer ID` を返すこと、`stapler validate` が成功することを確認してください。Team ID は Release ノートに書かれた値と照合します。GitHub 外の確認経路が公開されたら、そちらとも照合してください。
   - **The official Team ID is not published yet.** It will be listed here when Developer ID signing is enabled. Until then, releases are ad-hoc signed: `codesign` shows `Signature=adhoc` and `TeamIdentifier=not set`, and `spctl` rejects the app. For such releases, rely on steps 1 and 2 only; if macOS blocks the first launch, open it from System Settings > Privacy & Security only after both checks pass. / **公式の Team ID はまだ公開していません。** Developer ID 署名を有効にした時点で、ここに記載します。それまでの Release はアドホック署名で、`codesign` は `Signature=adhoc` と `TeamIdentifier=not set` を表示し、`spctl` はアプリを拒否します。その場合は手順 1 と 2 だけで確かめてください。初回起動が macOS に止められたら、手順 1 と 2 が両方通ったあとに限り、システム設定の「プライバシーとセキュリティ」から開いてください。

### 3. Verifying Signed Release Tags (Once Introduced) / 署名付きタグの検証手順（導入後の手順）
> **Note**: Signed tags and trusted public keys are not yet published. The procedure below documents the verification workflow to be used once maintainer signing is enabled.
> **注意**: 署名付きタグと信頼済み公開鍵は現在未公開です。以下は署名導入後に使用する検証手順です。

1. **Build or verify your trusted key list out-of-band / GitHub 外の独立経路で確認した鍵のみを信頼**:
   - If a GitHub account is compromised, files in the repository (including any bundled `allowed_signers`) and keys on the GitHub profile could also be altered. Do **not** blindly trust keys fetched from the repository itself; compare the public key fingerprint against an independent channel outside GitHub (to be linked here once published) and use only keys you have verified out-of-band.
   - GitHub アカウントが乗っ取られた場合、リポジトリ内のファイル（同梱された `allowed_signers` を含む）やプロフィールの公開鍵も改ざんされ得ます。リポジトリ内の鍵を無条件に信頼せず、GitHub 外の独立した確認経路（公開後に記載）で照合した公開鍵のみを手元の信頼済み鍵一覧に登録して使用してください。
2. **Fetch tags and verify signatures against a fixed tag object ID (stop on any error) / タグ取得と単一タグオブジェクトの署名検証（失敗時は即中断）**:
   - **Recommended helper script (SSH)**: After inspecting [`scripts/verify-release-tag.sh`](scripts/verify-release-tag.sh) from a trusted checkout and obtaining the fingerprint out-of-band, run:
     ```bash
     ./scripts/verify-release-tag.sh \
       --tag "vX.Y.Z" \
       --expected-fingerprint "SHA256:<OUT_OF_BAND_FINGERPRINT>" \
       --public-key "/path/to/verified_key.pub"
     ```
     *(Pass `--revocation-file "/path/to/revoked_keys"` if maintaining a local SSH revocation list. On success, the script outputs `VERIFIED_COMMIT=<sha>` and a ready-to-run `Next: git -C ... checkout <sha>` command without altering your local tags.)*
   - **Manual SSH verification** (using an `allowed_signers` file containing only keys verified out-of-band):
     ```bash
     git fetch --tags origin && \
     TAG_OID="$(git rev-parse -q --verify "refs/tags/vX.Y.Z^{tag}")" && \
     [[ "$(git cat-file tag "${TAG_OID}" | awk '/^$/ {exit} /^tag / {print substr($0, 5); exit}')" == "vX.Y.Z" ]] && \
     git -c gpg.ssh.allowedSignersFile="/path/to/verified_allowed_signers" \
         -c gpg.ssh.revocationFile="/path/to/revoked_keys" \
         verify-tag "${TAG_OID}" && \
     VERIFIED_COMMIT="$(git rev-parse -q --verify "${TAG_OID}^{commit}")"
     ```
     *(If no revocation file is maintained locally, omit `-c gpg.ssh.revocationFile=...` and remove any revoked key directly from `verified_allowed_signers`.)*
   - **Manual GPG verification** (using a GPG key verified against the out-of-band fingerprint and checked for revocation):
     ```bash
     git fetch --tags origin && \
     gpg --refresh-keys && \
     TAG_OID="$(git rev-parse -q --verify "refs/tags/vX.Y.Z^{tag}")" && \
     [[ "$(git cat-file tag "${TAG_OID}" | awk '/^$/ {exit} /^tag / {print substr($0, 5); exit}')" == "vX.Y.Z" ]] && \
     git verify-tag "${TAG_OID}" && \
     VERIFIED_COMMIT="$(git rev-parse -q --verify "${TAG_OID}^{commit}")"
     ```
   - Chaining with `&&` and pinning `TAG_OID` ensures fetching, tag-name matching, revocation checking, signature verification, and commit resolution all operate on the exact same tag object and stop immediately on any failure. / `&&` による連結と `TAG_OID` の固定により、取得・タグ名一致・失効確認・署名検証・コミット解決のすべてを同一タグオブジェクトに対して行い、失敗時は即座に停止します。
3. **Confirm signer identity and fingerprint match out-of-band records / 署名者とフィンガープリントの一致を確認**:
   - Before checking out any code, inspect the `verify-release-tag.sh` / `git verify-tag` output and confirm that it reports a good/valid, non-revoked signature matching the maintainer identity and public key fingerprint verified via the independent channel outside GitHub. If anything fails or does not match, **stop immediately and do not check out any commit**.
   - チェックアウトする前に `verify-release-tag.sh` / `git verify-tag` の出力を確認し、GitHub 外の独立経路で照合したメンテナー ID・公開鍵フィンガープリントと一致する有効（未失効）な署名であることを確認してください。一致しない場合やエラーが出た場合は**直ちに中止し、チェックアウトしないでください**。
4. **Check out only the verified commit SHA / 確認済みコミット SHA のみをチェックアウト**:
   - Only after the signature and fingerprint match are confirmed, run the `Next:` checkout command printed by `verify-release-tag.sh` (substituting the printed commit SHA directly), or if using the manual commands above where `VERIFIED_COMMIT` was set in your shell:
     ```bash
     git checkout "<VERIFIED_COMMIT_SHA>"
     ```
     *(If using the manual steps above in the same shell, you may run `git checkout "${VERIFIED_COMMIT}"`.)*
   - Build or inspect only the source checked out at that verified commit SHA. / 署名とフィンガープリントの一致を確認したあとにのみ、`verify-release-tag.sh` が出力した `Next:` の `git checkout <確定済みSHA>`（または同一シェルで手動設定した `VERIFIED_COMMIT`）で検証済みコミットへ直接切り替えて利用してください。

### 4. Key Rotation & Revocation / 鍵の更新・失効手順
> **Important**: Removing a signing key from a GitHub account does **not** automatically invalidate local `git verify-tag` checks against previously cached `allowed_signers` files or local GPG keyrings.
> **重要**: GitHub アカウントから署名鍵を削除しただけでは、利用者の手元に保存された `allowed_signers` や GPG キーリングでのローカル検証は自動的には無効になりません。

When rotating a maintainer signing key or responding to a suspected compromise:
1. **Revoke / Remove Compromised Key**: Immediately remove the compromised signing key from the maintainer's GitHub account, revoke active sessions, and verify passkey / 2FA integrity. If using GPG, publish a revocation certificate. / 漏洩や紛失が疑われる場合は、直ちに GitHub アカウントから該当署名鍵を削除し、アクティブセッションの無効化とパスキー・2FA の健全性を確認します（GPG の場合は失効証明書を公開します）。
2. **Publish Notice Out-of-Band**: Announce the revocation of the old key fingerprint and publish the new key fingerprint on the independent verification channel outside GitHub. / GitHub 外の独立した確認経路で、旧鍵の失効と新鍵のフィンガープリントを告知します。
3. **Update Trusted Key Lists & Revocation Lists**: Update any repository-side verification metadata (`allowed_signers` / revocation list once introduced) and instruct users to remove the revoked key from their local `allowed_signers` (or add it to `gpg.ssh.revocationFile`) / refresh GPG keys (`gpg --refresh-keys`) before verifying tags. Sign subsequent release tags (`v*`) exclusively with the new key and document affected tag ranges. / リポジトリ側の検証メタデータを更新し、利用者にもローカルの `allowed_signers` からの除外（または `gpg.ssh.revocationFile` への追加）・GPG 鍵の更新（`gpg --refresh-keys`）を案内します。以降の新タグは新鍵のみで署名し、影響するタグ範囲も明記します。

### 5. Reporting Impersonation or Fake Artifacts / なりすまし・偽配布物の報告先
If you discover an impersonating repository, fake release, or suspicious signature:
- **Do NOT** discuss exploit details in public Issues. Report via GitHub Private Vulnerability Reporting:
  **https://github.com/Ischca/chiasma/security/advisories/new**
- For non-sensitive impersonation notices (e.g., pointing out a spoofed mirror), you may also alert the maintainer (`Ischca`) directly via the official repository.
