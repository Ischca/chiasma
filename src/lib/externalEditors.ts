export type ExternalEditorApp =
  | "cursor"
  | "vscode"
  | "zed"
  | "antigravity"
  | "windsurf"
  | "ghostty"
  | "terminal"
  | "finder";

export const EXTERNAL_EDITOR_OPTIONS: ReadonlyArray<{
  id: ExternalEditorApp;
  label: string;
}> = [
  { id: "cursor", label: "Cursor" },
  { id: "vscode", label: "VS Code" },
  { id: "zed", label: "Zed" },
  { id: "antigravity", label: "Antigravity" },
  { id: "windsurf", label: "Windsurf" },
  { id: "ghostty", label: "Ghostty" },
  { id: "terminal", label: "Terminal" },
  { id: "finder", label: "Finder" },
];

export const EXTERNAL_IDE_OPTIONS: ReadonlyArray<{
  id: ExternalEditorApp;
  label: string;
}> = [
  { id: "cursor", label: "Cursor" },
  { id: "vscode", label: "VS Code" },
  { id: "zed", label: "Zed" },
  { id: "antigravity", label: "Antigravity" },
  { id: "windsurf", label: "Windsurf" },
];

export const EXTERNAL_TERMINAL_FOLDER_OPTIONS: ReadonlyArray<{
  id: ExternalEditorApp;
  label: string;
}> = [
  { id: "ghostty", label: "Ghostty" },
  { id: "terminal", label: "Terminal" },
  { id: "finder", label: "Finder" },
];

export const EXTERNAL_EDITOR_STORAGE_KEY = "chiasma-preferred-external-editor";
