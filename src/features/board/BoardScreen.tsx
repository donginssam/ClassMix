import { useWorkspace } from "@/store/workspace";
import { PdfImportDialog } from "@/features/import-pdf/PdfImportDialog";
import { SeparationDialog } from "@/features/constraints/SeparationDialog";
import { TwinReviewDialog } from "@/features/constraints/TwinReviewDialog";
import { twinCandidates } from "@/domain/siblings";
import { ExportDialog } from "@/features/export/ExportDialog";
import { SettingsDialog } from "@/features/settings/SettingsDialog";
import { BoardTour } from "@/features/help/BoardTour";
import { HelpDialog } from "@/features/help/HelpDialog";
import { EncryptionDialog } from "@/features/security/EncryptionDialog";
import { BalanceMeters } from "@/features/stats/BalanceMeters";
import { StatsPanel } from "@/features/stats/StatsPanel";
import { BoardDialogs } from "./dialogs";
import { HistoryPanel } from "./HistoryPanel";
import { useBoardUi } from "./uiStore";
import { BoardToolbar } from "./BoardToolbar";
import { BoardGrid } from "./BoardGrid";
import { BoardSelection } from "./BoardSelection";
import { useBoardMetrics } from "./useBoardMetrics";
import { useReadingPrompt } from "./useReadingPrompt";

export function BoardScreen() {
  const metrics = useBoardMetrics();
  const { stats } = metrics;
  const hasPdf = useWorkspace((s) => (s.workspace?.pdfLinkedCount ?? 0) > 0);
  const prefs = useBoardUi((s) => s.prefs);
  useReadingPrompt();
  return (
    <div className="flex h-full flex-col bg-board">
      <BoardToolbar violationCount={metrics.violationCount} />
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col">
          <BalanceMeters stats={stats} showPdf={hasPdf} />
          {prefs.statsOpen && <StatsPanel stats={stats} showPdf={hasPdf} />}

          <BoardSelection metrics={metrics} />
          <BoardGrid metrics={metrics} />

          <footer className="shrink-0 px-5 pt-0.5 pb-2 text-xs text-muted-foreground">
            모든 변경은 파일에 바로 저장됩니다. 학생을 끌어 다른 반 위에 놓으면 이동, 다른 반 학생 위에 놓으면 바꾸기.
            이동·바꾸기한 반은 가나다순으로 번호를 다시 매깁니다.
          </footer>
        </div>
        {prefs.historyOpen && <HistoryPanel />}
      </div>

      <BoardOverlays />
    </div>
  );
}

function BoardOverlays() {
  const dialog = useBoardUi((s) => s.dialog);
  const openDialog = useBoardUi((s) => s.openDialog);
  const closeDialog = useBoardUi((s) => s.closeDialog);
  return (
    <>
      <BoardDialogs />
      <SeparationDialog onOpenTwins={() => openDialog({ kind: "twins" })} />
      <TwinReviewDialog open={dialog?.kind === "twins"} onClose={closeDialog} />
      <ExportDialog />
      <SettingsDialog open={dialog?.kind === "settings"} onOpenChange={(o) => !o && closeDialog()} />
      <HelpDialog
        open={dialog?.kind === "help"}
        topic={dialog?.kind === "help" ? dialog.topic : undefined}
        onOpenChange={(o) => !o && closeDialog()}
        onStartTour={() => openDialog({ kind: "tour" })}
      />
      <BoardTour />
      <EncryptionDialog mode={dialog?.kind === "encryption" ? dialog.mode : null} onClose={closeDialog} />
      <PdfImportDialog
        open={dialog?.kind === "pdf"}
        onOpenChange={(o) => !o && closeDialog()}
        onApplied={() => {
          // PDF 반영 직후 쌍둥이 후보가 있으면 검토 화면을 띄운다.
          const s = useWorkspace.getState();
          if (twinCandidates(s.students, s.rules, s.dismissedTwins).length > 0) openDialog({ kind: "twins" });
        }}
      />
    </>
  );
}
