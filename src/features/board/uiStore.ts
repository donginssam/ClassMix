/** 보드 화면 상태(선택·대화상자·하이라이트·표시 옵션). 학생 데이터는 이 스토어에 저장하지 않는다. */
import { create } from "zustand";
import type { HelpTopic } from "@/features/help/HelpDialog";

export type BoardDialog =
  | { kind: "number"; studentId: number }
  | { kind: "gapName"; gapId: number }
  | { kind: "memo"; studentId: number }
  | { kind: "reading"; studentIds: number[] | "all" }
  | { kind: "separation"; tab?: string; preselect?: number[]; preselectTab?: string }
  | { kind: "twins" }
  | { kind: "export" }
  | { kind: "reset" }
  | { kind: "pdf" }
  | { kind: "settings" }
  | { kind: "help"; topic?: HelpTopic }
  | { kind: "tour" }
  | { kind: "encryption"; mode: EncryptionMode };

/** 암호 대화상자 종류. 열 때 정해 두어, 처리 뒤 파일 상태가 바뀌어도 내용이 다른 대화상자로 바뀌지 않게 한다. */
export type EncryptionMode = "enable" | "disable" | "change";

export interface ViewPrefs {
  showGender: boolean;
  showBirth: boolean;
  showScore: boolean;
  showPrev: boolean;
  showMemo: boolean;
  /** 편성표를 세우는 순서. 성적순은 PDF를 가져온 파일에서만 쓴다. */
  orderBy: "number" | "score";
  statsOpen: boolean;
  historyOpen: boolean;
}

const PREFS_KEY = "classmix.viewPrefs";
const DEFAULT_PREFS: ViewPrefs = {
  showGender: true,
  showBirth: false,
  showScore: true,
  showPrev: true,
  showMemo: true,
  orderBy: "number",
  statsOpen: false,
  historyOpen: false,
};

function loadPrefs(): ViewPrefs {
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (raw) return { ...DEFAULT_PREFS, ...(JSON.parse(raw) as Partial<ViewPrefs>) };
  } catch {
    // 저장소를 못 쓰면 기본값
  }
  return DEFAULT_PREFS;
}

interface BoardUi {
  switchSession: (keepSelection: boolean) => void;
  /** 선택한 학생(최대 2명) */
  selected: number[];
  toggleSelect: (id: number) => void;
  clearSelection: () => void;
  dialog: BoardDialog | null;
  openDialog: (d: BoardDialog) => void;
  closeDialog: () => void;
  /** 검색·이력에서 강조할 학생 */
  highlight: Set<number>;
  setHighlight: (ids: Iterable<number>) => void;
  /** 드래그 중 위반이 새로 생길 반 */
  previewViolation: Set<number>;
  setPreviewViolation: (s: Set<number>) => void;
  prefs: ViewPrefs;
  setPrefs: (p: Partial<ViewPrefs>) => void;
}

export const useBoardUi = create<BoardUi>((set, get) => ({
  // 파일마다 학생 ID가 겹친다. 같은 작업을 이어갈 때만 선택과 강조를 유지한다.
  switchSession: (keepSelection) =>
    set({
      dialog: null,
      previewViolation: new Set<number>(),
      ...(keepSelection ? {} : { selected: [], highlight: new Set<number>() }),
    }),
  selected: [],
  toggleSelect: (id) => {
    const cur = get().selected;
    if (cur.includes(id)) set({ selected: cur.filter((x) => x !== id) });
    else set({ selected: [...cur, id].slice(-2) });
  },
  clearSelection: () => set({ selected: [] }),
  dialog: null,
  openDialog: (d) => set({ dialog: d }),
  closeDialog: () => set({ dialog: null }),
  highlight: new Set(),
  setHighlight: (ids) => set({ highlight: new Set(ids) }),
  previewViolation: new Set(),
  setPreviewViolation: (s) => set({ previewViolation: s }),
  prefs: loadPrefs(),
  setPrefs: (p) => {
    const prefs = { ...get().prefs, ...p };
    set({ prefs });
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch {
      // 무시
    }
  },
}));

/** 학생 카드로 스크롤하고 잠깐 강조한다. */
export function scrollToStudent(id: number) {
  const el = document.querySelector(`[data-student-id="${id}"]`);
  el?.scrollIntoView({ behavior: "smooth", block: "center", inline: "nearest" });
}
