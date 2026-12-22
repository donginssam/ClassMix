import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { student } from "@/domain/testBoard";
import { useWorkspace } from "@/store/workspace";
import { useBoardUi } from "./uiStore";
import { BoardScreen } from "./BoardScreen";
import { findStudents } from "./BoardSearch";
import { actions } from "./actions";
import { openPendingReadingPrompt } from "./useReadingPrompt";
import { finishDrop, resolveDrop } from "./useBoardDrag";
import { boardShortcut } from "./useBoardShortcuts";
import { deviationScale } from "./useBoardMetrics";
import { overallStats } from "@/domain/stats";

// 서버 렌더링에서는 Zustand가 초기 상태를 읽으므로 테스트용 보드로 초기화한다.
vi.mock("zustand", async (importOriginal) => {
  const { create } = await importOriginal<typeof import("zustand")>();
  return {
    create: (init: import("zustand").StateCreator<unknown>) => {
      const store = create(init);
      return Object.assign((select: (s: unknown) => unknown) => select(store.getState()), store);
    },
  };
});

function prepareBoard(readOnly = false) {
  useBoardUi.setState(useBoardUi.getInitialState());
  useWorkspace.setState(useWorkspace.getInitialState());
  const students = [
    student({ id: 1, name: "김가람", curClass: 1, curNumber: 1 }),
    student({ id: 2, name: "이나래", curClass: 2, curNumber: 1 }),
  ];
  useWorkspace.setState({
    workspace: {
      sessionId: 1,
      path: "작업.mix",
      fileName: "작업.mix",
      title: "작업",
      readOnly,
      targetGrade: "3학년",
      classCount: 2,
      studentCount: 2,
      xlsxFileName: null,
      pdfFileName: null,
      pdfLinkedCount: 0,
      encrypted: false,
      locked: false,
      createdAt: "",
      updatedAt: "",
    },
    students,
    studentsById: new Map(students.map((s) => [s.id, s])),
  });
  useBoardUi.setState({ selected: [1, 2] });
}

for (const readOnly of [false, true]) {
  test(`보드 주요 구성과 선택 도구 (읽기 전용 ${readOnly})`, () => {
    prepareBoard(readOnly);
    const html = renderToStaticMarkup(createElement(TooltipProvider, null, createElement(BoardScreen)));
    expect(html).toContain("작업.mix");
    expect(html).toContain("김가람");
    expect(html).toContain("이나래");
    expect(html.includes("두 학생 바꾸기")).toBe(!readOnly);
    for (const target of ["board", "file", "number", "separation", "export"])
      expect(html).toContain(`data-tour="${target}"`);
  });
}

test("이름 검색은 공백·대소문자와 한글 표기를 처리하고 반·번호 순으로 반환한다", () => {
  const students = [
    student({ id: 1, name: "Grace Lee", sortName: "그레이스 리", curClass: 2, curNumber: 1 }),
    student({ id: 2, name: "GRACE KIM", sortName: "그레이스 김", curClass: 1, curNumber: 2 }),
    student({ id: 3, name: "강그레이스", curClass: 1, curNumber: 1 }),
  ];
  expect(findStudents(students, "  ")).toEqual([]);
  expect(findStudents(students, "g raCE").map((s) => s.id)).toEqual([2, 1]);
  expect(findStudents(students, "그레이스").map((s) => s.id)).toEqual([3, 2, 1]);
  expect(students.map((s) => s.id)).toEqual([1, 2, 3]);
});

test("학생 위에 놓으면 교환하고 반 위에 놓으면 이동한다. 같은 반과 바깥은 무시한다", () => {
  const from = { studentId: 7, cls: 2 };
  expect(resolveDrop(from, { cls: 3, studentId: 9 })).toEqual({ kind: "swap", a: 7, b: 9, fromCls: 2, toCls: 3 });
  expect(resolveDrop(from, { cls: 1 })).toEqual({ kind: "move", a: 7, fromCls: 2, toCls: 1 });
  expect(resolveDrop(from, { cls: 2, studentId: 8 })).toBeNull();
  expect(resolveDrop(from, undefined)).toBeNull();
  expect(resolveDrop(undefined, { cls: 2 })).toBeNull();
});

test("성적 편차 막대는 학년 평균의 2%와 실제 최대 편차 중 큰 값을 쓴다", () => {
  const scale = (a: number | null, b: number | null) =>
    deviationScale(
      overallStats(
        2,
        [
          student({ name: "가", curClass: 1, curNumber: 1, baseScore: a }),
          student({ name: "나", curClass: 2, curNumber: 1, baseScore: b }),
        ],
        [],
      ),
    );
  expect(scale(null, null)).toBe(1);
  expect(scale(7900, 8100)).toBe(160);
  expect(scale(7000, 9000)).toBe(1000);
});

