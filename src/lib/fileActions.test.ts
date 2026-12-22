import { useBoardUi } from "@/features/board/uiStore";
import { useUpgradePrompt } from "@/store/upgradePrompt";
import { useWorkspace } from "@/store/workspace";
import { student } from "@/domain/testBoard";
import type { CreatedFile, WorkspaceSnapshot } from "./api";
import { beforeEach, expect, test, vi } from "vitest";
import {
  createWorkFileWithDialog,
  finishCreate,
  closeWorkFile,
  unlockWorkFile,
  openRequestedFile,
  saveWorkFileAsWithDialog,
  saveWorkFileCopyWithDialog,
} from "./fileActions";

const { save, saveAs, copy, create, refresh, openFile, closeFile, unlock, toast } = vi.hoisted(() => ({
  save: vi.fn(),
  saveAs: vi.fn(),
  copy: vi.fn(),
  create: vi.fn(),
  refresh: vi.fn(),
  openFile: vi.fn(),
  closeFile: vi.fn(),
  unlock: vi.fn(),
  toast: { success: vi.fn(), warning: vi.fn(), error: vi.fn() },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ save }));
vi.mock("sonner", () => ({ toast }));
vi.mock("@/lib/api", () => ({
  api: {
    getWorkspaceSnapshot: refresh,
    openWorkFile: openFile,
    closeWorkFile: closeFile,
    unlockWorkFile: unlock,
    createWorkFile: create,
    saveWorkFileAs: saveAs,
    saveWorkFileCopy: copy,
  },
  errorMessage: String,
  errorCode: (e: { code?: string }) => e.code,
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setTitle: vi.fn() }) }));

const store = useWorkspace.getState;
const ui = useBoardUi.getState;
function snapshot(sessionId: number, name = "한별"): WorkspaceSnapshot {
  const fileName = sessionId === 1 ? "원본.mix" : "새.mix";
  return {
    workspace: {
      sessionId,
      path: fileName,
      fileName,
      title: fileName,
      readOnly: false,
      targetGrade: "3학년",
      classCount: 1,
      studentCount: 1,
      xlsxFileName: null,
      pdfFileName: null,
      pdfLinkedCount: 0,
      encrypted: false,
      locked: false,
      createdAt: "",
      updatedAt: "",
    },
    board: {
      students: [student({ id: 1, name, curClass: 1, curNumber: 1 })],
      studentPlacements: null,
      gaps: [],
      classStates: [],
      rules: [],
      dismissedTwins: [],
      history: null,
      canUndo: false,
      canRedo: false,
    },
    rosterVersion: String(sessionId),
  };
}
function selectStudent() {
  ui().toggleSelect(1);
  ui().openDialog({ kind: "memo", studentId: 1 });
  ui().setHighlight([1]);
  ui().setPreviewViolation(new Set([2]));
}
function expectCleared() {
  expect(ui().selected).toEqual([]);
  expect(ui().dialog).toBeNull();
  expect(ui().highlight.size).toBe(0);
  expect(ui().previewViolation.size).toBe(0);
  expect(store().pendingReadingPrompt).toBe(false);
}

const source = { path: "두 학년.xlsx", sha256: "해시", grade: "3학년" };
const opened: Extract<CreatedFile, { status: "opened" }> = {
  status: "opened",
  workspace: snapshot(2).workspace,
  report: {
    fileName: source.path,
    totalRows: 1,
    imported: 1,
    warnings: [],
    targetGrade: source.grade,
    otherGrades: [],
    classCount: 1,
    classes: [],
    sameNameGroups: [],
    romanNameCount: 1,
  },
};

beforeEach(async () => {
  vi.resetAllMocks();
  closeFile.mockResolvedValue(undefined);
  await store().setWorkspace(null);
  useBoardUi.setState(useBoardUi.getInitialState());
  refresh.mockResolvedValue(snapshot(1));
  await store().refresh();
  refresh.mockClear();
  save.mockResolvedValue("새.mix");
});

test("교체 실패 시 생성 실패를 알리고 원본 세션을 다시 읽는다", async () => {
  create.mockRejectedValueOnce(new Error("교체 실패"));
  expect(await createWorkFileWithDialog(source)).toBeNull();
  expect(toast.error).toHaveBeenCalledOnce();
  expect(refresh).toHaveBeenCalledOnce();
});

