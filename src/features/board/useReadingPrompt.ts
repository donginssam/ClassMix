import { useEffect } from "react";
import { hasRomanLetters } from "@/domain/normalize";
import { useWorkspace } from "@/store/workspace";
import { useBoardUi } from "./uiStore";

export function openPendingReadingPrompt(sessionId: number) {
  const { workspace, pendingReadingPrompt, dismissReadingPrompt } = useWorkspace.getState();
  const ui = useBoardUi.getState();
  if (workspace?.sessionId !== sessionId || workspace.readOnly || !pendingReadingPrompt || ui.dialog) return;
  dismissReadingPrompt(sessionId);
  ui.openDialog({ kind: "reading", studentIds: "all" });
}

export function useReadingPrompt() {
  const workspace = useWorkspace((s) => s.workspace)!;
  const students = useWorkspace((s) => s.students);
  const pendingReadingPrompt = useWorkspace((s) => s.pendingReadingPrompt);
  const dismissReadingPrompt = useWorkspace((s) => s.dismissReadingPrompt);
  const dialog = useBoardUi((s) => s.dialog);
  const readOnly = workspace.readOnly;
  // XLSX를 막 가져왔으면 로마자 성명 한글 표기 입력 단계를 띄운다(대상이 있을 때만).
  useEffect(() => {
    if (!pendingReadingPrompt || dialog) return;
    const sessionId = workspace.sessionId;
    if (readOnly || !students.some((s) => hasRomanLetters(s.name))) {
      dismissReadingPrompt(sessionId);
      return;
    }
    // 가져오기 결과 창의 포커스 복귀가 끝난 뒤, 같은 세션에서만 연다.
    const timer = window.setTimeout(() => openPendingReadingPrompt(sessionId), 250);
    return () => window.clearTimeout(timer);
  }, [pendingReadingPrompt, workspace.sessionId, dialog, students, readOnly, dismissReadingPrompt]);
}
