import type { Gap, Student } from "@/lib/api";

export type ClassSlot =
  { kind: "student"; number: number; student: Student } | { kind: "gap"; number: number; gap: Gap };

export interface MatrixRow {
  /** 번호(성적순 보기에서는 반 안의 순서) */
  number: number;
  /** 이 번호 줄의 칸 수(보통 1) */
  units: number;
}

/**
 * 반별 칸을 번호로 묶고, 같은 번호의 행 높이를 칸이 가장 많은 반에 맞춘다.
 * 전출 예정 학생(50번부터)과 나머지 학생 사이에, 어느 반도 쓰지 않는 번호 줄은 만들지 않는다.
 */
export function buildBoardMatrix(classCount: number, students: readonly Student[], gaps: readonly Gap[]) {
  const classes = Array.from({ length: classCount }, (_, i) => ({
    cls: i + 1,
    slotsByNumber: new Map<number, ClassSlot[]>(),
  }));
  const unitsByNumber = new Map<number, number>();
  let lastNumber = 0;
  let lastStaying = 0;

  const put = (cls: number, slot: ClassSlot) => {
    const byNumber = classes[cls - 1]?.slotsByNumber;
    if (!byNumber) return;
    const slots = byNumber.get(slot.number) ?? [];
    slots.push(slot);
    byNumber.set(slot.number, slots);
    unitsByNumber.set(slot.number, Math.max(unitsByNumber.get(slot.number) ?? 0, slots.length));
    lastNumber = Math.max(lastNumber, slot.number);
    if (slot.kind === "gap" || !slot.student.transferOut) lastStaying = Math.max(lastStaying, slot.number);
  };

  // 같은 반·번호를 공유하면 학생을 빈 번호보다 먼저 표시한다.
  for (const student of students) put(student.curClass, { kind: "student", number: student.curNumber, student });
  for (const gap of gaps) put(gap.class, { kind: "gap", number: gap.number, gap });

  const rows: MatrixRow[] = Array.from({ length: lastNumber }, (_, i) => ({
    number: i + 1,
    units: unitsByNumber.get(i + 1) ?? 1,
  })).filter((r) => r.number <= lastStaying || unitsByNumber.has(r.number));
  return { classes, rows };
}

/**
 * 반마다 기준성적이 높은 학생부터 세운다. 보기만 바꾸며 번호는 그대로다.
 * 성적이 없는 학생은 뒤에 번호순으로, 전출 예정 학생은 성적과 상관없이 맨 뒤에 둔다. 빈 번호는 넣지 않는다.
 */
export function buildScoreMatrix(classCount: number, students: readonly Student[]) {
  const classes = Array.from({ length: classCount }, (_, i) => {
    const members = students
      .filter((s) => s.curClass === i + 1)
      .sort(
        (a, b) =>
          Number(a.transferOut) - Number(b.transferOut) ||
          (b.baseScore ?? -Infinity) - (a.baseScore ?? -Infinity) ||
          a.curNumber - b.curNumber,
      );
    return {
      cls: i + 1,
      slotsByNumber: new Map<number, ClassSlot[]>(
        members.map((student, j) => [j + 1, [{ kind: "student", number: j + 1, student }]]),
      ),
    };
  });
  const longest = Math.max(0, ...classes.map((c) => c.slotsByNumber.size));
  const rows: MatrixRow[] = Array.from({ length: longest }, (_, i) => ({ number: i + 1, units: 1 }));
  return { classes, rows };
}
