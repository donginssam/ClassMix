import { create } from "zustand";

interface UpgradePrompt {
  open: boolean;
  /** 확인할 파일. 닫히는 동안에도 문구가 남도록 지우지 않는다. */
  path: string;
  answer: (ok: boolean) => void;
}

/** 이전 형식 파일을 바꿀지 묻는 창(`UpgradeDialog`)의 상태 */
export const useUpgradePrompt = create<UpgradePrompt>(() => ({ open: false, path: "", answer: () => undefined }));

/** 이전 형식 파일을 새 형식으로 바꾸기 전에 묻는다. 거절하면 파일은 그대로다. */
export function confirmUpgrade(path: string): Promise<boolean> {
  // 다른 파일을 묻는 중이면 그 질문은 취소로 끝낸다.
  useUpgradePrompt.getState().answer(false);
  return new Promise((resolve) => {
    useUpgradePrompt.setState({
      open: true,
      path,
      answer: (ok) => {
        useUpgradePrompt.setState({ open: false, answer: () => undefined });
        resolve(ok);
      },
    });
  });
}
