import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ChevronRight, FileSpreadsheet, Loader2, Settings } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { dragRegion, TitleBar } from "@/app/TitleBar";
import { Button } from "@/components/ui/button";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { api, errorMessage, type CreatedFile, type GradeOption, type XlsxPreview } from "@/lib/api";
import { createWorkFileWithDialog, finishCreate } from "@/lib/fileActions";
import { gradeLabel } from "@/lib/format";
import { fileNameOf } from "@/lib/path";
import { useDevSamples } from "@/lib/useDevSamples";
import { useFileDrop } from "@/lib/useFileDrop";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/store/workspace";
import { ImportReportDialog } from "./ImportReportDialog";

type Opened = Extract<CreatedFile, { status: "opened" }>;

/**
 * 새 반편성 만들기: XLSX 선택 → 진급학년 선택(여러 학년일 때만) → 저장 위치 선택 → 파일 생성.
 * 예전 버전에서 만든, 학생이 없는 작업 파일을 열었을 때도 이 화면에서 새로 만든다.
 */
export function CreateScreen({ onClose }: { onClose: () => void }) {
  const workspace = useWorkspace((s) => s.workspace);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** 여러 학년이 든 XLSX: 학년을 고르는 중 */
  const [choice, setChoice] = useState<{ path: string; preview: XlsxPreview } | null>(null);
  const [created, setCreated] = useState<Opened | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const samples = useDevSamples();

  const create = async (path: string, preview: XlsxPreview, grade: GradeOption) => {
    if (grade.error) {
      setError(grade.error);
      return;
    }
    const res = await createWorkFileWithDialog(
      { path, sha256: preview.sha256, grade: grade.grade },
      workspace?.path ?? null,
    );
    if (res?.status === "opened") setCreated(res);
    else if (res) onClose();
  };

  const run = async (operation: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await operation();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const load = (path: string) =>
    run(async () => {
      setChoice(null);
      const preview = await api.previewXlsx(path);
      // 한 학년뿐이면 묻지 않고 이어 간다.
      if (preview.grades.length === 1) await create(path, preview, preview.grades[0]);
      else setChoice({ path, preview });
    });

  const pick = async () => {
    const path = await open({
      title: "나이스 진급반편성 XLSX 선택",
      multiple: false,
      filters: [{ name: "엑셀 파일", extensions: ["xlsx"] }],
    });
    if (path) await load(path);
  };

  const hovering = useFileDrop("xlsx", load, !busy && !created);

  return (
    <div className="flex min-h-full flex-col bg-board">
      <TitleBar className="justify-between">
        <div {...dragRegion}>
          <h1 {...dragRegion} className="text-sm leading-5 font-semibold">
            {workspace?.fileName ?? "새 반편성 만들기"}
          </h1>
          <p {...dragRegion} className="text-xs leading-4 text-muted-foreground">
            ClassMix
          </p>
        </div>
        <div className="flex gap-1.5">
          <Button variant="ghost" size="icon" aria-label="설정 및 정보" onClick={() => setSettingsOpen(true)}>
            <Settings />
          </Button>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {workspace ? "닫기" : "취소"}
          </Button>
        </div>
      </TitleBar>

      <main className="mx-auto flex w-full max-w-2xl flex-1 flex-col justify-center gap-6 p-8">
        <ol className="flex items-center gap-3 text-sm">
          <Step n={1} label="XLSX 선택" active={!choice} />
          <li className="h-px flex-1 bg-border" />
          <Step n={2} label="진급학년 확인" active={choice != null} />
          <li className="h-px flex-1 bg-border" />
          <Step n={3} label="작업 파일 저장" />
        </ol>

        {choice ? (
          <section className="flex flex-col gap-4 rounded-xl border bg-background p-6" aria-labelledby="grade-title">
            <div className="grid gap-1">
              <h2 id="grade-title" className="text-base font-semibold">
                어느 진급학년을 편성할까요?
              </h2>
              <p className="text-sm text-muted-foreground">
                {fileNameOf(choice.path)}에 여러 학년이 있습니다. 작업 파일은 학년마다 하나씩 만듭니다.
              </p>
            </div>
            <div className="grid gap-2">
              {choice.preview.grades.map((g) => (
                <button
                  key={g.grade}
                  type="button"
                  disabled={busy || g.error != null}
                  onClick={() => run(() => create(choice.path, choice.preview, g))}
                  className="flex items-center gap-3 rounded-lg border px-4 py-3 text-left transition-colors hover:border-primary/60 hover:bg-primary/5 disabled:cursor-not-allowed disabled:opacity-60"
                >
                  <span className="grid min-w-0 flex-1 gap-0.5">
                    <span className="font-semibold">{gradeLabel(g.grade)}</span>
                    <span className="text-sm text-muted-foreground tabular-nums">
                      {g.classCount > 0 && `${g.classCount}개 반 · `}학생 {g.students}명
                    </span>
                    {g.error && <span className="text-sm text-destructive">{g.error}</span>}
                  </span>
                  {!g.error && <ChevronRight className="size-4 shrink-0 text-muted-foreground" />}
                </button>
              ))}
            </div>
            <Button variant="link" size="sm" className="self-center" disabled={busy} onClick={pick}>
              다른 XLSX 선택
            </Button>
          </section>
        ) : (
          <button
            type="button"
            onClick={pick}
            disabled={busy}
            className={cn(
              "flex flex-col items-center gap-3 rounded-xl border-2 border-dashed bg-background px-6 py-14 text-center transition-colors hover:border-primary/60 hover:bg-primary/5 disabled:cursor-not-allowed disabled:opacity-60",
              hovering && "border-primary bg-primary/5",
            )}
          >
            {busy ? (
              <Loader2 className="size-10 animate-spin text-muted-foreground" />
            ) : (
              <FileSpreadsheet className="size-10 text-muted-foreground" />
            )}
            <span className="text-base font-semibold">
              {busy ? "처리하는 중…" : "나이스 진급반편성 XLSX를 끌어다 놓거나 눌러서 선택"}
            </span>
            <span className="max-w-md text-sm text-muted-foreground">
              나이스에서 기본 편성(이름순·성적순 등)을 마친 뒤 내려받은 파일입니다. 이 파일의 양식 그대로 최종 업로드
              파일을 만듭니다.
            </span>
          </button>
        )}

        {samples && !choice && (
          <Button
            variant="link"
            size="sm"
            className="self-center"
            disabled={busy}
            onClick={() => void load(samples.xlsx)}
          >
            샘플 XLSX 바로 적용(개발용)
          </Button>
        )}

        {error && (
          <Alert variant="destructive">
            <AlertTitle>가져오지 못했습니다</AlertTitle>
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}
      </main>

      <SettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} />
      <ImportReportDialog
        report={created?.report ?? null}
        onClose={async () => {
          if (!created) return;
          setCreated(null);
          // 로마자 성명 학생이 있으면 보드에서 한글 표기 입력 단계를 띄운다.
          if (created.report.romanNameCount > 0) useWorkspace.getState().setPendingReadingPrompt(true);
          await finishCreate(created);
        }}
      />
    </div>
  );
}

function Step({ n, label, active = false }: { n: number; label: string; active?: boolean }) {
  return (
    <li className={cn("flex items-center gap-2", active ? "font-semibold" : "text-muted-foreground")}>
      <span
        className={cn(
          "flex size-6 items-center justify-center rounded-full text-xs",
          active ? "bg-primary text-primary-foreground" : "border",
        )}
      >
        {n}
      </span>
      {label}
    </li>
  );
}
