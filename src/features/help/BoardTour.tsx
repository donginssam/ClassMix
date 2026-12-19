import { useEffect, useRef, useState, type ReactNode } from "react";
import { Dialog as DialogPrimitive } from "radix-ui";
import { Button } from "@/components/ui/button";
import { useBoardUi } from "@/features/board/uiStore";
import { shortcut } from "@/lib/platform";
import { useWorkspace } from "@/store/workspace";
import { DragExamples } from "./DragExamples";
import { placeCard, type Box } from "./tourPlacement";

/** `target`은 화면 요소에 붙인 `data-tour` 값 */
const STEPS: { target: string; title: string; body: ReactNode }[] = [
  {
    target: "file",
    title: "성적과 성별 가져오기",
    body: "반편성내역 PDF가 있으면 파일 메뉴의 [기준성적 PDF 가져오기]로 성적과 성별을 넣습니다. PDF가 없어도 편성할 수 있습니다.",
  },
  {
    target: "separation",
    title: "떨어뜨릴 학생 정하기",
    body: "같은 반이 되면 안 되는 학생을 묶어 두면, 한 반에 모였을 때 빨간색으로 알려 줍니다. 동명이인은 이미 등록되어 있습니다.",
  },
  {
    target: "board",
    title: "학생 옮기기",
    body: (
      <>
        <p>학생을 끌어서 다른 반에 놓습니다. 놓는 자리에 따라 결과가 다릅니다.</p>
        <DragExamples />
        <p>잘못 옮겼으면 되돌리기({shortcut("Z")})를 누르면 됩니다.</p>
      </>
    ),
  },
  {
    target: "balance",
    title: "반 사이 균형 보기",
    body: "학생을 옮길 때마다 반 사이의 차이가 바로 바뀝니다. 눈금을 넘어 빨간색이 되면 경고입니다.",
  },
  {
    target: "number",
    title: "번호 정리하기",
    body: "학생이 오간 반은 가나다순으로 번호를 다시 매깁니다. 성명이 로마자인 학생은 여기서 한글 표기를 넣으면 가나다 자리에 놓입니다.",
  },
  {
    target: "export",
    title: "나이스에 올릴 파일 만들기",
    body: "편성이 끝나면 내보내기로 XLSX를 저장해 나이스에 올립니다. 작업 내용은 저절로 저장됩니다. 사용법은 F1을 누르면 언제든 볼 수 있습니다.",
  },
];

const SEEN_KEY = "classmix.boardTourSeen";
/** 다른 창(한글 표기 입력 등)이 뜨거나 닫히는 중이 아닌지 보고 시작하기까지 기다리는 시간 */
const AUTO_START_MS = 600;
/** 강조 테두리와 대상 사이 여백 */
const PAD = 5;

function tourSeen() {
  try {
    return localStorage.getItem(SEEN_KEY) === "1";
  } catch {
    return true; // 본 적이 있는지 남길 수 없으면 매번 뜨지 않게 한다.
  }
}

function markTourSeen() {
  try {
    localStorage.setItem(SEEN_KEY, "1");
  } catch {
    // 무시
  }
}