function key(key: string, options: Partial<KeyboardEvent> = {}) {
  return { key, ...options } as KeyboardEvent;
}

test("단축키는 macOS 메뉴와 Windows 키보드의 실행 취소·다시 실행을 구분한다", () => {
  const ctrl = { ctrlKey: true };
  expect(boardShortcut(key("z", ctrl), false, false)).toBe("undo");
  expect(boardShortcut(key("Z", { ...ctrl, shiftKey: true }), false, false)).toBe("redo");
  expect(boardShortcut(key("y", ctrl), false, false)).toBe("redo");
  expect(boardShortcut(key("z", { metaKey: true }), false, true)).toBeNull();
  expect(boardShortcut(key("z", ctrl), false, true)).toBeNull();
});

test("입력칸에서는 텍스트 편집을 우선하고 열린 대화상자에서 보드 조작을 막는다", () => {
  const input = { tagName: "INPUT" } as HTMLInputElement;
  expect(boardShortcut(key("z", { ctrlKey: true, target: input }), false, false)).toBeNull();
  expect(boardShortcut(key("?", { target: input }), false, false)).toBeNull();
  expect(boardShortcut(key("F1", { target: input }), false, false)).toBe("help");
  expect(boardShortcut(key("Escape"), true, false)).toBeNull();
  expect(boardShortcut(key("Escape"), false, false)).toBe("clear");
  expect(boardShortcut(key("f", { metaKey: true }), true, true)).toBe("search");
  expect(boardShortcut(key("o", { ctrlKey: true }), false, false)).toBe("open");
  expect(boardShortcut(key("S", { metaKey: true, shiftKey: true }), false, true)).toBe("saveAs");
  expect(boardShortcut(key("e", { ctrlKey: true }), false, false)).toBe("export");
});

test("세션이 바뀌면 이전 드래그의 이동·교환과 미리보기 정리를 무시한다", () => {
  prepareBoard();
  useBoardUi.getState().setPreviewViolation(new Set([2]));
  const move = vi.spyOn(actions, "move").mockResolvedValue(true);
  const swap = vi.spyOn(actions, "swap").mockResolvedValue(true);
  try {
    const from = { studentId: 1, cls: 1 };
    const target = resolveDrop(from, { cls: 2 });
    const other = resolveDrop(from, { cls: 2, studentId: 2 });
    finishDrop(0, target);
    finishDrop(0, other);
    expect(move).not.toHaveBeenCalled();
    expect(swap).not.toHaveBeenCalled();
    expect(useBoardUi.getState().selected).toEqual([1, 2]);
    expect(useBoardUi.getState().previewViolation.has(2)).toBe(true);
    finishDrop(1, target);
    expect(move).toHaveBeenCalledWith(1, 2);
    expect(useBoardUi.getState().selected).toEqual([]);
    expect(useBoardUi.getState().previewViolation.size).toBe(0);
    finishDrop(1, other);
    expect(swap).toHaveBeenCalledWith(1, 2);
  } finally {
    move.mockRestore();
    swap.mockRestore();
  }
});

test("한글 표기 안내는 가져온 세션에서 다른 대화상자가 닫힌 뒤 한 번만 연다", () => {
  prepareBoard();
  useWorkspace.setState({ pendingReadingPrompt: true });
  const ui = useBoardUi.getState;
  openPendingReadingPrompt(0);
  expect(ui().dialog).toBeNull();
  ui().openDialog({ kind: "help" });
  openPendingReadingPrompt(1);
  expect(ui().dialog?.kind).toBe("help");
  expect(useWorkspace.getState().pendingReadingPrompt).toBe(true);
  ui().closeDialog();
  openPendingReadingPrompt(1);
  expect(ui().dialog).toEqual({ kind: "reading", studentIds: "all" });
  ui().closeDialog();
  openPendingReadingPrompt(1);
  expect(ui().dialog).toBeNull();
});

test("성적이 비슷한 학생은 PDF가 있고 고칠 수 있을 때 한 명만 고르면 추천한다", () => {
  const render = (readOnly: boolean, pdfLinkedCount: number, selected: number[]) => {
    prepareBoard(readOnly);
    const { workspace, students } = useWorkspace.getState();
    const scored = students.map((s) => ({ ...s, baseScore: 50000 + s.id }));
    useWorkspace.setState({
      workspace: { ...workspace!, pdfLinkedCount },
      students: scored,
      studentsById: new Map(scored.map((s) => [s.id, s])),
    });
    useBoardUi.setState({ selected });
    return renderToStaticMarkup(createElement(TooltipProvider, null, createElement(BoardScreen)));
  };
  const label = 'aria-label="성적이 비슷한 학생"';
  expect(render(false, 2, [1])).toContain(label);
  expect(render(false, 2, [1, 2])).not.toContain(label);
  expect(render(false, 0, [1])).not.toContain(label);
  expect(render(true, 2, [1])).not.toContain(label);
});
