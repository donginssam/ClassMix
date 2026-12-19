import { describe, expect, it } from "vitest";
import { placeCard } from "./tourPlacement";

const view = { width: 1280, height: 820 };
const card = { width: 340, height: 200 };

describe("placeCard", () => {
  it("위쪽 단추는 바로 아래 가운데에 놓는다", () => {
    expect(placeCard({ left: 880, top: 12, width: 80, height: 28 }, card, view)).toEqual({ left: 750, top: 54 });
  });

  it("오른쪽 끝 단추에서도 창 밖으로 나가지 않는다", () => {
    expect(placeCard({ left: 1176, top: 10, width: 92, height: 32 }, card, view).left).toBe(1280 - 340 - 12);
  });

  it("아래에 자리가 없으면 위에 놓는다", () => {
    expect(placeCard({ left: 400, top: 700, width: 100, height: 40 }, card, view).top).toBe(700 - 14 - 200);
  });

  it("위아래 모두 자리가 없으면 대상 한가운데에 놓는다", () => {
    expect(placeCard({ left: 12, top: 130, width: 1256, height: 650 }, card, view)).toEqual({ left: 470, top: 355 });
  });

  it("대상이 없으면 창 한가운데에 놓는다", () => {
    expect(placeCard(null, card, view)).toEqual({ left: 470, top: 310 });
  });

  it("창이 카드보다 작아도 왼쪽 위는 보인다", () => {
    expect(placeCard(null, card, { width: 300, height: 150 })).toEqual({ left: 12, top: 12 });
  });
});