test("커밋 후 재열기 실패는 생성 완료로 안내한다", async () => {
  create.mockResolvedValueOnce({ status: "saved", path: "새.mix", warning: "재열기 실패" });
  expect(await createWorkFileWithDialog(source)).toMatchObject({ status: "saved" });
  expect(toast.warning).toHaveBeenCalledWith(expect.stringContaining("열지 못했습니다"), {
    description: "새.mix\n재열기 실패",
  });
  expect(refresh).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
});

test("저장 후 화면 갱신이 실패해도 생성 성공을 유지하고 이전 보드를 비운다", async () => {
  refresh.mockRejectedValueOnce(new Error("갱신 실패"));
  await finishCreate(opened);
  expect(store().workspace).toBeNull();
  expectCleared();
  expect(toast.warning).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
  expect(toast.success).not.toHaveBeenCalled();
});

test("고른 학년으로 파일을 만들고, 결과를 확인하기 전에는 화면을 바꾸지 않는다", async () => {
  refresh.mockResolvedValueOnce(snapshot(2, "JANE"));
  create.mockResolvedValueOnce(opened);
  expect(await createWorkFileWithDialog(source)).toBe(opened);
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: expect.stringMatching(/^\d{4}_3학년_/) }));
  expect(create).toHaveBeenCalledWith(null, "새.mix", source);
  expect(refresh).not.toHaveBeenCalled();
  await finishCreate(opened);
  expect(refresh).toHaveBeenCalledOnce();
  expect(toast.success).toHaveBeenCalledOnce();
  expect(store().pendingReadingPrompt).toBe(true);
});

test("저장 위치를 고르지 않으면 파일을 만들지 않는다", async () => {
  save.mockResolvedValueOnce(null);
  expect(await createWorkFileWithDialog(source)).toBeNull();
  expect(create).not.toHaveBeenCalled();
});

test("저장 대화상자에서 파일이 바뀌어도 요청에는 시작한 세션을 보낸다", async () => {
  for (const [action, command] of [
    [saveWorkFileAsWithDialog, saveAs],
    [saveWorkFileCopyWithDialog, copy],
  ] as const) {
    const previous = store().workspace!.sessionId;
    save.mockImplementationOnce(async () => {
      refresh.mockResolvedValueOnce(snapshot(previous + 1));
      await store().refresh();
      return "새.mix";
    });
    command.mockRejectedValueOnce(new Error("세션 변경"));
    await action();
    expect(command).toHaveBeenCalledWith(previous, "새.mix");
  }
  expect(toast.error).toHaveBeenCalledTimes(2);
  expect(toast.success).not.toHaveBeenCalled();
});

test("다른 이름으로 저장 후 재열기 실패는 원본 화면을 유지하고 저장 완료를 알린다", async () => {
  saveAs.mockResolvedValueOnce({ status: "saved", path: "새.mix", warning: "재열기 실패" });
  await saveWorkFileAsWithDialog();
  expect(toast.warning).toHaveBeenCalledWith(expect.stringContaining("저장했지만"), {
    description: "새.mix\n재열기 실패",
  });
  expect(toast.error).not.toHaveBeenCalled();
  expect(refresh).not.toHaveBeenCalled();
  expect(store().workspace?.sessionId).toBe(1);
});

test("다른 이름으로 저장 후 갱신 실패는 이전 보드를 비우고 저장 완료를 알린다", async () => {
  saveAs.mockResolvedValueOnce(opened);
  refresh.mockRejectedValueOnce(new Error("갱신 실패"));
  await saveWorkFileAsWithDialog();
  expect(store().workspace).toBeNull();
  expectCleared();
  expect(toast.warning).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
});

test("열기 실패는 현재 보드의 선택과 대화상자를 보존한다", async () => {
  selectStudent();
  openFile.mockRejectedValueOnce(new Error("열기 실패"));
  expect(await openRequestedFile("다른.mix", { confirm: false })).toBe(false);
  expect(store().boardKey).toBe(1);
  expect(ui().selected).toEqual([1]);
  expect(ui().dialog?.kind).toBe("memo");
});

