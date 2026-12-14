import { beforeEach, expect, test, vi } from "vitest";
import { createWorkFileWithDialog } from "./fileActions";

const { create, refresh, setWorkspace, toast } = vi.hoisted(() => ({
  create: vi.fn(),
  refresh: vi.fn(),
  setWorkspace: vi.fn(),
  toast: { success: vi.fn(), warning: vi.fn(), error: vi.fn() },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ save: async () => "새.mix" }));
vi.mock("sonner", () => ({ toast }));
vi.mock("@/lib/api", () => ({ api: { createWorkFile: create }, errorMessage: String }));
vi.mock("@/features/board/uiStore", () => ({ useBoardUi: {} }));
vi.mock("@/store/workspace", () => ({ useWorkspace: { getState: () => ({ refresh, setWorkspace }) } }));

beforeEach(() => {
  vi.clearAllMocks();
});

test("교체 실패 시 생성 실패를 알리고 원본 세션을 다시 읽는다", async () => {
  create.mockRejectedValueOnce(new Error("교체 실패"));
  expect(await createWorkFileWithDialog()).toBe(false);
  expect(toast.error).toHaveBeenCalledOnce();
  expect(refresh).toHaveBeenCalledOnce();
});

test("커밋 후 재열기 실패는 생성 완료로 안내한다", async () => {
  create.mockResolvedValueOnce({ status: "saved", path: "새.mix", warning: "재열기 실패" });
  expect(await createWorkFileWithDialog()).toBe(true);
  expect(toast.warning).toHaveBeenCalledWith(expect.stringContaining("열지 못했습니다"), {
    description: "새.mix\n재열기 실패",
  });
  expect(refresh).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
});

test("저장 후 화면 갱신이 실패해도 생성 성공을 유지하고 이전 보드를 비운다", async () => {
  create.mockResolvedValueOnce({ status: "opened", workspace: { path: "새.mix" } });
  refresh.mockRejectedValueOnce(new Error("갱신 실패"));
  expect(await createWorkFileWithDialog()).toBe(true);
  expect(setWorkspace).toHaveBeenCalledWith(null);
  expect(toast.warning).toHaveBeenCalledOnce();
  expect(toast.error).not.toHaveBeenCalled();
  expect(toast.success).not.toHaveBeenCalled();
});
