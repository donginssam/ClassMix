import { useMemo } from "react";
import { ArrowDownUp, BarChart3, ChevronDown, Download, History, Redo2, ShieldAlert, Undo2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { hasRomanLetters } from "@/domain/normalize";
import { cleanReading } from "@/domain/numbering";
import { IS_MAC, shortcut } from "@/lib/platform";
import { useTwinCandidates } from "@/features/constraints/TwinReviewDialog";
import { BoardSearch } from "./BoardSearch";
import { useBoardShortcuts } from "./useBoardShortcuts";
import {
  closeWorkFile,
  openWorkFileWithDialog,
  saveWorkFileAsWithDialog,
  saveWorkFileCopyWithDialog,
} from "@/lib/fileActions";
import { cn } from "@/lib/utils";
import { dragRegion, TitleBar } from "@/app/TitleBar";
import { useWorkspace } from "@/store/workspace";
import { actions } from "./actions";
import { useBoardUi } from "./uiStore";

export function BoardToolbar({ violationCount }: { violationCount: number }) {
  const workspace = useWorkspace((s) => s.workspace)!;
  const students = useWorkspace((s) => s.students);
  const canUndo = useWorkspace((s) => s.canUndo);
  const canRedo = useWorkspace((s) => s.canRedo);
  const undo = useWorkspace((s) => s.undo);
  const redo = useWorkspace((s) => s.redo);
  const setHistoryOpen = useWorkspace((s) => s.setHistoryOpen);
  const prefs = useBoardUi((s) => s.prefs);
  const setPrefs = useBoardUi((s) => s.setPrefs);
  const openDialog = useBoardUi((s) => s.openDialog);
  const readOnly = workspace.readOnly;
  const classCount = workspace.classCount ?? 0;
  const hasPdf = workspace.pdfLinkedCount > 0;
  const noReading = useMemo(
    () => students.filter((s) => hasRomanLetters(s.name) && !cleanReading(s.sortName)).length,
    [students],
  );

  const searchRef = useBoardShortcuts(readOnly);
  return (
    <TitleBar className="z-20 gap-1.5">
      <div {...dragRegion} className="mr-2 min-w-0 flex-1">
        <div {...dragRegion} className="flex items-center gap-2">
          <h1 {...dragRegion} className="truncate text-sm leading-5 font-semibold">
            {workspace.fileName}
          </h1>
          {readOnly && <Badge variant="secondary">읽기 전용</Badge>}
        </div>
        <p {...dragRegion} className="truncate text-xs leading-4 text-muted-foreground">
          {workspace.targetGrade} · {classCount}개 반 · 학생 {workspace.studentCount}명
          {hasPdf ? ` · 기준성적 ${workspace.pdfLinkedCount}명` : " · 성적 없이 조정"}
        </p>
      </div>

      <GlassGroup>
        <ToolButton label={`되돌리기 (${shortcut("Z")})`} disabled={!canUndo || readOnly} onClick={() => void undo()}>
          <Undo2 />
        </ToolButton>
        <ToolButton
          label={`다시 실행 (${IS_MAC ? "⌘⇧Z" : "Ctrl+Y"})`}
          disabled={!canRedo || readOnly}
          onClick={() => void redo()}
        >
          <Redo2 />
        </ToolButton>
      </GlassGroup>

      <BoardSearch searchRef={searchRef} />

      <GlassGroup>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button data-tour="number" variant="ghost" size="sm" className="rounded-full" disabled={readOnly}>
              <ArrowDownUp data-icon="inline-start" />
              번호
              <ChevronDown data-icon="inline-end" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="min-w-56">
            <DropdownMenuItem
              onSelect={() => void actions.renumber(Array.from({ length: classCount }, (_, i) => i + 1))}
            >
              전체 반 가나다순 재정렬
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => openDialog({ kind: "reading", studentIds: "all" })}>
              로마자 성명 한글 표기 입력…
              {noReading > 0 && (
                <Badge variant="outline" className="ml-auto h-4 px-1 text-[10px]">
                  {noReading}
                </Badge>
              )}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onSelect={() => openDialog({ kind: "reset" })}>
              나이스 기본 편성으로 되돌리기…
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>

        <Button
          data-tour="separation"
          variant="ghost"
          size="sm"
          className="rounded-full"
          onClick={() => openDialog({ kind: "separation" })}
        >
          <ShieldAlert data-icon="inline-start" />
          분리 학생
          {violationCount > 0 && (
            <Badge variant="destructive" className="ml-1 h-4 px-1 text-[10px]">
              {violationCount}
            </Badge>
          )}
        </Button>

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="sm" className="rounded-full">
              보기
              <ChevronDown data-icon="inline-end" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="min-w-48">
            {hasPdf && (
              <>
                <DropdownMenuLabel>순서</DropdownMenuLabel>
                <DropdownMenuRadioGroup
                  value={prefs.orderBy}
                  onValueChange={(v) => setPrefs({ orderBy: v === "score" ? "score" : "number" })}
                >
                  <DropdownMenuRadioItem value="number">번호순</DropdownMenuRadioItem>
                  <DropdownMenuRadioItem value="score">기준성적순</DropdownMenuRadioItem>
                </DropdownMenuRadioGroup>
                <DropdownMenuSeparator />
              </>
            )}
            <DropdownMenuLabel>표시</DropdownMenuLabel>
            <DropdownMenuCheckboxItem checked={prefs.showPrev} onCheckedChange={(v) => setPrefs({ showPrev: !!v })}>
              이전 반
            </DropdownMenuCheckboxItem>
            <DropdownMenuCheckboxItem checked={prefs.showMemo} onCheckedChange={(v) => setPrefs({ showMemo: !!v })}>
              메모
            </DropdownMenuCheckboxItem>
            {hasPdf && (
              <>
                <DropdownMenuCheckboxItem
                  checked={prefs.showGender}
                  onCheckedChange={(v) => setPrefs({ showGender: !!v })}
                >
                  성별
                </DropdownMenuCheckboxItem>
                <DropdownMenuCheckboxItem
                  checked={prefs.showBirth}
                  onCheckedChange={(v) => setPrefs({ showBirth: !!v })}
                >
                  생년월일
                </DropdownMenuCheckboxItem>
                <DropdownMenuCheckboxItem
                  checked={prefs.showScore}
                  onCheckedChange={(v) => setPrefs({ showScore: !!v })}
                >
                  기준성적
                </DropdownMenuCheckboxItem>
              </>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      </GlassGroup>

      <GlassGroup>
        <ToolButton label="통계" active={prefs.statsOpen} onClick={() => setPrefs({ statsOpen: !prefs.statsOpen })}>
          <BarChart3 />
        </ToolButton>
        <ToolButton label="변경 이력" active={prefs.historyOpen} onClick={() => setHistoryOpen(!prefs.historyOpen)}>
          <History />
        </ToolButton>
      </GlassGroup>

      <FileMenu />

      <Button
        data-tour="export"
        size="sm"
        className="h-8 rounded-full pr-3.5! pl-3! shadow-sm"
        onClick={() => openDialog({ kind: "export" })}
      >
        <Download data-icon="inline-start" />
        내보내기
      </Button>
    </TitleBar>
  );
}

function FileMenu() {
  const workspace = useWorkspace((s) => s.workspace)!;
  const openDialog = useBoardUi((s) => s.openDialog);
  const readOnly = workspace.readOnly;
  const hasPdf = workspace.pdfLinkedCount > 0;
  const twinCount = useTwinCandidates().length;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button data-tour="file" variant="ghost" size="sm" className="glass h-8 rounded-full pr-2.5! pl-3.5!">
          파일
          <ChevronDown data-icon="inline-end" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-max min-w-48 whitespace-nowrap">
        <DropdownMenuItem disabled={readOnly} onSelect={() => openDialog({ kind: "pdf" })}>
          {workspace.pdfFileName ? "PDF 다시 가져오기…" : "기준성적 PDF 가져오기…"}
        </DropdownMenuItem>
        {hasPdf && (
          <DropdownMenuItem disabled={readOnly} onSelect={() => openDialog({ kind: "twins" })}>
            쌍둥이 후보 검토…
            {twinCount > 0 && (
              <Badge variant="outline" className="ml-auto h-4 px-1 text-[10px]">
                {twinCount}
              </Badge>
            )}
          </DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => void openWorkFileWithDialog()}>
          다른 파일 열기…
          <DropdownMenuShortcut>{shortcut("O")}</DropdownMenuShortcut>
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={saveWorkFileAsWithDialog}>
          다른 이름으로 저장…
          <DropdownMenuShortcut>{shortcut("S", { shift: true })}</DropdownMenuShortcut>
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={saveWorkFileCopyWithDialog}>사본 저장(백업)…</DropdownMenuItem>
        {workspace.encrypted ? (
          <>
            <DropdownMenuItem disabled={readOnly} onSelect={() => openDialog({ kind: "encryption", mode: "change" })}>
              암호 변경…
            </DropdownMenuItem>
            <DropdownMenuItem disabled={readOnly} onSelect={() => openDialog({ kind: "encryption", mode: "disable" })}>
              암호 해제…
            </DropdownMenuItem>
          </>
        ) : (
          <DropdownMenuItem disabled={readOnly} onSelect={() => openDialog({ kind: "encryption", mode: "enable" })}>
            암호 설정…
          </DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => openDialog({ kind: "help" })}>
          도움말…
          <DropdownMenuShortcut>F1</DropdownMenuShortcut>
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => openDialog({ kind: "tour" })}>화면 따라가기</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => openDialog({ kind: "settings" })}>설정 및 정보…</DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={closeWorkFile}>닫기</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** 유리 캡슐: 관련 도구 단추를 한 덩어리로 묶는다. */
function GlassGroup({ children }: { children: React.ReactNode }) {
  return <div className="glass flex h-8 items-center gap-0.5 rounded-full px-0.5">{children}</div>;
}

function ToolButton({
  label,
  onClick,
  disabled,
  active,
  children,
}: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  active?: boolean;
  children: React.ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className={cn("size-7 rounded-full", active && "bg-accent text-accent-foreground hover:bg-accent")}
          disabled={disabled}
          onClick={onClick}
          aria-label={label}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