test("이전 형식 파일은 확인한 뒤에만 바꿔서 연다", async () => {
  selectStudent();
  openFile.mockReset();
  toast.error.mockClear();
  openFile.mockRejectedValue({ code: "needs_upgrade" });
  const declined = openRequestedFile("이전.mix", { confirm: false });
  await vi.waitFor(() => expect(useUpgradePrompt.getState()).toMatchObject({ open: true, path: "이전.mix" }));
  useUpgradePrompt.getState().answer(false);
  expect(await declined).toBe(false);
  expect(useUpgradePrompt.getState().open).toBe(false);
  expect(openFile.mock.calls).toEqual([["이전.mix", false]]);
  expect(ui().selected).toEqual([1]);

  openFile.mockReset();
  openFile.mockRejectedValueOnce({ code: "needs_upgrade" });
  openFile.mockResolvedValueOnce({ workspace: snapshot(2).workspace, warnings: [] });
  refresh.mockResolvedValueOnce(snapshot(2));
  const accepted = openRequestedFile("이전.mix", { confirm: false });
  await vi.waitFor(() => expect(useUpgradePrompt.getState().open).toBe(true));
  useUpgradePrompt.getState().answer(true);
  expect(await accepted).toBe(true);
  expect(openFile.mock.calls).toEqual([
    ["이전.mix", false],
    ["이전.mix", true],
  ]);
  expect(toast.error).not.toHaveBeenCalled();
});

test("같은 학생 ID가 있는 다른 파일에서는 보드를 다시 만들고 표시 설정만 유지한다", async () => {
  selectStudent();
  ui().setPrefs({ showBirth: true });
  const prefs = ui().prefs;
  const next = snapshot(2, "다른 학생");
  openFile.mockResolvedValueOnce({ workspace: next.workspace, warnings: [] });
  refresh.mockResolvedValueOnce(next);
  expect(await openRequestedFile("새.mix", { confirm: false })).toBe(true);
  expect(store().boardKey).toBe(2);
  expect(store().studentsById.get(1)?.name).toBe("다른 학생");
  expect(ui().prefs).toBe(prefs);
  expectCleared();
});

test("다른 이름으로 저장과 암호 설정은 같은 작업의 검색과 선택을 유지하고 세션은 갱신한다", async () => {
  selectStudent();
  saveAs.mockResolvedValueOnce(opened);
  refresh.mockResolvedValueOnce(snapshot(2));
  await saveWorkFileAsWithDialog();
  expect(store().boardKey).toBe(1);
  expect(ui().dialog).toBeNull();
  expect(ui().previewViolation.size).toBe(0);
  expect(ui().selected).toEqual([1]);
  const encrypted = snapshot(3);
  encrypted.workspace.encrypted = true;
  refresh.mockResolvedValue(encrypted);
  await store().setWorkspace(encrypted.workspace, 2);
  expect(store().boardKey).toBe(1);
  expect(ui().selected).toEqual([1]);
  expect(ui().highlight.has(1)).toBe(true);
  const edit = vi.fn().mockResolvedValue(null);
  await store().mutate(edit, "오류");
  expect(edit).toHaveBeenCalledWith(3);
});

test("저장 응답과 다른 세션으로 이동했다면 기존 선택과 가져오기 안내를 넘기지 않는다", async () => {
  selectStudent();
  refresh.mockResolvedValue(snapshot(3));
  await store().refresh({ sessionId: 2, continueFrom: 1, promptReading: true });
  expect(store().boardKey).toBe(3);
  expectCleared();
});

test("잠금 및 닫기는 학생 자료와 임시 UI를 함께 비운다", async () => {
  selectStudent();
  await store().setWorkspace({ ...snapshot(2).workspace, locked: true, encrypted: true });
  expect(store().studentsById.size).toBe(0);
  expect(store().boardKey).toBeNull();
  expectCleared();
  refresh.mockResolvedValueOnce(snapshot(2));
  await store().setWorkspace(snapshot(2).workspace);
  selectStudent();
  await closeWorkFile();
  expect(closeFile).toHaveBeenCalledOnce();
  expect(store().workspace).toBeNull();
  expect(store().students).toEqual([]);
  expectCleared();
});

test("늦게 도착한 이전 갱신의 성공과 실패는 현재 보드에 영향을 주지 않는다", async () => {
  for (const fail of [false, true]) {
    let finish!: () => void;
    refresh.mockImplementationOnce(
      () =>
        new Promise((resolve, reject) => {
          finish = () => (fail ? reject(new Error("이전 요청 실패")) : resolve(snapshot(2)));
        }),
    );
    const previous = store().setWorkspace(snapshot(2).workspace);
    refresh.mockResolvedValueOnce(snapshot(3));
    await store().refresh();
    ui().openDialog({ kind: "help" });
    finish();
    await previous;
    expect(store().workspace?.sessionId).toBe(3);
    expect(ui().dialog?.kind).toBe("help");
  }
});

