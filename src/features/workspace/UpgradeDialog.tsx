import type { ReactNode } from "react";
import { FileUp, History, MonitorX, type LucideIcon } from "lucide-react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { fileNameOf } from "@/lib/path";
import { useUpgradePrompt } from "@/store/upgradePrompt";

/** 이전 형식 작업 파일을 새 형식으로 바꿔 열지 묻는다. 어느 화면에서든 뜰 수 있어 App에 둔다. */
export function UpgradeDialog() {
  const { open, path, answer } = useUpgradePrompt();
  const name = fileNameOf(path);
  return (
    <AlertDialog open={open} onOpenChange={(o) => !o && answer(false)}>
      <AlertDialogContent className="sm:max-w-md!">
        <AlertDialogHeader>
          <AlertDialogMedia className="mb-0 bg-moved-soft text-moved">
            <FileUp />
          </AlertDialogMedia>
          <AlertDialogTitle>새 형식으로 바꿔서 열까요?</AlertDialogTitle>
          <AlertDialogDescription className="break-keep wrap-anywhere">
            {name} 파일은 이전 버전의 ClassMix에서 만들었습니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <ul className="grid divide-y rounded-lg border text-sm">
          <Item icon={MonitorX} title="이전 버전에서는 열 수 없게 됩니다">
            다른 PC에서도 쓴다면 그 PC의 ClassMix도 업데이트해 주세요.
          </Item>
          <Item icon={History} title="원본은 따로 남겨 둡니다">
            같은 폴더에 <span className="text-foreground">{name.replace(/\.mix$/i, "")}.bak.mix</span>로 저장합니다.
            같은 이름이 있으면 번호를 붙입니다.
          </Item>
        </ul>
        <AlertDialogFooter>
          <AlertDialogCancel>취소</AlertDialogCancel>
          <AlertDialogAction onClick={() => answer(true)}>바꾸고 열기</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function Item({ icon: Icon, title, children }: { icon: LucideIcon; title: string; children: ReactNode }) {
  return (
    <li className="flex gap-3 px-3 py-2.5">
      <Icon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
      <div className="grid gap-0.5">
        <div className="font-medium">{title}</div>
        <div className="break-keep wrap-anywhere text-muted-foreground">{children}</div>
      </div>
    </li>
  );
}
