/**
 * 内蔵ターミナルのタブを開いた直後に一度だけ入力するコマンド。
 * タブの状態は保存・復元されるため、タブ自体には持たせずにメモリ上で一度だけ受け渡す。
 */
const pendingInputs = new Map<string, string>();

export function queueTerminalInitialInput(sessionKey: string, input: string): void {
  if (input.trim()) pendingInputs.set(sessionKey, input);
}

export function takeTerminalInitialInput(sessionKey: string): string | undefined {
  const input = pendingInputs.get(sessionKey);
  pendingInputs.delete(sessionKey);
  return input;
}
