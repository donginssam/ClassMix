import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { api, type WorkspaceInfo } from "@/lib/api";
import { useWorkspace } from "./workspace";

const workspace = { sessionId: 1 } as WorkspaceInfo;
const { mutate } = useWorkspace.getState();

beforeEach(() => {
  useWorkspace.setState({ workspace });
  vi.spyOn(toast, "error").mockReturnValue(1);
  vi.spyOn(toast, "warning").mockReturnValue(2);
});

afterEach(() => {
  useWorkspace.setState({ workspace: null });
  vi.restoreAllMocks();
});

it("저장 뒤 조회만 실패하면 저장 성공을 유지하고 경고한다", async () => {
  vi.spyOn(api, "getWorkspaceSnapshot").mockRejectedValue(new Error("조회 실패"));
  expect(await mutate(async () => {}, "저장 실패")).toEqual({ value: undefined, refreshed: false });
  expect(toast.error).not.toHaveBeenCalled();
  expect(toast.warning).toHaveBeenCalledOnce();
});

it("저장이 거절되어도 최신 상태를 읽고 성공 처리를 막는다", async () => {
  const read = vi.spyOn(api, "getWorkspaceSnapshot").mockResolvedValue({ workspace, board: null, rosterVersion: null });
  expect(await mutate(() => Promise.reject(new Error("거절")), "저장 실패")).toBeUndefined();
  expect(read).toHaveBeenCalledOnce();
  expect(toast.error).toHaveBeenCalledOnce();
  expect(toast.warning).not.toHaveBeenCalled();
});

it("저장 도중 파일을 바꾸면 이전 세션의 결과를 버린다", async () => {
  const read = vi.spyOn(api, "getWorkspaceSnapshot");
  const pending = mutate(async () => 42, "저장 실패");
  useWorkspace.setState({ workspace: { ...workspace, sessionId: 2 } });
  expect(await pending).toBeUndefined();
  expect(read).not.toHaveBeenCalled();
});
