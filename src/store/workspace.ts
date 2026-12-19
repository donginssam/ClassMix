import { create } from "zustand";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "sonner";
import { useBoardUi } from "@/features/board/uiStore";
import {
  api,
  errorMessage,
  type BoardData,
  type ChangeReceipt,
  type ChangeSet,
  type Student,
  type WorkspaceInfo,
  type WorkspaceSnapshot,
} from "@/lib/api";
import { reuseList, reuseStudentPlacements, sameValue } from "./reuse";

// 저장·암호 설정으로 세션이 바뀔 때만 이전 보드와 연결한다.
export interface WorkspaceTransition {
  sessionId: number;
  continueFrom?: number;
  promptReading?: boolean;
}

interface WorkspaceState extends BoardData {
  /** 검색어 등 보드 내부 상태를 공유할 작업의 첫 세션 ID */
  boardKey: number | null;
  workspace: WorkspaceInfo | null;
  studentsById: ReadonlyMap<number, Student>;
  rosterVersion: string | null;
  historyError: string | null;
  setHistoryOpen: (open: boolean) => void;
  /** 지정한 변경을 되돌린다. 대상이 바뀌었으면 false, 실행이 실패했으면 undefined */
  undoIfLatest: (receipt: ChangeReceipt) => Promise<boolean | undefined>;
  /** XLSX를 막 가져와 로마자 성명 한글 표기 입력 단계를 띄워야 하는지 */
  pendingReadingPrompt: boolean;
  dismissReadingPrompt: (sessionId: number) => void;
  /** 작업 파일·보드 데이터를 다시 읽는다 */
  refresh: (transition?: WorkspaceTransition) => Promise<void>;
  /** void를 반환하는 저장도 성공과 실패를 구분한다. 파일이 바뀌면 결과를 버린다. */
  mutate: <T>(
    operation: (sessionId: number) => Promise<T>,
    failure: string,
  ) => Promise<{ value: T; refreshed: boolean } | undefined>;
  setWorkspace: (w: WorkspaceInfo | null, continueFrom?: number) => Promise<void>;
  /** 변경 묶음을 적용하고 다시 읽는다. 성공하면 저장한 변경의 식별값을 돌려준다. */
  applyChange: (sessionId: number, cs: ChangeSet) => Promise<ChangeReceipt | null | undefined>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
}

async function updateTitle(w: WorkspaceInfo | null) {
  try {
    await getCurrentWindow().setTitle(w ? `${w.fileName}${w.readOnly ? " (읽기 전용)" : ""} — ClassMix` : "ClassMix");
  } catch {
    // 브라우저 미리보기 등 Tauri 밖에서는 무시
  }
}

const EMPTY_BOARD: BoardData & Pick<WorkspaceState, "studentsById" | "rosterVersion" | "historyError"> = {
  students: [],
  studentsById: new Map(),
  rosterVersion: null,
  gaps: [],
  classStates: [],
  rules: [],
  dismissedTwins: [],
  history: null,
  historyError: null,
  canUndo: false,
  canRedo: false,
};

function snapshotStudents(snapshot: WorkspaceSnapshot | null, previous: WorkspaceState): Student[] | null {
  const board = snapshot?.board;
  if (!board) return null;
  if (board.students) return reuseList(previous.students, board.students, (s) => s.id);
  if (snapshot?.workspace.sessionId !== previous.workspace?.sessionId) return null;
  if (!board.studentPlacements || !previous.rosterVersion || previous.rosterVersion !== snapshot.rosterVersion)
    return null;
  return reuseStudentPlacements(previous.students, previous.studentsById, board.studentPlacements);
}

