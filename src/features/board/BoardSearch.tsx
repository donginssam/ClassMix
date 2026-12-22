import { useMemo, useState, type RefObject } from "react";
import { Search } from "lucide-react";
import { Input } from "@/components/ui/input";
import { nameKey } from "@/domain/normalize";
import type { Student } from "@/lib/api";
import { shortcut } from "@/lib/platform";
import { useWorkspace } from "@/store/workspace";
import { scrollToStudent, useBoardUi } from "./uiStore";

export function findStudents(students: readonly Student[], query: string) {
  const k = nameKey(query);
  if (!k) return [];
  return students
    .filter((s) => nameKey(s.name).includes(k) || (s.sortName && nameKey(s.sortName).includes(k)))
    .sort((a, b) => a.curClass - b.curClass || a.curNumber - b.curNumber);
}

export function BoardSearch({ searchRef }: { searchRef: RefObject<HTMLInputElement | null> }) {
  const students = useWorkspace((s) => s.students);
  const setHighlight = useBoardUi((s) => s.setHighlight);
  const [query, setQuery] = useState("");
  const matches = useMemo(() => findStudents(students, query), [students, query]);
  // 검색어가 바뀌면 커서는 첫 결과로 돌아간다.
  const [cursor, setCursor] = useState({ query: "", index: 0 });
  const matchIdx = cursor.query === query ? cursor.index : 0;
  // 검색어를 고칠 때만 찾아간다. 검색어가 남은 채로 학생을 옮겨도 보던 자리를 지킨다.
  const search = (next: string) => {
    setQuery(next);
    const found = findStudents(students, next);
    setHighlight(found.map((s) => s.id));
    if (found[0]) scrollToStudent(found[0].id);
  };
  const nextMatch = () => {
    if (!matches.length) return;
    const i = (matchIdx + 1) % matches.length;
    setCursor({ query, index: i });
    scrollToStudent(matches[i].id);
  };
  return (
    <div className="relative w-52">
      <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
      <Input
        ref={searchRef}
        value={query}
        onChange={(e) => search(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) nextMatch();
          if (e.key === "Escape") search("");
        }}
        placeholder={`이름 (${shortcut("F")})`}
        className="glass h-8 rounded-full pr-12 pl-8 shadow-none dark:bg-(--glass)"
      />
      {query && (
        <span className="absolute top-1/2 right-2 -translate-y-1/2 text-xs tabular-nums text-muted-foreground">
          {matches.length ? `${matchIdx + 1}/${matches.length}` : "0"}
        </span>
      )}
    </div>
  );
}
