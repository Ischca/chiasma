import React, { useState } from "react";
import { postGitHubAction } from "../lib/githubActions";
import { isImeComposingEvent } from "../lib/ime";
import { GitHubMarkdownComposer } from "./GitHubMarkdownComposer";

export interface GitHubTitleBodyEditorProps {
  kind: "issue" | "pr";
  number: number;
  repoPath: string;
  prAuthor?: string | undefined;
  initialTitle: string;
  initialBody: string;
  onSaved: () => void | Promise<void>;
  onCancel: () => void;
}

export const GitHubTitleBodyEditor: React.FC<GitHubTitleBodyEditorProps> = (props) => {
  const [title, setTitle] = useState(props.initialTitle);
  const [body, setBody] = useState(props.initialBody);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSave = async () => {
    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setError("タイトルを入力してください");
      return;
    }
    setBusy(true);
    setError(null);
    const path = props.kind === "pr" ? "/api/github/pr/edit" : "/api/github/issue/edit";
    const res = await postGitHubAction(path, {
      number: props.number,
      repo_path: props.repoPath,
      ...(props.prAuthor ? { prAuthor: props.prAuthor } : {}),
      title: trimmedTitle,
      body,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "更新に失敗しました");
      return;
    }
    await props.onSaved();
    props.onCancel();
  };

  return (
    <div className="gh-title-body-editor">
      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
      <input
        type="text"
        className="gh-edit-title-input"
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Escape") props.onCancel();
        }}
        placeholder="タイトル"
        aria-label="タイトルを編集"
        disabled={busy}
      />
      <GitHubMarkdownComposer
        value={body}
        onChange={setBody}
        placeholder="Markdown で本文を入力"
        submitLabel="変更を保存"
        busy={busy}
        disabled={!title.trim()}
        rows={6}
        ariaLabel="本文を編集"
        onSubmit={() => void handleSave()}
        onCancel={props.onCancel}
      />
    </div>
  );
};
