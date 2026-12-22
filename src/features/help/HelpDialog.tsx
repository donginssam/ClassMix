import { useState, type ReactNode } from "react";
import { Route } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { THRESHOLDS } from "@/domain/stats";
import { shortcut } from "@/lib/platform";
import { DragExamples } from "./DragExamples";
import { ShortcutList } from "./ShortcutList";

export type HelpTopic =
  "flow" | "neis" | "move" | "balance" | "separation" | "number" | "export" | "file" | "shortcuts";

const TOPICS: { id: HelpTopic; title: string; body: ReactNode }[] = [
  {
    id: "flow",
    title: "전체 순서",
    body: (
      <>
        <Steps>
          <li>
            나이스에서 기본 편성을 마친 뒤 <B>진급반편성 XLSX</B>를 내려받습니다. 경로는 <B>나이스에서 받기</B>에
            있습니다.
          </li>
          <li>
            시작 화면의 <B>새 반편성 만들기</B>에서 그 파일을 고릅니다. 두 학년이 함께 있으면 편성할 학년을 고릅니다.
          </li>
          <li>
            성적과 성별도 보려면 <B>파일 → 기준성적 PDF 가져오기</B>에서 반편성내역 PDF를 가져옵니다. 없어도 됩니다.
          </li>
          <li>
            같은 반이 되면 안 되는 학생을 <B>분리 학생</B>에 등록합니다.
          </li>
          <li>편성표에서 학생을 옮기거나 바꾸고, 위쪽 균형 지표와 경고를 확인합니다.</li>
          <li>
            <B>내보내기</B>로 저장한 XLSX를 나이스에 올립니다. 올리는 경로도 <B>내보내기</B>에 있습니다.
          </li>
        </Steps>
        <Note>ClassMix는 반을 자동으로 짜지 않습니다. 나이스 기본 편성을 바탕으로 직접 다듬는 도구입니다.</Note>
      </>
    ),
  },
  {
    id: "neis",
    title: "나이스에서 받기",
    body: (
      <>
        <section className="grid gap-2">
          <h4 className="font-semibold">진급반편성 XLSX (필수)</h4>
          <MenuPath items={["학적", "진급대상자 반편성관리", "일괄반편성"]} />
          <Steps>
            <li>
              반편성기준에서 <B>파일업로드</B>를 선택합니다.
            </li>
            <li>
              <B>자료내리기</B>에서 학생구분을 <B>재학생</B>으로 선택합니다.
            </li>
            <li>
              <B>내리기</B>를 누릅니다.
            </li>
          </Steps>
        </section>
        <section className="grid gap-2">
          <h4 className="font-semibold">기준성적 PDF (선택)</h4>
          <MenuPath items={["학적", "진급대상자 반편성관리", "반편성결과조회"]} />
          <Steps>
            <li>
              <B>반편성조회(배정반기준)</B> 탭을 선택합니다.
            </li>
            <li>
              <B>전체반</B>에 체크한 뒤 조회합니다.
            </li>
            <li>
              <B>출력</B>을 눌러 PDF로 저장합니다.
            </li>
          </Steps>
        </section>
      </>
    ),
  },
  {
    id: "move",
    title: "학생 옮기기",
    body: (
      <>
        <p>학생을 끌어서 다른 반에 놓습니다. 놓는 자리에 따라 결과가 다릅니다.</p>
        <DragExamples />
        <List>
          <li>끌지 않고 할 수도 있습니다. 학생을 누르면 아래에 이동 단추가, 두 명을 누르면 바꾸기 단추가 나옵니다.</li>
          <li>
            기준성적 PDF를 가져왔으면 학생을 한 명 눌렀을 때 다른 반에서 <B>성적이 비슷한 학생</B>을 5명까지 추천합니다.
            성별이 같은 학생을 먼저 추천하고, 누르면 바꿀 상대가 됩니다.
          </li>
          <li>학생을 오른쪽 클릭하면 이동, 번호 수정, 메모 같은 메뉴가 나옵니다.</li>
          <li>
            전출이 예정된 학생은 그 메뉴나 아래 막대에서 <B>전출 예정</B>을 누릅니다. 50번으로 옮겨지고 뒤 번호는
            당겨집니다. 한 반에 여럿이면 가나다순으로 50번, 51번이 됩니다. 학생 수, 성비, 성적 통계에서는 빠집니다.
          </li>
          <li>
            잘못 옮겼으면 되돌리기({shortcut("Z")})를 누릅니다. 파일을 닫았다 열어도 변경 이력은 남아 있어 되돌릴 수
            있습니다.
          </li>
          <li>
            처음 상태로 돌아가려면 <B>번호 → 나이스 기본 편성으로 되돌리기</B>를 씁니다.
          </li>
        </List>
      </>
    ),
  },
  {
    id: "balance",
    title: "균형 지표",
    body: (
      <>
        <p>편성표 위 막대는 반 사이의 차이를 보여 줍니다. 기준을 넘으면 빨간색으로 바뀝니다.</p>
        <dl className="divide-y rounded-lg border">
          <Row term="반 간 인원 차" desc={`${THRESHOLDS.countDiff}명 이상이면 경고`} />
          <Row term="반 평균 성적 차" desc={`학년 평균의 ${THRESHOLDS.meanDiffPercent}%를 넘으면 경고`} />
          <Row term="성비 차" desc={`한 반의 남녀 차이가 ${THRESHOLDS.genderGap}명 이상이면 경고`} />
        </dl>
        <List>
          <li>성적과 성비는 반편성내역 PDF를 가져와야 나옵니다.</li>
          <li>
            <B>보기 → 기준성적순</B>을 고르면 반마다 성적이 높은 학생부터 보입니다. 실제 번호는 바뀌지 않습니다.
          </li>
          <li>막대에 마우스를 올리면 자세한 수치가 나옵니다.</li>
          <li>오른쪽 위 막대그래프 단추를 누르면 반별 통계표가 열립니다.</li>
        </List>
      </>
    ),
  },
  {
    id: "separation",
    title: "분리 학생",
    body: (
      <>
        <p>
          같은 반이 되면 안 되는 학생을 <B>분리 학생</B>에 등록해 두면, 한 반에 모였을 때 빨간색으로 알려 줍니다.
        </p>
        <dl className="divide-y rounded-lg border">
          <Row term="그룹형" desc="고른 학생이 모두 서로 다른 반이어야 할 때" />
          <Row term="1:N형" desc="한 학생만 나머지 학생들과 떨어져야 할 때" />
          <Row term="쌍둥이" desc="PDF를 가져오면 생년월일로 후보를 찾아 줌" />
          <Row term="동명이인" desc="XLSX를 가져올 때 자동으로 등록됨" />
        </dl>
        <Note>경고만 하고 이동을 막지는 않습니다. 필요 없는 규칙은 끌 수 있습니다.</Note>
      </>
    ),
  },
  {
    id: "number",
    title: "번호 정렬",
    body: (
      <>
        <p>학생이 오간 반은 가나다순으로 번호를 다시 매깁니다. 손대지 않은 반은 나이스 번호를 그대로 둡니다.</p>
        <List>
          <li>
            모든 반을 다시 정렬하려면 <B>번호 → 전체 반 가나다순 재정렬</B>을 누릅니다.
          </li>
          <li>
            성명이 로마자인 학생은 한글 표기를 넣어야 가나다 자리에 놓입니다. 나이스로 내보내는 성명은 바뀌지 않습니다.
          </li>
          <li>
            전입생 자리를 비워 두려면 학생을 오른쪽 클릭해 <B>앞에 빈 번호 넣기</B>를 누릅니다.
          </li>
        </List>
      </>
    ),
  },
  {
    id: "export",
    title: "내보내기",
    body: (
      <>
        <p>
          <B>내보내기</B>({shortcut("E")})는 가져온 XLSX 양식에서 진급반코드와 진급반번호만 바꿔 저장합니다.
        </p>
        <List>
          <li>오류가 있으면 저장할 수 없고, 경고는 확인한 뒤 저장할 수 있습니다.</li>
          <li>
            원본에 다른 학년이 있으면 <B>다른 학년과 합치기</B>에서 그 학년의 .mix 파일을 골라 XLSX 하나로 저장할 수
            있습니다. 고르지 않으면 지금 학년만 저장합니다.
          </li>
          <li>내보낸 XLSX는 암호화되지 않으니 보관에 주의하세요.</li>
        </List>
        <section className="grid gap-2">
          <h4 className="font-semibold">나이스에 올리기</h4>
          <MenuPath items={["학적", "진급대상자 반편성관리", "일괄반편성"]} />
          <Steps>
            <li>
              반편성기준에서 <B>파일업로드</B>를 선택합니다.
            </li>
            <li>
              <B>자료올리기</B>에서 학생구분을 <B>재학생</B>으로 선택합니다.
            </li>
            <li>
              <B>찾아보기</B>를 눌러 내보낸 XLSX를 선택한 뒤 <B>올리기</B>를 누릅니다.
            </li>
          </Steps>
        </section>
      </>
    ),
  },
  {
    id: "file",
    title: "파일과 암호",
    body: (
      <>
        <p>
          바꾼 내용은 <B>.mix 파일</B>에 바로 저장되므로 따로 저장하지 않아도 됩니다.
        </p>
        <List>
          <li>다른 PC에서 이어서 하려면 .mix 파일을 USB로 옮깁니다. 네트워크 드라이브에서는 열 수 없습니다.</li>
          <li>
            중간 상태를 남겨 두려면 <B>파일 → 사본 저장(백업)</B>을 씁니다.
          </li>
          <li>
            학생 정보를 보호하려면 <B>파일 → 암호 설정</B>으로 비밀번호를 겁니다.
          </li>
        </List>
        <Note>비밀번호를 잊으면 파일을 다시 열 수 없습니다.</Note>
      </>
    ),
  },
  { id: "shortcuts", title: "단축키", body: <ShortcutList /> },
];

