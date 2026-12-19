/** 화면 따라가기: 설명 카드를 강조한 자리 옆에 놓는 계산. */
export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** 강조한 자리와 카드 사이, 카드와 창 가장자리 사이 간격 */
const GAP = 14;
const MARGIN = 12;

const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(v, max));

/** 아래, 위 순으로 자리가 있으면 그곳에, 없으면(편성표처럼 큰 대상) 대상 한가운데에. 늘 창 안에 둔다. */
export function placeCard(
  target: Box | null,
  card: { width: number; height: number },
  view: { width: number; height: number },
): { left: number; top: number } {
  const t = target ?? { left: 0, top: 0, ...view };
  const below = t.top + t.height + GAP;
  const above = t.top - GAP - card.height;
  let top = t.top + (t.height - card.height) / 2;
  if (target && below + card.height + MARGIN <= view.height) top = below;
  else if (target && above >= MARGIN) top = above;
  return {
    left: clamp(t.left + (t.width - card.width) / 2, MARGIN, Math.max(MARGIN, view.width - card.width - MARGIN)),
    top: clamp(top, MARGIN, Math.max(MARGIN, view.height - card.height - MARGIN)),
  };
}
