import { useMemo } from "react";
import { AlertTriangle, ArrowLeftRight, ChevronDown, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { suggestSwaps } from "@/domain/recommend";
import { newViolationClasses } from "@/domain/separation";
import type { Student } from "@/lib/api";
import { formatScore, formatScoreDelta } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/store/workspace";
import { scrollToStudent, useBoardUi } from "./uiStore";
import { actions } from "./actions";
import type { BoardMetrics } from "./useBoardMetrics";

export function BoardSelection({ metrics }: { metrics: BoardMetrics }) {
  const workspace = useWorkspace((s) => s.workspace)!;
  const selected = useBoardUi((s) => s.selected);
  const clearSelection = useBoardUi((s) => s.clearSelection);
  const setHighlight = useBoardUi((s) => s.setHighlight);
  const highlight = useBoardUi((s) => s.highlight);
  const readOnly = workspace.readOnly;
  const classCount = workspace.classCount ?? 0;
  const byId = useWorkspace((s) => s.studentsById);
  const selStudents = selected.map((id) => byId.get(id)).filter((s) => s != null);
  const canSwap = selStudents.length === 2 && selStudents[0].curClass !== selStudents[1].curClass;
  if (!selStudents.length && !highlight.size) return null;
  const suggest = !readOnly && workspace.pdfLinkedCount > 0 && selStudents.length === 1 && !selStudents[0].transferOut;
  return (
    <div
      className={cn(
        "glass-strong fixed bottom-10 left-1/2 z-30 w-max max-w-[calc(100vw-2rem)] -translate-x-1/2 py-1.5 pr-1.5 pl-5 text-sm",
        suggest ? "rounded-3xl" : "rounded-full",
      )}
    >
      <div className="flex flex-wrap items-center gap-2">
        {selStudents.length > 0 ? (
          <>
            <span className="font-medium">
              선택: {selStudents.map((s) => `${s.curClass}반 ${s.nameNorm}`).join(", ")}
            </span>
            {!readOnly && canSwap && (
              <Button
                size="sm"
                onClick={() => {
                  clearSelection();
                  void actions.swap(selStudents[0].id, selStudents[1].id);
                }}
              >
                <ArrowLeftRight data-icon="inline-start" />두 학생 바꾸기
              </Button>
            )}
            {!readOnly && selStudents.length === 1 && (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button size="sm" variant="outline">
                    다른 반으로 이동
                    <ChevronDown data-icon="inline-end" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent>
                  {Array.from({ length: classCount }, (_, i) => i + 1).map((c) => (
                    <DropdownMenuItem
                      key={c}
                      disabled={c === selStudents[0].curClass}
                      onSelect={() => {
                        clearSelection();
                        void actions.move(selStudents[0].id, c);
                      }}
                    >
                      {c}반{c === selStudents[0].origClass && " (원래 반)"}
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            )}
            {!readOnly && selStudents.length === 1 && (
              <Button
                size="sm"
                variant="outline"
                onClick={() => {
                  clearSelection();
                  void actions.setTransferOut(selStudents[0].id, !selStudents[0].transferOut);
                }}
              >
                {selStudents[0].transferOut ? "전출 예정 취소" : "전출 예정"}
              </Button>
            )}
            {selStudents.length === 2 && !canSwap && (
              <span className="text-muted-foreground">같은 반 학생끼리는 바꿀 수 없습니다.</span>
            )}
            {selStudents.length === 1 && (
              <span className="text-muted-foreground">다른 반 학생을 하나 더 고르면 바꿀 수 있습니다.</span>
            )}
          </>
        ) : (
          <span className="text-muted-foreground">강조 표시 {highlight.size}명</span>
        )}
        <Button
          variant="ghost"
          size="sm"
          className="ml-auto"
          onClick={() => {
            clearSelection();
            setHighlight([]);
          }}
        >
          <X data-icon="inline-start" />
          해제 (Esc)
        </Button>
      </div>
      {suggest && <SwapSuggestions student={selStudents[0]} metrics={metrics} />}
    </div>
  );
}

/** 다른 반에서 성별이 같고 기준성적이 가까운 학생. 누르면 바꿀 상대로 고른다. */
function SwapSuggestions({ student, metrics }: { student: Student; metrics: BoardMetrics }) {
  const { students, studentRules, classOf } = metrics;
  const toggleSelect = useBoardUi((s) => s.toggleSelect);
  const showScore = useBoardUi((s) => s.prefs.showScore);
  const suggestions = useMemo(
    () =>
      suggestSwaps(student, students).map((x) => ({
        ...x,
        violates:
          newViolationClasses(
            studentRules,
            classOf,
            new Map([
              [student.id, x.student.curClass],
              [x.student.id, student.curClass],
            ]),
          ).size > 0,
      })),
    [student, students, studentRules, classOf],
  );
  if (!suggestions.length)
    return (
      <p className="pt-1 pb-1 text-xs text-muted-foreground">
        {student.baseScore == null
          ? "기준성적이 없는 학생이라 비슷한 학생을 추천할 수 없습니다."
          : "다른 반에 기준성적이 있는 학생이 없습니다."}
      </p>
    );
  return (
    <div
      className="flex flex-wrap items-center gap-1.5 pt-1.5 pr-3.5 pb-1"
      role="group"
      aria-label="성적이 비슷한 학생"
    >
      <span className="text-xs text-muted-foreground">성적이 비슷한 학생</span>
      {suggestions.map(({ student: s, diff, otherGender, violates }) => (
        <Tooltip key={s.id}>
          <TooltipTrigger asChild>
            <Button
              size="sm"
              variant="outline"
              className="h-7 gap-1.5 rounded-full px-2.5 text-xs tabular-nums"
              onClick={() => {
                toggleSelect(s.id);
                scrollToStudent(s.id);
              }}
            >
              {s.curClass}반 {s.nameNorm}
              {showScore && (
                <span className="font-normal">
                  {formatScore(s.baseScore)} <span className="text-muted-foreground">({formatScoreDelta(diff)})</span>
                </span>
              )}
              {violates && <AlertTriangle className="size-3 text-destructive" aria-label="바꾸면 분리 규칙 위반" />}
            </Button>
          </TooltipTrigger>
          <TooltipContent className="px-3.5 py-2.5">
            <div className="grid min-w-44 gap-2">
              <div className="text-sm font-semibold">
                {s.curClass}반 {s.curNumber}번 {s.nameNorm}
              </div>
              {showScore && (
                <dl className="grid grid-cols-[1fr_auto] gap-y-1 tabular-nums">
                  <dt className="text-background/70">기준성적</dt>
                  <dd className="pl-6 text-right font-medium">{formatScore(s.baseScore)}</dd>
                  <dt className="text-background/70">고른 학생</dt>
                  <dd className="text-right">{formatScore(student.baseScore)}</dd>
                  <dt className="border-t border-background/20 pt-1 text-background/70">점수 차</dt>
                  <dd className="border-t border-background/20 pt-1 text-right font-medium">
                    {formatScoreDelta(diff)}
                  </dd>
                </dl>
              )}
              {otherGender && student.gender && s.gender && <p>같은 성별 학생이 모자라 다른 성별에서 골랐습니다.</p>}
              {violates && (
                <p className="flex items-center gap-1.5 font-medium">
                  <AlertTriangle className="size-3.5 shrink-0" />
                  바꾸면 분리 규칙 위반이 생깁니다.
                </p>
              )}
            </div>
          </TooltipContent>
        </Tooltip>
      ))}
    </div>
  );
}
