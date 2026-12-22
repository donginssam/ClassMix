import { expect, it } from "vitest";
import type { Student } from "@/lib/api";
import { suggestSwaps } from "./recommend";
import { student } from "./testBoard";

const s = (
  name: string,
  curClass: number,
  curNumber: number,
  baseScore: number | null,
  gender: Student["gender"] = "여",
) => student({ name, curClass, curNumber, baseScore, gender });
const names = (me: Student, others: Student[]) => suggestSwaps(me, [me, ...others]).map((x) => x.student.nameNorm);

it("suggests at most five students from other classes, closest first, even from one class", () => {
  const me = s("나", 1, 1, 50000);
  const others = [
    s("같은반", 1, 2, 50000),
    s("육", 4, 1, 50600),
    s("일", 2, 1, 50100),
    s("이", 2, 2, 49800),
    s("삼", 2, 3, 50300),
    s("사", 3, 1, 49600),
    s("오", 3, 2, 50500),
  ];
  expect(names(me, others)).toEqual(["일", "이", "삼", "사", "오"]);
  expect(suggestSwaps(me, others)[1].diff).toBe(-200);
});

it("breaks ties by class and number", () => {
  const me = s("나", 2, 1, 50000);
  expect(names(me, [s("다", 3, 1, 50100), s("나중", 1, 9, 49900), s("먼저", 1, 3, 50100)])).toEqual([
    "먼저",
    "나중",
    "다",
  ]);
});

it("ignores students without a score", () => {
  const me = s("나", 1, 1, 0);
  const none = s("없음", 2, 1, null);
  expect(names(me, [none, s("있음", 3, 1, 10)])).toEqual(["있음"]);
  expect(names(none, [me])).toEqual([]);
});

it("fills up with other genders only when the same gender runs short", () => {
  const me = s("나", 1, 1, 50000);
  const others = [s("남", 2, 1, 50000, "남"), s("모름", 2, 2, 50010, null), s("먼여", 3, 1, 59000)];
  expect(suggestSwaps(me, others).map((x) => [x.student.nameNorm, x.otherGender])).toEqual([
    ["먼여", false],
    ["남", true],
    ["모름", true],
  ]);
  const girls = [1, 2, 3, 4, 5].map((n) => s(`여${n}`, 4, n, 60000 + n));
  expect(names(me, [...others.slice(0, 2), ...girls])).toEqual(["여1", "여2", "여3", "여4", "여5"]);
});

it("uses only the score when the selected student's gender is unknown", () => {
  const me = s("나", 1, 1, 50000, null);
  expect(names(me, [s("멂", 2, 1, 52000, null), s("가까움", 2, 2, 50100, "남")])).toEqual(["가까움", "멂"]);
});

it("never suggests a student who is transferring out", () => {
  const me = s("나", 1, 1, 50000);
  const leaving = { ...s("전출", 2, 50, 50000), transferOut: true };
  expect(names(me, [leaving, s("남음", 2, 1, 58000)])).toEqual(["남음"]);
});