/** 주제별 도움말 창. 편성표에서는 화면 따라가기도 여기서 다시 시작할 수 있다. */
export function HelpDialog({
  open,
  onOpenChange,
  topic = "flow",
  onStartTour,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  topic?: HelpTopic;
  onStartTour?: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex h-[min(34rem,85vh)] flex-col sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>도움말</DialogTitle>
          <DialogDescription>왼쪽에서 궁금한 항목을 고르세요.</DialogDescription>
        </DialogHeader>
        {/* 창을 닫으면 내용이 사라지므로, 열 때마다 처음 주제부터 보여 준다. */}
        <HelpBody initial={topic} onStartTour={onStartTour} />
      </DialogContent>
    </Dialog>
  );
}

function HelpBody({ initial, onStartTour }: { initial: HelpTopic; onStartTour?: () => void }) {
  const [topic, setTopic] = useState<string>(initial);
  return (
    <Tabs orientation="vertical" value={topic} onValueChange={setTopic} className="min-h-0 flex-1 gap-4">
      <div className="-my-1 -ml-1 flex w-37 shrink-0 flex-col justify-between gap-3 overflow-y-auto border-r py-1 pr-3 pl-1">
        <TabsList variant="line" className="w-full p-0" aria-label="도움말 항목">
          {TOPICS.map((t) => (
            <TabsTrigger
              key={t.id}
              value={t.id}
              className="h-8 flex-none px-2.5 after:hidden hover:bg-muted data-active:bg-accent! data-active:text-accent-foreground!"
            >
              {t.title}
            </TabsTrigger>
          ))}
        </TabsList>
        {onStartTour && (
          <Button variant="outline" size="sm" onClick={onStartTour}>
            <Route data-icon="inline-start" />
            화면 따라가기
          </Button>
        )}
      </div>
      {TOPICS.map((t) => (
        <TabsContent key={t.id} value={t.id} className="min-h-0 min-w-0 overflow-y-auto pr-1">
          <div className="grid gap-3 leading-relaxed break-keep">
            <h3 className="text-base font-semibold">{t.title}</h3>
            {t.body}
          </div>
        </TabsContent>
      ))}
    </Tabs>
  );
}

function B({ children }: { children: ReactNode }) {
  return <span className="font-semibold">{children}</span>;
}

function Steps({ children }: { children: ReactNode }) {
  return <ol className="grid list-decimal gap-2 pl-5 marker:font-semibold marker:text-primary">{children}</ol>;
}

/** 나이스 메뉴를 들어가는 순서대로 보여 준다. */
function MenuPath({ items }: { items: string[] }) {
  return <p className="rounded-lg bg-muted px-3 py-2">{items.join(" → ")}</p>;
}

function List({ children }: { children: ReactNode }) {
  return <ul className="grid list-disc gap-1.5 pl-5 marker:text-muted-foreground">{children}</ul>;
}

function Note({ children }: { children: ReactNode }) {
  return <p className="rounded-lg bg-muted px-3 py-2 text-muted-foreground">{children}</p>;
}

function Row({ term, desc }: { term: string; desc: string }) {
  return (
    <div className="flex gap-3 px-3 py-1.5">
      <dt className="w-28 shrink-0 font-medium">{term}</dt>
      <dd className="text-muted-foreground">{desc}</dd>
    </div>
  );
}
