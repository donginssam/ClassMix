import { DndContext, DragOverlay } from "@dnd-kit/core";
import { numberingOf } from "@/domain/changes";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/store/workspace";
import { ClassColumn, columnMinWidth, NumberAxis } from "./ClassColumn";
import { useBoardUi } from "./uiStore";
import { useBoardDrag } from "./useBoardDrag";
import type { BoardMetrics } from "./useBoardMetrics";

export function BoardGrid({ metrics }: { metrics: BoardMetrics }) {
  const {
    students,
    gaps,
    classStates,
    classCount,
    stats,
    classes,
    rows,
    byScore,
    devScale,
    nameOf,
    studentIssues,
    ruleKinds,
    vByClass,
  } = metrics;
  const workspace = useWorkspace((s) => s.workspace)!;
  const prefs = useBoardUi((s) => s.prefs);
  const readOnly = workspace.readOnly;
  const hasPdf = workspace.pdfLinkedCount > 0;
  const byId = useWorkspace((s) => s.studentsById);
  const colMinWidth = columnMinWidth(prefs, hasPdf, byScore);

  const hasSelection = useBoardUi((s) => s.highlight.size > 0 || s.selected.some((id) => byId.has(id)));
  // 추천이 나오는 동안에는 선택 막대가 두 줄(좁은 창에서는 세 줄)이다.
  const suggesting = useBoardUi((s) => {
    const students = s.selected.flatMap((id) => byId.get(id) ?? []);
    return !readOnly && hasPdf && students.length === 1 && !students[0].transferOut;
  });
  const { dragId, context } = useBoardDrag(workspace.sessionId, metrics);
  const dragStudent = dragId != null ? byId.get(dragId) : null;

  return (
    <DndContext {...context}>
      {/* 테두리는 스크롤 영역 자체에 둔다. 여백은 바깥 div가 맡아서, 스크롤된 칸이 테두리 밖으로 비치지 않는다. */}
      <div
        className={cn(
          "flex min-h-0 flex-1 flex-col px-3 pb-2",
          // 아래쪽 선택 막대가 마지막 줄을 가리지 않게
          hasSelection && (suggesting ? "pb-30 max-xl:pb-36" : "pb-20"),
        )}
      >
        <main data-tour="board" className="glass-strong min-h-0 flex-1 overflow-auto rounded-2xl select-none">
          <div className="flex w-max min-w-full">
            <NumberAxis rows={rows} pdf={hasPdf} byScore={byScore} />
            {classes.map((c) => (
              <ClassColumn
                key={c.cls}
                cls={c.cls}
                classCount={classCount}
                rows={rows}
                byScore={byScore}
                slotsByNumber={c.slotsByNumber}
                stats={stats.classes[c.cls - 1]}
                overallMean={stats.overallMean}
                devScale={devScale}
                minWidth={colMinWidth}
                numbering={numberingOf({ students, gaps, classStates, classCount }, c.cls)}
                violations={vByClass.get(c.cls) ?? []}
                studentIssues={studentIssues}
                ruleKinds={ruleKinds}
                showPdf={hasPdf}
                readOnly={readOnly}
                nameOf={nameOf}
              />
            ))}
          </div>
        </main>
      </div>
      <DragOverlay dropAnimation={null}>
        {dragStudent && (
          <div className="rounded-md border bg-background px-3 py-1.5 text-sm font-medium shadow-lg">
            {dragStudent.curClass}반 {dragStudent.nameNorm}
            <span className="ml-2 text-xs font-normal text-muted-foreground">반 위: 이동 · 학생 위: 바꾸기</span>
          </div>
        )}
      </DragOverlay>
    </DndContext>
  );
}
