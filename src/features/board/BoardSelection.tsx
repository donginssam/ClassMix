import { ArrowLeftRight, ChevronDown, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useWorkspace } from "@/store/workspace";
import { useBoardUi } from "./uiStore";
import { actions } from "./actions";

export function BoardSelection() {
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
  return (
    <div className="glass-strong fixed bottom-10 left-1/2 z-30 flex max-w-[calc(100vw-2rem)] -translate-x-1/2 flex-wrap items-center gap-2 rounded-full py-1.5 pr-1.5 pl-5 text-sm">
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
  );
}
