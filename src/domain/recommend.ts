import type { Student } from "@/lib/api";

export const MAX_SUGGESTIONS = 5;

export interface SwapSuggestion {
  student: Student;
  /** 추천 학생 − 고른 학생의 기준성적(100배 정수) */
  diff: number;
  /** 고른 학생과 성별이 다르거나 어느 한쪽의 성별을 모름 */
  otherGender: boolean;
}

/**
 * 바꿀 만한 학생: 다른 반 학생 중 성별이 같고 기준성적이 가까운 순서로 최대 5명. 한 반에서 여러 명이 나올 수 있다.
 * 성별이 같은 학생이 모자라면 나머지를 다른 학생으로 채운다. 기준성적이 없는 학생과 전출 예정 학생은 고르지 않는다.
 */
export function suggestSwaps(selected: Student, students: readonly Student[]): SwapSuggestion[] {
  const { baseScore, curClass, gender } = selected;
  if (baseScore == null) return [];
  return students
    .flatMap((student) =>
      student.curClass === curClass || student.baseScore == null || student.transferOut
        ? []
        : [{ student, diff: student.baseScore - baseScore, otherGender: gender == null || student.gender !== gender }],
    )
    .sort(
      (a, b) =>
        Number(a.otherGender) - Number(b.otherGender) ||
        Math.abs(a.diff) - Math.abs(b.diff) ||
        a.student.curClass - b.student.curClass ||
        a.student.curNumber - b.student.curNumber,
    )
    .slice(0, MAX_SUGGESTIONS);
}
