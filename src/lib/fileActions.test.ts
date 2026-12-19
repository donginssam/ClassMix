import { beforeEach, expect, test, vi } from "vitest";
import { createWorkFileWithDialog, finishCreate } from "./fileActions";

const { save, create, refresh, setWorkspace, toast } = vi.hoisted(() => ({
  save: vi.fn(),
  create: vi.fn(),
  refresh: vi.fn(),
  setWorkspace: vi.fn(),
  toast: { success: vi.fn(), warning: vi.fn(), error: vi.fn() },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ save }));
vi.mock("sonner", () => ({ toast }));
vi.mock("@/lib/api", () => ({ api: { createWorkFile: create }, errorMessage: String }));
vi.mock("@/features/board/uiStore", () => ({ useBoardUi: {} }));
vi.mock("@/store/workspace", () => ({ useWorkspace: { getState: () => ({ refresh, setWorkspace }) } }));

const source = { path: "두 학년.xlsx", sha256: "해시", grade: "3학년" };
const opened = { status: "opened", workspace: { path: "새.mix", fileName: "새.mix" }, report: {} } as never;

beforeEach(() => {
  vi.clearAllMocks();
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
  expect(setWorkspace).toHaveBeenCalledWith(null);
  expect(toast.warning).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
  expect(toast.success).not.toHaveBeenCalled();
});

test("고른 학년으로 파일을 만들고, 결과를 확인하기 전에는 화면을 바꾸지 않는다", async () => {
  create.mockResolvedValueOnce(opened);
  expect(await createWorkFileWithDialog(source)).toBe(opened);
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: expect.stringMatching(/^\d{4}_3학년_/) }));
  expect(create).toHaveBeenCalledWith("새.mix", source);
  expect(refresh).not.toHaveBeenCalled();
  await finishCreate(opened);
  expect(refresh).toHaveBeenCalledOnce();
  expect(toast.success).toHaveBeenCalledOnce();
});

test("저장 위치를 고르지 않으면 파일을 만들지 않는다", async () => {
  save.mockResolvedValueOnce(null);
  expect(await createWorkFileWithDialog(source)).toBeNull();
  expect(create).not.toHaveBeenCalled();
});
