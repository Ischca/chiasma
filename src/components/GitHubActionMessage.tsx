import type { BranchDeleteNotice } from "../lib/githubActions";

function RawDetail({ detail, headline }: { detail?: string | undefined; headline: string }) {
  if (!detail || detail === headline) return null;
  return (
    <details className="gh-action-raw-detail">
      <summary>技術詳細（原文）</summary>
      <pre>{detail}</pre>
    </details>
  );
}

/** Failed GitHub action: human-readable cause and next step first, raw gh output collapsed below. */
export function GitHubActionErrorMessage({
  message,
  detail,
}: {
  message: string;
  detail?: string | undefined;
}) {
  return (
    <div className="gh-action-error" role="alert">
      <p className="gh-action-message-text">{message}</p>
      <RawDetail detail={detail} headline={message} />
    </div>
  );
}

/** Follow-up notice after a GitHub action (branch deletion result, indirect merge confirmation). */
export function GitHubActionNotice({ notice }: { notice: BranchDeleteNotice }) {
  return (
    <div className={`gh-branch-delete-notice ${notice.tone}`} role="status">
      <p className="gh-action-message-text">{notice.text}</p>
      <RawDetail detail={notice.detail} headline={notice.text} />
    </div>
  );
}
