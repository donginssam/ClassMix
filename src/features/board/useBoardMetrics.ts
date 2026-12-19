import { useCallback, useMemo } from "react";
import { buildBoardMatrix } from "@/domain/boardMatrix";
import {
  allViolations,
  describeViolation,
  rulesByStudent,
  violationsByClass,
  violationsByStudent,
} from "@/domain/separation";
import { roundDiv } from "@/lib/format";
import { overallStats, THRESHOLDS, type OverallStats } from "@/domain/stats";
import { useWorkspace } from "@/store/workspace";

export function deviationScale(stats: OverallStats) {
  // 편차 막대 끝 = 경고 기준(학년 평균의 n%)과 가장 큰 편차 중 큰 쪽(모두 100배 정수, 막대 길이 계산용)
  const om = stats.overallMean;
  if (om == null) return 1;
  const devs = stats.classes.flatMap((c) => (c.mean != null ? [Math.abs(c.mean - om)] : []));
  return Math.max(roundDiv(om * THRESHOLDS.meanDiffPercent, 100), ...devs, 1);
}

export function useBoardMetrics() {
  const workspace = useWorkspace((s) => s.workspace)!;
  const students = useWorkspace((s) => s.students);
  const gaps = useWorkspace((s) => s.gaps);
  const classStates = useWorkspace((s) => s.classStates);
  const rules = useWorkspace((s) => s.rules);
  const classCount = workspace.classCount ?? 0;
  const byId = useWorkspace((s) => s.studentsById);
  const nameOf = useCallback((id: number) => byId.get(id)?.nameNorm ?? `#${id}`, [byId]);
  const classOf = useCallback((id: number) => byId.get(id)?.curClass, [byId]);

  const stats = useMemo(() => overallStats(classCount, students, gaps), [classCount, students, gaps]);
  const violations = useMemo(() => allViolations(rules, classOf), [rules, classOf]);
  const vByClass = useMemo(() => violationsByClass(violations), [violations]);
  const studentIssues = useMemo(() => {
    const m = new Map<number, string[]>();
    for (const [id, vs] of violationsByStudent(violations))
      m.set(
        id,
        vs.map((v) => describeViolation(v, nameOf)),
      );
    return m;
  }, [violations, nameOf]);
  const studentRules = useMemo(() => rulesByStudent(rules), [rules]);
  const ruleKinds = useMemo(
    () => new Map(Array.from(studentRules, ([id, related]) => [id, new Set(Array.from(related, (r) => r.kind))])),
    [studentRules],
  );
  const { classes, rows } = useMemo(() => buildBoardMatrix(classCount, students, gaps), [classCount, students, gaps]);

  const devScale = useMemo(() => deviationScale(stats), [stats]);
  return {
    students,
    gaps,
    classStates,
    classCount,
    stats,
    classes,
    rows,
    devScale,
    nameOf,
    classOf,
    studentIssues,
    studentRules,
    ruleKinds,
    vByClass,
    violationCount: violations.length,
  };
}

export type BoardMetrics = ReturnType<typeof useBoardMetrics>;