/** 편성표를 처음 열면 주요 단추를 순서대로 짚어 준다. 파일 메뉴나 도움말에서 다시 볼 수 있다. */
export function BoardTour() {
  const dialog = useBoardUi((s) => s.dialog);
  const openDialog = useBoardUi((s) => s.openDialog);
  const closeDialog = useBoardUi((s) => s.closeDialog);
  const readOnly = useWorkspace((s) => s.workspace?.readOnly ?? true);
  const sessionId = useWorkspace((s) => s.workspace?.sessionId);
  const pendingReadingPrompt = useWorkspace((s) => s.pendingReadingPrompt);

  useEffect(() => {
    if (dialog || readOnly || pendingReadingPrompt || tourSeen()) return;
    const timer = window.setTimeout(() => {
      if (useWorkspace.getState().workspace?.sessionId === sessionId && !useBoardUi.getState().dialog)
        openDialog({ kind: "tour" });
    }, AUTO_START_MS);
    return () => window.clearTimeout(timer);
  }, [sessionId, dialog, readOnly, pendingReadingPrompt, openDialog]);

  const close = () => {
    markTourSeen();
    closeDialog();
  };

  return (
    <DialogPrimitive.Root open={dialog?.kind === "tour"} onOpenChange={(o) => !o && close()}>
      <DialogPrimitive.Portal>
        <TourCard onClose={close} />
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

interface Layout {
  target: Box | null;
  card: { left: number; top: number };
}

function TourCard({ onClose }: { onClose: () => void }) {
  const [index, setIndex] = useState(0);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [card, setCard] = useState<HTMLDivElement | null>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const step = STEPS[index];
  const last = index === STEPS.length - 1;

  // 단계가 바뀌거나 창·카드·대상 크기가 바뀌면 자리를 다시 잡는다. (관찰을 시작하면 그리기 전에 한 번 불린다.)
  useEffect(() => {
    if (!card) return;
    const el = document.querySelector(`[data-tour="${step.target}"]`);
    const observer = new ResizeObserver(() => {
      const r = el?.getBoundingClientRect();
      const target = r
        ? { left: r.left - PAD, top: r.top - PAD, width: r.width + PAD * 2, height: r.height + PAD * 2 }
        : null;
      const size = { width: card.offsetWidth, height: card.offsetHeight };
      setLayout({ target, card: placeCard(target, size, { width: window.innerWidth, height: window.innerHeight }) });
    });
    observer.observe(card);
    observer.observe(document.documentElement);
    if (el) observer.observe(el);
    return () => observer.disconnect();
  }, [card, step]);

  const go = (delta: number) => setIndex((i) => Math.max(0, Math.min(i + delta, STEPS.length - 1)));

  return (
    <>
      {/* 대상만 밝게 남기고 나머지를 어둡게 덮는다. */}
      <div
        aria-hidden="true"
        className="pointer-events-none fixed z-50 rounded-xl ring-2 ring-primary"
        style={{ ...(layout?.target ?? { left: 0, top: 0, width: 0, height: 0 }), boxShadow: SPOTLIGHT }}
      />
      <DialogPrimitive.Content
        ref={setCard}
        className="fixed z-50 grid w-[min(22rem,calc(100vw-1.5rem))] gap-3 rounded-xl bg-popover p-4 text-sm leading-relaxed break-keep text-popover-foreground shadow-lg ring-1 ring-foreground/10 outline-none"
        style={{ ...(layout?.card ?? { left: 0, top: 0 }), opacity: layout ? 1 : 0 }}
        aria-describedby="tour-body"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          nextRef.current?.focus();
        }}
        // 바깥을 잘못 눌러 끝나지 않게 한다. 끝내기는 [건너뛰기]나 Esc.
        onInteractOutside={(e) => e.preventDefault()}
        onKeyDown={(e) => {
          if (e.key === "ArrowRight") go(1);
          else if (e.key === "ArrowLeft") go(-1);
        }}
      >
        <div aria-live="polite" className="grid gap-2">
          <DialogPrimitive.Title className="text-base font-semibold">{step.title}</DialogPrimitive.Title>
          <div id="tour-body" className="grid gap-2">
            {step.body}
          </div>
        </div>
        <div className="flex items-center gap-1.5">
          <span className="mr-auto text-xs text-muted-foreground tabular-nums">
            {index + 1} / {STEPS.length}
          </span>
          {!last && (
            <Button variant="ghost" size="sm" onClick={onClose}>
              건너뛰기
            </Button>
          )}
          {index > 0 && (
            <Button variant="outline" size="sm" onClick={() => go(-1)}>
              이전
            </Button>
          )}
          <Button ref={nextRef} size="sm" onClick={() => (last ? onClose() : go(1))}>
            {last ? "시작하기" : "다음"}
          </Button>
        </div>
      </DialogPrimitive.Content>
    </>
  );
}

const SPOTLIGHT = "0 0 0 200vmax rgb(0 0 0 / 0.45)";
