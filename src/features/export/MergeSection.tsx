import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FilePlus2, FileText, Loader2, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { api, errorCode, errorMessage, type GradeCount, type MergeFile } from "@/lib/api";
import { gradeLabel } from "@/lib/format";
import { fileNameOf } from "@/lib/path";
import { confirmUpgrade } from "@/store/upgradePrompt";

export interface Merge {
  file: MergeFile;
  grades: GradeCount[];
}

const countText = (grades: GradeCount[]) => grades.map((g) => `${gradeLabel(g.grade)} ${g.students}명`).join(", ");

/** 원본 XLSX에 다른 학년이 있을 때: 그 학년의 작업 파일을 불러와 한 XLSX로 합친다. */
export function MergeSection({
  sessionId,
  targetGrade,
  otherGrades,
  merge,
  onChange,
  disabled,
  onBusyChange,
}: {
  sessionId: number;
  targetGrade: string;
  otherGrades: GradeCount[];
  merge: Merge | null;
  onChange: (merge: Merge | null) => void;
  disabled: boolean;
  onBusyChange: (busy: boolean) => void;
}) {
  /** 암호가 걸려 있어 비밀번호를 기다리는 파일 */
  const [lockedPath, setLockedPath] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);

  const check = async (file: MergeFile) => {
    onBusyChange(true);
    setError(null);
    try {
      const grades = await api.checkMergeFile(sessionId, file);
      onChange({ file, grades });
      setLockedPath(null);
      setPassword("");
    } catch (e) {
      const code = errorCode(e);
      if (code === "locked") setLockedPath(file.path);
      else if (code === "needs_upgrade") {
        setLockedPath(null);
        if (await confirmUpgrade(file.path)) await check({ ...file, upgrade: true });
      } else {
        if (code !== "wrong_password") setLockedPath(null);
        setError(errorMessage(e));
      }
    } finally {
      onBusyChange(false);
    }
  };

  const pick = async () => {
    const path = await open({
      title: "함께 내보낼 다른 학년 작업 파일 선택",
      multiple: false,
      directory: false,
      filters: [{ name: "ClassMix 작업 파일", extensions: ["mix"] }],
    });
    if (!path) return;
    setPassword("");
    await check({ path, password: null, upgrade: false });
  };

  return (
    <section className="grid gap-2.5 rounded-lg border bg-muted/40 p-3 text-sm" aria-labelledby="merge-title">
      <div className="flex items-start gap-3">
        <div className="grid min-w-0 flex-1 gap-0.5">
          <h3 id="merge-title" className="font-semibold">
            다른 학년과 합치기 (선택)
          </h3>
          <p className="text-muted-foreground">
            {merge
              ? `${[gradeLabel(targetGrade), ...merge.grades.map((g) => gradeLabel(g.grade))].join("과 ")}을 한 XLSX로 저장합니다.`
              : `원본에 ${countText(otherGrades)}이 더 있습니다. 합치지 않으면 ${gradeLabel(targetGrade)}만 저장합니다.`}
          </p>
        </div>
        {!merge && (
          <Button variant="outline" size="sm" onClick={() => void pick()} disabled={disabled}>
            {disabled ? (
              <Loader2 className="animate-spin" data-icon="inline-start" />
            ) : (
              <FilePlus2 data-icon="inline-start" />
            )}
            작업 파일 선택
          </Button>
        )}
      </div>

      {merge && (
        <>
          <div className="flex items-center gap-2 rounded-md border bg-background px-3 py-2">
            <FileText className="size-4 shrink-0 text-muted-foreground" />
            <span className="min-w-0 flex-1 truncate" title={merge.file.path}>
              {fileNameOf(merge.file.path)}
            </span>
            <span className="shrink-0 text-muted-foreground tabular-nums">{countText(merge.grades)}</span>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label="합치기 취소"
              onClick={() => onChange(null)}
              disabled={disabled}
            >
              <X />
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            위 경고 목록은 지금 열린 파일만 확인한 것입니다. 이 파일의 분리 규칙 등 경고는 파일을 따로 열어 확인하세요.
          </p>
        </>
      )}

      {!merge && lockedPath && (
        <form
          className="flex flex-col gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            if (password && !disabled) void check({ path: lockedPath, password, upgrade: false });
          }}
        >
          <Label htmlFor="merge-password">{fileNameOf(lockedPath)} 비밀번호</Label>
          <div className="flex gap-2">
            <Input
              id="merge-password"
              type="password"
              autoFocus
              autoComplete="off"
              value={password}
              aria-invalid={error != null}
              onChange={(e) => setPassword(e.target.value)}
            />
            <Button type="submit" disabled={!password || disabled}>
              확인
            </Button>
          </div>
        </form>
      )}
      {error && <p className="text-destructive">{error}</p>}
    </section>
  );
}