test("같은 명단 버전이라도 다른 세션의 배치만 받아 이전 학생에 적용하지 않는다", async () => {
  const partial = snapshot(2);
  partial.rosterVersion = "1";
  partial.board = { ...partial.board!, students: null, studentPlacements: [[1, 2, 1, null, false]] };
  refresh.mockResolvedValueOnce(partial).mockResolvedValueOnce(snapshot(2, "다른 학생"));
  await store().refresh();
  expect(refresh).toHaveBeenLastCalledWith(false, null);
  expect(store().studentsById.get(1)?.name).toBe("다른 학생");
});

test("저장 직후 갱신 요청이 겹쳐도 마지막 응답에 저장 전환 정책을 적용한다", async () => {
  selectStudent();
  let finish!: () => void;
  refresh.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve(snapshot(2));
      }),
  );
  const saving = store().refresh({ sessionId: 2, continueFrom: 1 });
  refresh.mockResolvedValueOnce(snapshot(2));
  await store().refresh();
  finish();
  await saving;
  expect(store().workspace?.sessionId).toBe(2);
  expect(store().boardKey).toBe(1);
  expect(ui().selected).toEqual([1]);
  expect(ui().dialog).toBeNull();
});

test("이전 파일에서 시작한 편집 결과가 늦게 도착해도 새 파일을 갱신하거나 선택을 바꾸지 않는다", async () => {
  let finish!: () => void;
  const edit = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const saving = store().mutate(edit, "메모 저장 실패");
  refresh.mockResolvedValueOnce(snapshot(2));
  await store().refresh();
  selectStudent();
  finish();
  expect(await saving).toBeUndefined();
  expect(edit).toHaveBeenCalledWith(1);
  expect(refresh).toHaveBeenCalledOnce();
  expect(store().workspace?.sessionId).toBe(2);
  expect(ui().selected).toEqual([1]);
  expect(ui().dialog?.kind).toBe("memo");
});

test("연 파일을 화면에 읽지 못하면 그 세션만 닫아 첫 화면에서 새로 만들 수 있게 한다", async () => {
  openFile.mockResolvedValueOnce({ workspace: snapshot(2).workspace, warnings: [] });
  refresh.mockRejectedValueOnce(new Error("손상된 값"));
  expect(await openRequestedFile("새.mix", { confirm: false })).toBe(false);
  expect(store().workspace).toBeNull();
  expect(closeFile).toHaveBeenCalledExactlyOnceWith(2);
});

test("생성 실패 후 현재 파일도 읽지 못하면 파일과 화면을 함께 닫는다", async () => {
  create.mockRejectedValueOnce(new Error("교체 실패"));
  refresh.mockRejectedValueOnce(new Error("갱신 실패"));
  closeFile.mockRejectedValueOnce(new Error("닫기 실패"));
  expect(await createWorkFileWithDialog(source)).toBeNull();
  expect(closeFile).toHaveBeenCalledExactlyOnceWith();
  expect(store().workspace).toBeNull();
});

test("잠금 해제 후 내용을 읽지 못하면 파일을 닫고 이유를 알린다", async () => {
  await store().setWorkspace({ ...snapshot(2).workspace, locked: true, encrypted: true });
  unlock.mockResolvedValueOnce({ ...snapshot(2).workspace, encrypted: true });
  refresh.mockRejectedValueOnce("손상된 값");
  await unlockWorkFile(2, "암호");
  expect(store().workspace).toBeNull();
  expect(closeFile).toHaveBeenCalledExactlyOnceWith(2);
  expect(toast.error).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("파일을 닫았습니다"), {
    description: "손상된 값",
  });
});

test("비밀번호가 틀리면 잠금 화면을 유지하고 오류를 화면에 넘긴다", async () => {
  await store().setWorkspace({ ...snapshot(2).workspace, locked: true, encrypted: true });
  unlock.mockRejectedValueOnce("비밀번호가 맞지 않습니다.");
  await expect(unlockWorkFile(2, "틀림")).rejects.toBe("비밀번호가 맞지 않습니다.");
  expect(store().workspace?.locked).toBe(true);
  expect(closeFile).not.toHaveBeenCalled();
  expect(toast.error).not.toHaveBeenCalled();
});
