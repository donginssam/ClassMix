import { expect, test, vi } from "vitest";
import { api } from "./api";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const sessionId = 73;
const commands: Record<string, () => Promise<unknown>> = {
  create_work_file: () =>
    api.createWorkFile(sessionId, "새.mix", { path: "명단.xlsx", grade: "2학년", sha256: "해시" }),
  save_work_file_as: () => api.saveWorkFileAs(sessionId, "새.mix"),
  save_work_file_copy: () => api.saveWorkFileCopy(sessionId, "사본.mix"),
  apply_pdf_mapping: () => api.applyPdfMapping(sessionId, "성적.pdf", "해시", [], []),
  apply_change: () =>
    api.applyChange(sessionId, {
      action: "move",
      label: "이동",
      students: [],
      gaps: [],
      numbering: [],
      readings: [],
      transfers: [],
    }),
  undo_change: () => api.undoChange(sessionId),
  redo_change: () => api.redoChange(sessionId),
  set_memo: () => api.setMemo(sessionId, 1, "메모"),
  create_rule: () => api.createRule(sessionId, { kind: "group", reason: null, members: [] }),
  update_rule: () => api.updateRule(sessionId, 1, false, null),
  delete_rule: () => api.deleteRule(sessionId, 1),
  resolve_twin_candidates: () => api.resolveTwinCandidates(sessionId, [[1, 2]], []),
  export_xlsx: () => api.exportXlsx(sessionId, "결과.xlsx", null),
  unlock_work_file: () => api.unlockWorkFile(sessionId, "암호"),
  enable_encryption: () => api.enableEncryption(sessionId, "암호"),
  disable_encryption: () => api.disableEncryption(sessionId, "암호"),
  change_password: () => api.changePassword(sessionId, "암호", "새 암호"),
};

for (const [command, run] of Object.entries(commands)) {
  test(`${command} 요청이 시작한 작업 파일의 세션을 전달한다`, async () => {
    invoke.mockClear();
    await run();
    expect(invoke).toHaveBeenCalledWith(command, expect.objectContaining({ sessionId }));
  });
}

test("병합 변환 동의는 해당 검사 요청에만 전달하고 내보내기에 재사용하지 않는다", async () => {
  invoke.mockClear();
  const file = { path: "이전.mix", password: null };
  await api.checkMergeFile(sessionId, file, true);
  await api.exportXlsx(sessionId, "결과.xlsx", file);
  const expected = { path: "이전.mix", password: null };
  expect(invoke.mock.calls).toEqual([
    ["check_merge_file", { sessionId, file: expected, upgrade: true }],
    ["export_xlsx", { sessionId, path: "결과.xlsx", merge: expected }],
  ]);
});
