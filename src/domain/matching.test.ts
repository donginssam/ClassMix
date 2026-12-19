import { describe, expect, it } from "vitest";
import { matchPdfRows, rowsOfGrade, type MatchStudent } from "./matching";
import type { PdfRow } from "./pdfTable";

const row = (p: Partial<PdfRow>): PdfRow => ({
  page: 1,
  grade: "2학년",
  class: 1,
  number: 1,
  name: "가",
  birthRaw: "",
  birthDate: null,
  gender: "남",
  scoreRaw: "500.00",
  baseScore: 50000,
  prevGrade: "1학년",
  prevClass: 1,
  prevNumber: 1,
  note: null,
  ...p,
});

const student = (p: Partial<MatchStudent>): MatchStudent => ({
  id: 1,
  studentNo: "1",
  name: "가",
  prevClass: 1,
  prevNumber: 1,
  origClass: 1,
  origNumber: 1,
  ...p,
});

describe("rowsOfGrade", () => {
  it("keeps only the rows of the work file's grade", () => {
    const rows = [row({ grade: "2학년" }), row({ grade: "3 학년" }), row({ grade: "3학년" })];
    expect(rowsOfGrade(rows, "3학년")).toEqual({ rows: rows.slice(1), excluded: 1 });
    expect(rowsOfGrade(rows, "1학년")).toEqual({ rows: [], excluded: 3 });
    // 학년을 알 수 없으면 거르지 않는다.
    expect(rowsOfGrade(rows, null)).toEqual({ rows, excluded: 0 });
    expect(rowsOfGrade(rows, "")).toEqual({ rows, excluded: 0 });
  });

  it("prevents linking a namesake of another grade", () => {
    const students = [student({ origNumber: 5, prevNumber: 9 })];
    const rows = [row({ grade: "3학년", number: 7, prevNumber: 7 })];
    expect(matchPdfRows(rows, students).matches).toHaveLength(1);
    expect(matchPdfRows(rowsOfGrade(rows, "2학년").rows, students).matches).toEqual([]);
  });
});

describe("matchPdfRows", () => {
  it("requires the name to agree with the seat", () => {
    const res = matchPdfRows([row({ name: "나" })], [student({ name: "가" })]);
    expect(res.matches).toEqual([]);
    expect(res.unmatchedRows).toEqual([0]);
  });

  it("never uses a duplicated previous seat", () => {
    const rows = [row({ class: 9, number: 9, name: "가", prevClass: 4, prevNumber: 6 })];
    const students = [
      student({ id: 1, name: "가", prevClass: 4, prevNumber: 6, origClass: 1, origNumber: 1 }),
      student({ id: 2, name: "나", prevClass: 4, prevNumber: 6, origClass: 1, origNumber: 2 }),
    ];
    const res = matchPdfRows(rows, students);
    expect(res.matches).toEqual([{ rowIndex: 0, studentId: 1, method: "name", confidence: "review" }]);
  });

  it("leaves same-name students for manual linking", () => {
    const rows = [row({ class: 9, number: 1, name: "바쿠", prevClass: null, prevNumber: null })];
    const students = [
      student({ id: 1, name: "바쿠", origClass: 1, origNumber: 1 }),
      student({ id: 2, name: "바쿠", origClass: 2, origNumber: 2 }),
    ];
    const res = matchPdfRows(rows, students);
    expect(res.matches).toEqual([]);
    expect(res.unmatchedStudents).toEqual([1, 2]);
  });
});
