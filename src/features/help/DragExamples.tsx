import { ArrowLeftRight, ArrowRight } from "lucide-react";
import { cn } from "@/lib/utils";

/** 끌어다 놓기 두 가지(이동·바꾸기)를 그림으로 보여 준다. 화면 따라가기와 도움말이 함께 쓴다. */
export function DragExamples() {
  return (
    <ul className="grid gap-2">
      <li className="flex items-center gap-2 rounded-lg border bg-muted/40 px-3 py-2">
        <Cell>1반 학생</Cell>
        <ArrowRight aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
        <Cell empty>2반 빈 곳</Cell>
        <span className="ml-auto font-medium">이동</span>
      </li>
      <li className="flex items-center gap-2 rounded-lg border bg-muted/40 px-3 py-2">
        <Cell>1반 학생</Cell>
        <ArrowLeftRight aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
        <Cell>2반 학생</Cell>
        <span className="ml-auto font-medium">바꾸기</span>
      </li>
    </ul>
  );
}

function Cell({ empty, children }: { empty?: boolean; children: string }) {
  return (
    <span
      className={cn(
        "rounded-md border bg-background px-2 py-0.5 text-xs whitespace-nowrap",
        empty && "border-dashed border-line-strong text-muted-foreground",
      )}
    >
      {children}
    </span>
  );
}