export const useWorkspace = create<WorkspaceState>((set, get) => {
  let refreshVersion = 0;
  // 저장 직후 이력 조회 등으로 갱신이 겹쳐도 마지막 요청이 같은 전환 정보를 사용한다.
  let pendingTransition: WorkspaceTransition | undefined;

  const clearBoard = async (workspace: WorkspaceInfo | null) => {
    ++refreshVersion;
    pendingTransition = undefined;
    useBoardUi.getState().switchSession(false);
    set({ workspace, boardKey: null, pendingReadingPrompt: false, ...EMPTY_BOARD });
    await updateTitle(workspace);
  };

  const loadSnapshot = async (version: number, transition?: WorkspaceTransition) => {
    const includeHistory = useBoardUi.getState().prefs.historyOpen;
    const fetchSnapshot = (knownRosterVersion: string | null) =>
      api.getWorkspaceSnapshot(includeHistory, knownRosterVersion).catch((error: unknown) => {
        if (version === refreshVersion && includeHistory && useBoardUi.getState().prefs.historyOpen) {
          set({ historyError: errorMessage(error) });
        }
        throw error;
      });
    const known = transition && transition.sessionId !== get().workspace?.sessionId ? null : get().rosterVersion;
    let snapshot = await fetchSnapshot(known);
    if (version !== refreshVersion) return;
    let students = snapshotStudents(snapshot, get());
    if (snapshot?.board && !students) {
      snapshot = await fetchSnapshot(null);
      if (version !== refreshVersion) return;
      students = snapshotStudents(snapshot, get());
      if (snapshot?.board && !students) throw new Error("학생 목록을 다시 불러올 수 없습니다.");
    }
    const board = snapshot?.board;
    let workspace = snapshot?.workspace ?? null;
    if (!workspace || workspace.locked || !board || !students) return clearBoard(workspace);

    const previous = get();
    const changed = previous.workspace?.sessionId !== workspace.sessionId || previous.boardKey === null;
    const expected = transition?.sessionId === workspace.sessionId;
    const continuing =
      expected && previous.boardKey !== null && transition.continueFrom === previous.workspace?.sessionId;
    pendingTransition = undefined;
    if (changed) useBoardUi.getState().switchSession(continuing);
    const boardKey = changed && !continuing ? workspace.sessionId : previous.boardKey;
    const pendingReadingPrompt =
      (expected && transition.promptReading === true) || (!changed && previous.pendingReadingPrompt);
    set((prev) => {
      if (prev.workspace && workspace && sameValue(prev.workspace, workspace)) workspace = prev.workspace;
      const history = useBoardUi.getState().prefs.historyOpen ? board.history : null;
      return {
        workspace,
        boardKey,
        pendingReadingPrompt,
        students,
        studentsById: students === prev.students ? prev.studentsById : new Map(students.map((s) => [s.id, s])),
        rosterVersion: snapshot?.rosterVersion ?? null,
        gaps: reuseList(prev.gaps, board.gaps, (g) => g.id),
        classStates: reuseList(prev.classStates, board.classStates, (c) => c.class),
        rules: reuseList(prev.rules, board.rules, (r) => r.id),
        dismissedTwins: reuseList(prev.dismissedTwins, board.dismissedTwins, ([a, b]) => `${a}-${b}`),
        history: history && prev.history ? reuseList(prev.history, history, (h) => h.id) : history,
        historyError: null,
        canUndo: board.canUndo,
        canRedo: board.canRedo,
      };
    });
    await updateTitle(workspace);
  };

  const refresh: WorkspaceState["refresh"] = async (transition) => {
    const version = ++refreshVersion;
    const active = transition ?? pendingTransition;
    pendingTransition = active;
    try {
      await loadSnapshot(version, active);
    } catch (error) {
      // 이전 요청의 실패가 이미 전환된 화면을 지우지 않도록 한다.
      if (version !== refreshVersion) return;
      if (active && (active.sessionId !== get().workspace?.sessionId || get().workspace?.locked)) {
        await clearBoard(null);
        // 화면만 비우면 Rust에 남은 파일 때문에 첫 화면에서 새 파일을 만들 수 없다.
        await api.closeWorkFile(active.sessionId).catch(() => undefined);
      }
      throw error;
    } finally {
      if (version === refreshVersion) pendingTransition = undefined;
    }
  };

  const mutate: WorkspaceState["mutate"] = async (operation, failure) => {
    const sessionId = get().workspace?.sessionId;
    if (sessionId === undefined) return;
    const current = () => get().workspace?.sessionId === sessionId;
    let result;
    try {
      result = { value: await operation(sessionId), refreshed: false };
    } catch (e) {
      if (current()) toast.error(failure, { description: errorMessage(e) });
    }
    // 다른 창에서 바뀐 내용 등으로 저장이 거절되어도 최신 상태를 읽는다.
    if (!current()) return;
    try {
      await refresh();
      if (result) result.refreshed = true;
    } catch (e) {
      if (current())
        toast.warning("화면을 새로 고치지 못했습니다.", {
          description: result ? "변경 사항은 저장되었습니다. 작업 파일을 다시 열어 주세요." : errorMessage(e),
        });
    }
    return current() ? result : undefined;
  };

  const replay = async (operation: (sessionId: number) => Promise<string | null>, action: string, failure: string) => {
    const label = (await mutate(operation, failure))?.value;
    if (label) toast(`${action}: ${label}`);
    return label;
  };

  const undo = async () => {
    await replay(api.undoChange, "되돌리기", "되돌리지 못했습니다.");
  };

  return {
    workspace: null,
    boardKey: null,
    ...EMPTY_BOARD,
    setHistoryOpen: (open) => {
      useBoardUi.getState().setPrefs({ historyOpen: open });
      if (open) void refresh().catch(() => undefined);
      else set({ history: null, historyError: null });
    },
    pendingReadingPrompt: false,
    dismissReadingPrompt: (sessionId) => {
      if (get().workspace?.sessionId === sessionId) set({ pendingReadingPrompt: false });
    },
    refresh,
    setWorkspace: async (workspace, continueFrom) => {
      if (!workspace || workspace.locked) return clearBoard(workspace);
      await refresh({ sessionId: workspace.sessionId, continueFrom });
    },
    mutate,
    applyChange: async (sessionId, cs) =>
      (await mutate(() => api.applyChange(sessionId, cs), "변경하지 못했습니다."))?.value,
    undo,
    redo: async () => {
      await replay(api.redoChange, "다시 실행하기", "다시 실행하지 못했습니다.");
    },
    undoIfLatest: async (receipt) => {
      if (get().workspace?.sessionId !== receipt.sessionId) return false;
      const label = await replay((sessionId) => api.undoChange(sessionId, receipt), "되돌리기", "되돌리지 못했습니다.");
      return label === undefined ? undefined : label !== null;
    },
  };
});
