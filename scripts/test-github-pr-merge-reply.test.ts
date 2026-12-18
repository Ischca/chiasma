import { describe, expect, it } from "bun:test";
import { formatMergeResultNotice, parseGitHubActionReply } from "../src/lib/githubActions";

describe("PR merge bridge reply", () => {
  it("accepts the uniform success shape and stays quiet when no branch deletion was requested", () => {
    const res = parseGitHubActionReply(
      200,
      JSON.stringify({
        status: "ok",
        ghAvailable: true,
        merged: true,
        confirmedBy: "api",
        mergeCommitSha: "abc1234",
        branchDeleteStatus: "not_requested",
      })
    );
    expect(res).toEqual({ ok: true, branchDeleteStatus: "not_requested", confirmedBy: "api" });
    expect(formatMergeResultNotice(res)).toBeNull();
  });

  it("explains a merge confirmed by re-reading the PR state, together with the branch result", () => {
    const res = parseGitHubActionReply(
      200,
      JSON.stringify({
        status: "ok",
        ghAvailable: true,
        merged: true,
        confirmedBy: "state_check",
        branchDeleteStatus: "already_gone",
      })
    );
    const notice = formatMergeResultNotice(res);
    expect(notice?.tone).toBe("info");
    expect(notice?.text).toContain("マージされたことを確認しました");
    expect(notice?.text).toContain("すでに削除されています");
  });

  it("shows the human message and keeps gh's raw output as collapsed detail on failure", () => {
    const res = parseGitHubActionReply(
      200,
      JSON.stringify({
        status: "error",
        ghAvailable: true,
        error: "GitHub から空の応答が返り、マージの結果を確認できませんでした。",
        errorDetail: "unexpected end of JSON input",
      })
    );
    expect(res.ok).toBe(false);
    expect(res.error).not.toContain("unexpected end");
    expect(res.errorDetail).toBe("unexpected end of JSON input");
    expect(res.outcomeUnknown).toBeUndefined();
  });

  it("never parses an empty bridge body as JSON", () => {
    for (const body of ["", "   \n"]) {
      const res = parseGitHubActionReply(204, body);
      expect(res.ok).toBe(false);
      expect(res.outcomeUnknown).toBe(true);
      expect(res.error).toContain("空の応答");
      expect(res.error).toContain("再読み込み");
      expect(res.errorDetail).toBe("HTTP 204（本文なし）");
    }
  });

  it("keeps a non-JSON bridge body as detail instead of throwing", () => {
    const res = parseGitHubActionReply(502, "<html>Bad Gateway</html>");
    expect(res.ok).toBe(false);
    expect(res.outcomeUnknown).toBe(true);
    expect(res.error).toContain("読み取れず");
    expect(res.errorDetail).toBe("HTTP 502: <html>Bad Gateway</html>");
  });
});
