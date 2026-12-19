/** 작업 파일(.mix) 새로 만들기·열기·저장·닫기 동작. */
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { toast } from "sonner";
import { api, type CreatedFile, errorMessage, type XlsxSource } from "@/lib/api";
import { fileNameOf } from "@/lib/path";
import { useBoardUi } from "@/features/board/uiStore";
import { useWorkspace } from "@/store/workspace";

const MIX_FILTER = [{ name: "ClassMix 작업 파일", extensions: ["mix"] }];

function defaultFileName(grade = "") {
  const now = new Date();
  const year = now.getFullYear() + (now.getMonth() >= 2 ? 1 : 0);
  // 파일 이름에 쓸 수 없는 글자는 뺀다(학년 값은 XLSX에서 온다).
  const part = grade.replace(/[^\p{L}\p{N}]/gu, "");
  return `${year}_${part ? `${part}_` : ""}반편성.mix`;
}

/**
 * 저장 위치를 고르고 XLSX의 한 학년으로 작업 파일을 만든다. 취소했거나 실패하면 null.
 * `opened`이면 가져오기 결과를 보여 준 뒤 `finishCreate`로 화면을 바꾼다.
 */
export async function createWorkFileWithDialog(
  source: XlsxSource,
  defaultPath: string | null = null,
): Promise<CreatedFile | null> {
  const path = await save({
    title: "새 반편성 파일 만들기",
    defaultPath: defaultPath ?? defaultFileName(source.grade),
    filters: MIX_FILTER,
  });
  if (!path) return null;
  let result: CreatedFile;
  try {
    result = await api.createWorkFile(path, source);
  } catch (e) {
    toast.error("파일을 만들지 못했습니다.", { description: errorMessage(e) });
    await syncAfterCreate();
    return null;
  }
  if (result.status === "saved") {
    toast.warning("파일을 만들었지만 열지 못했습니다. 다시 열어 주세요.", {
      description: `${result.path}\n${result.warning}`,
    });
    await syncAfterCreate();
  }
  return result;
}

export async function finishCreate({ workspace }: Extract<CreatedFile, { status: "opened" }>): Promise<void> {
  if (await syncAfterCreate()) {
    toast.success(`${workspace.fileName} 파일을 만들었습니다.`);
  } else {
    toast.warning("파일을 만들었지만 화면을 갱신하지 못했습니다. 다시 열어 주세요.", {
      description: workspace.path,
    });
  }
}

// 교체 실패 시에도 원본을 다시 열면서 세션이 바뀔 수 있다.
async function syncAfterCreate(): Promise<boolean> {
  try {
    await useWorkspace.getState().refresh();
    return true;
  } catch {
    // 이전 보드에서 새 파일을 편집하지 않도록 한다.
    await useWorkspace.getState().setWorkspace(null);
    return false;
  }
}

export async function openWorkFilePath(path: string): Promise<boolean> {
  try {
    const res = await api.openWorkFile(path);
    await useWorkspace.getState().setWorkspace(res.workspace);
    for (const w of res.warnings) toast.warning(w, { duration: 10000 });
    return true;
  } catch (e) {
    toast.error("파일을 열지 못했습니다.", { description: errorMessage(e) });
    // 열기에 실패하면 지금 파일은 그대로 열려 있다. 화면을 Rust 상태와 맞춘다.
    await useWorkspace
      .getState()
      .refresh()
      .catch(() => undefined);
    return false;
  }
}

/**
 * 보드에 남은 선택·강조·대화상자를 지운다. 학생 id는 파일마다 1부터 매겨지므로,
 * 남겨 두면 다음 파일에서 같은 id의 다른 학생이 선택된 것처럼 보인다.
 */
function resetBoardUi() {
  const ui = useBoardUi.getState();
  ui.closeDialog();
  ui.clearSelection();
  ui.setHighlight([]);
}

function samePath(a: string, b: string) {
  const norm = (p: string) => p.replace(/\\/g, "/").replace(/^\/\/\?\//, "");
  // Windows 경로는 대소문자를 구분하지 않는다.
  return /^[a-z]:/i.test(a) ? norm(a).toLowerCase() === norm(b).toLowerCase() : norm(a) === norm(b);
}

/**
 * 탐색기 더블클릭·끌어다 놓기·두 번째 실행으로 들어온 열기 요청.
 * 다른 파일이 열려 있으면 닫고 열지 먼저 묻는다(변경 내용은 이미 자동 저장되어 있음).
 */
export async function openRequestedFile(path: string, opts: { confirm?: boolean } = {}): Promise<boolean> {
  const { confirm = true } = opts;
  const current = useWorkspace.getState().workspace;
  if (current && samePath(current.path, path)) {
    toast.info(`${current.fileName} 파일이 이미 열려 있습니다.`);
    return false;
  }
  if (current) {
    const ok =
      !confirm ||
      (await ask(
        `지금 열린 ${current.fileName} 파일을 닫고 ${fileNameOf(path)} 파일을 열까요?\n지금 파일의 변경 내용은 이미 저장되어 있습니다.`,
        { title: "다른 파일 열기", kind: "info", okLabel: "닫고 열기", cancelLabel: "취소" },
      ).catch(() => false));
    if (!ok) return false;
    resetBoardUi();
  }
  return openWorkFilePath(path);
}

export async function openWorkFileWithDialog(): Promise<boolean> {
  const path = await open({ title: "반편성 파일 열기", multiple: false, directory: false, filters: MIX_FILTER });
  if (!path) return false;
  // 직접 고른 파일이므로 다시 묻지 않는다(지금 파일은 자동 저장되어 있음).
  return openRequestedFile(path, { confirm: false });
}

export async function saveWorkFileAsWithDialog(): Promise<void> {
  const ws = useWorkspace.getState().workspace;
  const path = await save({
    title: "다른 이름으로 저장",
    defaultPath: ws ? ws.fileName.replace(/\.mix$/i, "_사본.mix") : defaultFileName(),
    filters: MIX_FILTER,
  });
  if (!path) return;
  try {
    const next = await api.saveWorkFileAs(path);
    await useWorkspace.getState().setWorkspace(next);
    toast.success("다른 이름으로 저장했습니다.", {
      description: `${fileNameOf(next.path)}\n이제 이 파일에서 작업합니다.`,
    });
  } catch (e) {
    toast.error("저장하지 못했습니다.", { description: errorMessage(e) });
  }
}

export async function saveWorkFileCopyWithDialog(): Promise<void> {
  const ws = useWorkspace.getState().workspace;
  const stamp = new Date()
    .toISOString()
    .slice(0, 16)
    .replace(/[-:T]/g, "")
    .replace(/^(\d{8})/, "$1-");
  const path = await save({
    title: "사본 저장(백업)",
    defaultPath: ws ? ws.fileName.replace(/\.mix$/i, `_백업_${stamp}.mix`) : defaultFileName(),
    filters: MIX_FILTER,
  });
  if (!path) return;
  try {
    const saved = await api.saveWorkFileCopy(path);
    toast.success("사본을 저장했습니다.", {
      description: `${fileNameOf(saved)}\n지금 파일에서 계속 작업합니다.`,
    });
  } catch (e) {
    toast.error("사본을 저장하지 못했습니다.", { description: errorMessage(e) });
  }
}

export async function closeWorkFile(): Promise<void> {
  try {
    await api.closeWorkFile();
  } finally {
    resetBoardUi();
    await useWorkspace.getState().setWorkspace(null);
  }
}
