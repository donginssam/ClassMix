import { useEffect, useRef } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openWorkFileWithDialog, saveWorkFileAsWithDialog } from "@/lib/fileActions";
import { IS_MAC, isHelpKey, isTypingTarget } from "@/lib/platform";
import { subscribeToTauri } from "@/lib/tauriListener";
import { useUpgradePrompt } from "@/store/upgradePrompt";
import { useWorkspace } from "@/store/workspace";
import { useBoardUi } from "./uiStore";

/** 입력칸의 기본 키와 macOS 메뉴에서 처리할 키는 그대로 둔다. */
export function boardShortcut(e: KeyboardEvent, dialogOpen: boolean, mac: boolean) {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();
  if (mod && key === "f") return "search";
  if (dialogOpen) return null;
  if (mod && !e.shiftKey && key === "o") return "open";
  if (mod && e.shiftKey && key === "s") return "saveAs";
  if (isHelpKey(e)) return "help";
  if (isTypingTarget(e.target)) return null;
  if (!mac && e.ctrlKey) {
    if (key === "z" && !e.shiftKey) return "undo";
    if (key === "y" || (key === "z" && e.shiftKey)) return "redo";
  }
  if (mod && key === "e") return "export";
  if (e.key === "Escape") return "clear";
  return null;
}

export function useBoardShortcuts(readOnly: boolean) {
  const searchRef = useRef<HTMLInputElement>(null);
  const undo = useWorkspace((s) => s.undo);
  const redo = useWorkspace((s) => s.redo);
  const clearSelection = useBoardUi((s) => s.clearSelection);
  const dialog = useBoardUi((s) => s.dialog);
  const asking = useUpgradePrompt((s) => s.open);
  const openDialog = useBoardUi((s) => s.openDialog);
  const setHighlight = useBoardUi((s) => s.setHighlight);
  // macOS: 메뉴의 [실행 취소/복귀](Cmd+Z, Cmd+Shift+Z)가 이벤트로 온다. 입력칸에서는 글자 되돌리기로 쓴다.
  useEffect(() => {
    if (!IS_MAC || !isTauri()) return;
    const handle = (kind: "undo" | "redo") => {
      if (isTypingTarget(document.activeElement)) {
        document.execCommand(kind);
        return;
      }
      if (useBoardUi.getState().dialog || useUpgradePrompt.getState().open || readOnly) return;
      void (kind === "undo" ? undo() : redo());
    };
    const stopUndo = subscribeToTauri(
      (listener) => listen("menu-undo", listener),
      () => handle("undo"),
    );
    const stopRedo = subscribeToTauri(
      (listener) => listen("menu-redo", listener),
      () => handle("redo"),
    );
    return () => {
      stopUndo();
      stopRedo();
    };
  }, [readOnly, undo, redo]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const command = boardShortcut(e, !!dialog || asking, IS_MAC);
      if (!command) return;
      e.preventDefault();
      switch (command) {
        case "search":
          searchRef.current?.focus();
          searchRef.current?.select();
          return;

        case "open":
          void openWorkFileWithDialog();
          return;
        case "saveAs":
          void saveWorkFileAsWithDialog();
          return;
        case "help":
          openDialog({ kind: "help" });
          return;
        case "undo":
          if (!readOnly) void undo();
          return;
        case "redo":
          if (!readOnly) void redo();
          return;
        case "export":
          openDialog({ kind: "export" });
          return;
        case "clear":
          clearSelection();
          setHighlight([]);
          return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog, asking, readOnly, undo, redo, openDialog, clearSelection, setHighlight]);
  return searchRef;
}
