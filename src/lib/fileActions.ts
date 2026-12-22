/** 작업 파일(.mix) 새로 만들기·열기·저장·닫기 동작. */
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { toast } from "sonner";
import {
  api,
  type CreatedFile,
  type SaveResult,
  type WorkspaceInfo,
  errorCode,
  errorMessage,
  type XlsxSource,
} from "@/lib/api";
import { fileNameOf } from "@/lib/path";
import { confirmUpgrade } from "@/store/upgradePrompt";
import { useWorkspace, type WorkspaceTransition } from "@/store/workspace";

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
  workspace: Pick<WorkspaceInfo, "path" | "sessionId"> | null = null,
): Promise<CreatedFile | null> {
  const path = await save({
    title: "새 반편성 파일 만들기",
    defaultPath: workspace?.path ?? defaultFileName(source.grade),
    filters: MIX_FILTER,
  });
  if (!path) return null;
  let result: CreatedFile;
  try {
    result = await api.createWorkFile(workspace?.sessionId ?? null, path, source);
  } catch (e) {
    toast.error("파일을 만들지 못했습니다.", { description: errorMessage(e) });
    await syncAfterSave();
    return null;
  }
  if (result.status === "saved") {
    toast.warning("파일을 만들었지만 열지 못했습니다. 다시 열어 주세요.", {
      description: `${result.path}\n${result.warning}`,
    });
    await syncAfterSave();
  }
  return result;
}

export async function finishCreate({ workspace, report }: Extract<CreatedFile, { status: "opened" }>): Promise<void> {
  if (await syncAfterSave({ sessionId: workspace.sessionId, promptReading: report.romanNameCount > 0 })) {
    toast.success(`${workspace.fileName} 파일을 만들었습니다.`);
  } else {
    toast.warning("파일을 만들었지만 화면을 갱신하지 못했습니다. 다시 열어 주세요.", {
      description: workspace.path,
    });
  }
}

// 교체 실패 시에도 원본을 다시 열면서 세션이 바뀔 수 있다.
async function syncAfterSave(transition?: WorkspaceTransition): Promise<boolean> {
  try {
    await useWorkspace.getState().refresh(transition);
    return true;
  } catch {
    // 교체 여부를 모르는 생성 실패 경로에서는 이전 세션을 화면에 남기지 않는다.
    if (!transition) {
      await api.closeWorkFile().catch(() => undefined);
      await useWorkspace.getState().setWorkspace(null);
    }
    return false;
  }
}

export async function openWorkFilePath(path: string, upgrade = false): Promise<boolean> {
  let res;
  try {
    res = await api.openWorkFile(path, upgrade);
  } catch (e) {
    if (!upgrade && errorCode(e) === "needs_upgrade") {
      const sessionId = useWorkspace.getState().workspace?.sessionId;
      const ok = await confirmUpgrade(path);
      // 묻는 사이에 다른 파일이 열렸으면 그 파일을 닫지 않는다.
      if (!ok || useWorkspace.getState().workspace?.sessionId !== sessionId) return false;
      return openWorkFilePath(path, true);
    }
    toast.error("파일을 열지 못했습니다.", { description: errorMessage(e) });
    // 열기에 실패하면 지금 파일은 그대로 열려 있다. 화면을 Rust 상태와 맞춘다.
    await useWorkspace
      .getState()
      .refresh()
      .catch(() => undefined);
    return false;
  }
  try {
    await useWorkspace.getState().setWorkspace(res.workspace);
  } catch (e) {
    toast.error("파일을 열었지만 화면을 갱신하지 못했습니다. 다시 열어 주세요.", { description: errorMessage(e) });
    return false;
  }
  for (const w of res.warnings) toast.warning(w, { duration: 10000 });
  return true;
}

/**
 * 비밀번호로 잠금을 푼다. 비밀번호가 틀리면 그대로 던져 잠금 화면에 표시한다.
 * 푼 뒤 화면을 읽지 못하면 파일과 잠금 화면이 닫히므로 알림으로 이유를 남긴다.
 */
export async function unlockWorkFile(sessionId: number, password: string): Promise<void> {
  const workspace = await api.unlockWorkFile(sessionId, password);
  try {
    await useWorkspace.getState().setWorkspace(workspace);
  } catch (e) {
    toast.error("잠금을 풀었지만 내용을 읽지 못해 파일을 닫았습니다.", { description: errorMessage(e) });
  }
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
    if (!ok || useWorkspace.getState().workspace?.sessionId !== current.sessionId) return false;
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
  if (!ws) return;
  const path = await save({
    title: "다른 이름으로 저장",
    defaultPath: ws.fileName.replace(/\.mix$/i, "_사본.mix"),
    filters: MIX_FILTER,
  });
  if (!path) return;
  let result: SaveResult;
  try {
    result = await api.saveWorkFileAs(ws.sessionId, path);
  } catch (e) {
    toast.error("저장하지 못했습니다.", { description: errorMessage(e) });
    return;
  }
  if (result.status === "saved") {
    toast.warning("사본을 저장했지만 열지 못했습니다. 원본에서 계속 작업합니다.", {
      description: `${result.path}\n${result.warning}`,
    });
    return;
  }
  if (await syncAfterSave({ sessionId: result.workspace.sessionId, continueFrom: ws.sessionId })) {
    toast.success("다른 이름으로 저장했습니다.", {
      description: `${result.workspace.fileName}\n이제 이 파일에서 작업합니다.`,
    });
  } else {
    toast.warning("사본을 저장했지만 화면을 갱신하지 못했습니다. 다시 열어 주세요.", {
      description: result.workspace.path,
    });
  }
}

export async function saveWorkFileCopyWithDialog(): Promise<void> {
  const ws = useWorkspace.getState().workspace;
  if (!ws) return;
  const stamp = new Date()
    .toISOString()
    .slice(0, 16)
    .replace(/[-:T]/g, "")
    .replace(/^(\d{8})/, "$1-");
  const path = await save({
    title: "사본 저장(백업)",
    defaultPath: ws.fileName.replace(/\.mix$/i, `_백업_${stamp}.mix`),
    filters: MIX_FILTER,
  });
  if (!path) return;
  try {
    const saved = await api.saveWorkFileCopy(ws.sessionId, path);
    toast.success("사본을 저장했습니다.", {
      description: `${fileNameOf(saved)}\n지금 파일에서 계속 작업합니다.`,
    });
  } catch (e) {
    toast.error("사본을 저장하지 못했습니다.", { description: errorMessage(e) });
  }
}

export async function closeWorkFile(): Promise<void> {
  await api.closeWorkFile();
  await useWorkspace.getState().setWorkspace(null);
}
