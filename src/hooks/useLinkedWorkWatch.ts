import { useEffect, useRef, type MutableRefObject } from "react";
import {
  LINKED_WORK_TICK_INTERVAL_MS,
  selectLinkedWorkWatchTargets,
  shouldRunLinkedWorkWatch,
} from "../lib/linkedWorkWatch";
import type { EpicGroup, QuickStandaloneSession } from "../types/kanban";

interface UseLinkedWorkWatchParams {
  stateLoaded: boolean;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  /** 既存の同期の入口。watchOnly で、監視対象だけに絞った同期になる。 */
  syncLinks: (opts: { watchOnly: boolean }) => Promise<void>;
  /** プロジェクト常駐エージェントが有効な場合、Rust 側に一元化して二重監視を防ぐ。 */
  residentAgentEnabled?: boolean | undefined;
}

/**
 * 紐付いた PR のマージと Issue のクローズを、ウィンドウに戻ったとき・前面で使っている間に拾う。
 * 対象（開いた PR か Issue が紐付いた未完了のセッション）がなければ gh を呼ばない。
 */
export function useLinkedWorkWatch(params: UseLinkedWorkWatchParams): void {
  const latest = useRef(params);
  latest.current = params;
  const lastRunAtRef = useRef<number | null>(Date.now());

  useEffect(() => {
    const run = (trigger: "focus" | "tick") => {
      const p = latest.current;
      if (!p.stateLoaded || p.isSwitchingRepoRef.current || p.residentAgentEnabled) return;
      const now = Date.now();
      const due = shouldRunLinkedWorkWatch({
        trigger,
        now,
        lastRunAt: lastRunAtRef.current,
        visible: document.visibilityState === "visible",
        focused: document.hasFocus(),
      });
      if (!due) return;
      const targets = selectLinkedWorkWatchTargets(p.epics, p.quickSessions);
      if (targets.prNumbers.length === 0 && targets.issueNumbers.length === 0) return;
      lastRunAtRef.current = now;
      void p.syncLinks({ watchOnly: true });
    };
    const onFocus = () => run("focus");
    const onVisibility = () => {
      if (document.visibilityState === "visible") run("focus");
    };
    const timer = window.setInterval(() => run("tick"), LINKED_WORK_TICK_INTERVAL_MS);
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);
}
