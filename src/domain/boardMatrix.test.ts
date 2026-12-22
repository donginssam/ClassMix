import { expect, it } from "vitest";
import { buildBoardMatrix, buildScoreMatrix } from "./boardMatrix";
import { gap, student } from "./testBoard";

it("uses the most crowded class for each row and puts students before gaps", () => {
  const first = student({ name: "김가람", curClass: 1, curNumber: 1 });
  const second = student({ name: "김나래", curClass: 2, curNumber: 1 });
  const conflict = gap({ class: 1, number: 1 });
  const last = gap({ class: 2, number: 3 });
  const { rows, classes } = buildBoardMatrix(2, [first, second], [conflict, last]);

  expect(rows).toEqual([
    { number: 1, units: 2 },
    { number: 2, units: 1 },
    { number: 3, units: 1 },
  ]);
  expect(classes[0].slotsByNumber.get(1)).toEqual([
    { kind: "student", number: 1, student: first },
    { kind: "gap", number: 1, gap: conflict },
  ]);
  expect(classes[1].slotsByNumber.get(3)).toEqual([{ kind: "gap", number: 3, gap: last }]);
});

it("returns no rows for an empty board", () => {
  const { rows, classes } = buildBoardMatrix(3, [], []);
  expect(rows).toEqual([]);
  expect(classes.map((c) => [c.cls, c.slotsByNumber.size])).toEqual([
    [1, 0],
    [2, 0],
    [3, 0],
  ]);
});

it("skips slots outside the class count when sizing rows", () => {
  const inside = student({ name: "김가람", curClass: 1, curNumber: 2 });
  const outside = student({ name: "김나래", curClass: 3, curNumber: 5 });
  const outsideGap = gap({ class: 0, number: 4 });
  const { rows, classes } = buildBoardMatrix(2, [inside, outside], [outsideGap]);

  expect(rows).toEqual([
    { number: 1, units: 1 },
    { number: 2, units: 1 },
  ]);
  expect(classes).toHaveLength(2);
  expect(classes[0].slotsByNumber.get(2)).toEqual([{ kind: "student", number: 2, student: inside }]);
});

it("orders each class by score and keeps students without a score last", () => {
  const s = (name: string, curClass: number, curNumber: number, baseScore: number | null) =>
    student({ name, curClass, curNumber, baseScore });
  const { rows, classes } = buildScoreMatrix(2, [
    s("없음2", 1, 5, null),
    s("낮음", 1, 1, 100),
    s("없음1", 1, 2, null),
    s("동점2", 1, 4, 900),
    s("동점1", 1, 3, 900),
    s("혼자", 2, 7, 500),
  ]);
  const names = (i: number) =>
    [...classes[i].slotsByNumber].map(([n, [slot]]) => [n, slot.kind === "student" && slot.student.nameNorm]);

  expect(rows.map((r) => r.number)).toEqual([1, 2, 3, 4, 5]);
  expect(names(0)).toEqual([
    [1, "동점1"],
    [2, "동점2"],
    [3, "낮음"],
    [4, "없음1"],
    [5, "없음2"],
  ]);
  expect(names(1)).toEqual([[1, "혼자"]]);
});

it("skips the unused numbers before transferring students", () => {
  const { rows } = buildBoardMatrix(
    2,
    [
      student({ name: "가", curClass: 1, curNumber: 1 }),
      student({ name: "나", curClass: 1, curNumber: 3 }),
      student({ name: "다", curClass: 2, curNumber: 51, transferOut: true }),
    ],
    [],
  );
  expect(rows.map((r) => r.number)).toEqual([1, 2, 3, 51]);
});

it("puts transferring students after everyone else in score order", () => {
  const s = (name: string, curNumber: number, baseScore: number | null, transferOut = false) =>
    student({ name, curClass: 1, curNumber, baseScore, transferOut });
  const { classes } = buildScoreMatrix(1, [
    s("전출낮음", 50, 100, true),
    s("전출높음", 51, 900, true),
    s("없음", 1, null),
    s("보통", 2, 500),
  ]);
  const names = [...classes[0].slotsByNumber.values()].map(([x]) => x.kind === "student" && x.student.nameNorm);
  expect(names).toEqual(["보통", "없음", "전출높음", "전출낮음"]);
});
