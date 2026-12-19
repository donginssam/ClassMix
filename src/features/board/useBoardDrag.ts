import { useState } from "react";
import {
  PointerSensor,
  pointerWithin,
  rectIntersection,
  useSensor,
  useSensors,
  type CollisionDetection,
  type DragEndEvent,
  type DragOverEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { newViolationClasses } from "@/domain/separation";
import { useWorkspace } from "@/store/workspace";
import { actions } from "./actions";
import { useBoardUi } from "./uiStore";
import type { BoardMetrics } from "./useBoardMetrics";

// 모듈 상수로 둔다: 렌더마다 새 객체를 넘기면 dnd-kit의 센서·컨텍스트가 매번 바뀌어 모든 학생 칸이 다시 그려진다.
const POINTER_SENSOR_OPTIONS = { activationConstraint: { distance: 6 } };

/** 학생 행 위를 먼저, 없으면 반 카드를 놓을 곳으로 고른다. */
const collision: CollisionDetection = (args) => {
  const hits = pointerWithin(args);
  const list = hits.length ? hits : rectIntersection(args);
  const student = list.find((c) => String(c.id).startsWith("s-"));
  return student ? [student] : list.filter((c) => String(c.id).startsWith("c-")).slice(0, 1);
};

type DragSource = { studentId: number; cls: number };
type DropTarget = { studentId?: number; cls: number };

export function resolveDrop(from: DragSource | undefined, over: DropTarget | undefined) {
  if (!from || !over || over.cls === from.cls) return null;
  return over.studentId != null
    ? { kind: "swap" as const, a: from.studentId, b: over.studentId, fromCls: from.cls, toCls: over.cls }
    : { kind: "move" as const, a: from.studentId, fromCls: from.cls, toCls: over.cls };
}

function targetOf(e: DragOverEvent | DragEndEvent) {
  return resolveDrop(e.active.data.current as DragSource | undefined, e.over?.data.current as DropTarget | undefined);
}

export function finishDrop(sessionId: number, target: ReturnType<typeof resolveDrop>) {
  const { workspace } = useWorkspace.getState();
  if (workspace?.sessionId !== sessionId || workspace.readOnly) return;
  const ui = useBoardUi.getState();
  ui.setPreviewViolation(new Set());
  if (!target) return;
  ui.clearSelection();
  if (target.kind === "swap") void actions.swap(target.a, target.b);
  else void actions.move(target.a, target.toCls);
}

export function useBoardDrag(
  sessionId: number,
  { studentRules, classOf }: Pick<BoardMetrics, "studentRules" | "classOf">,
) {
  const setPreviewViolation = useBoardUi((s) => s.setPreviewViolation);
  const sensors = useSensors(useSensor(PointerSensor, POINTER_SENSOR_OPTIONS));
  const [drag, setDrag] = useState<{ sessionId: number; id: number } | null>(null);
  const dragId = drag?.sessionId === sessionId ? drag.id : null;
  const onDragStart = (e: DragStartEvent) => {
    const d = e.active.data.current as { studentId: number } | undefined;
    setDrag(d ? { sessionId, id: d.studentId } : null);
  };
  // 같은 보드를 이어서 쓰더라도 이전 세션에서 시작한 드래그는 버린다.
  const onDragOver = (e: DragOverEvent) => {
    if (dragId === null || useWorkspace.getState().workspace?.sessionId !== sessionId) return;
    const t = targetOf(e);
    if (!t) {
      setPreviewViolation(new Set());
      return;
    }
    const overrides = new Map<number, number>([[t.a, t.toCls]]);
    if (t.kind === "swap") overrides.set(t.b, t.fromCls);
    setPreviewViolation(newViolationClasses(studentRules, classOf, overrides));
  };
  const onDragEnd = (e: DragEndEvent) => {
    if (dragId === null) return;
    setDrag(null);
    finishDrop(sessionId, targetOf(e));
  };
  const onDragCancel = () => {
    setDrag(null);
    finishDrop(sessionId, null);
  };
  return {
    dragId,
    context: { sensors, collisionDetection: collision, onDragStart, onDragOver, onDragEnd, onDragCancel },
  };
}
