import { Button } from "@grill/ui/button";
import {
  ToastIcon,
  type ToastType,
  toastActionClassName,
  toastCloseClassName,
  toastContentClassName,
  toastSurfaceClassName,
} from "@grill/ui/toast";
import { XIcon } from "lucide-react";
import type { ReactNode } from "react";
import { TranscriptFileCard } from "@/features/post-call/components/transcript-file";
import type { TranscriptFileState } from "@/features/post-call/transcript-file";
import { cn } from "@/lib/utils";

/*
 * The states of a transcript's file (openspec change transcript-export):
 * every card of «Расшифровка» and every toast of the main window, drawn in
 * place.
 */

const PATH =
  "/Users/manager/Grill/Transcripts/2026-12-16 14-05 Обменник — Интеграция с CRM.md";

/** The state of «Расшифровка» in its frame. */
export const SAVED_FILE: TranscriptFileState = {
  canSave: true,
  kind: "saved",
  missing: false,
  path: PATH,
  savedAt: "16 декабря, 14:50",
};

const CARDS: { id: string; state: TranscriptFileState }[] = [
  { id: "refining", state: { kind: "refining", percent: 43 } },
  { id: "not-ready", state: { kind: "refining", percent: null } },
  { id: "saving", state: { kind: "saving" } },
  { id: "ready", state: { kind: "ready" } },
  { id: "saved", state: SAVED_FILE },
  { id: "missing", state: { ...SAVED_FILE, missing: true } },
  {
    id: "failed",
    state: { error: "Папка /Volumes/Архив не найдена", kind: "failed" },
  },
  { id: "refine-failed", state: { kind: "refineFailed", tried: true } },
  { id: "refine-skipped", state: { kind: "refineFailed", tried: false } },
  {
    id: "audio-deleted",
    state: { kind: "unavailable", reason: "audioDeleted" },
  },
  { id: "no-phrases", state: { kind: "unavailable", reason: "noPhrases" } },
];

/** «Файл расшифровки» in every state, at the width of the aside. */
export function TranscriptFileStates() {
  return (
    <ul className="bg-surface grid grid-cols-[repeat(4,minmax(0,1fr))] items-start gap-4 rounded-lg p-6">
      {CARDS.map(({ id, state }) => (
        <li key={id}>
          <TranscriptFileCard state={state} />
        </li>
      ))}
    </ul>
  );
}

interface ToastDemo {
  action?: string;
  closable?: boolean;
  description: string;
  id: string;
  title: ReactNode;
  type: ToastType;
}

const TOASTS: ToastDemo[] = [
  {
    closable: true,
    description: "Интеграция с CRM и ещё 2",
    id: "refining",
    title: "Уточняем расшифровку, 43 %",
    type: "loading",
  },
  {
    action: "Показать в Finder",
    description: "Интеграция с CRM",
    id: "saved",
    title: "Расшифровка сохранена",
    type: "success",
  },
  {
    action: "Настроить",
    closable: true,
    description:
      "Расшифровки звонков теперь сами сохраняются в ~/Grill/Transcripts",
    id: "first",
    title: "Расшифровка сохранена",
    type: "success",
  },
  {
    action: "Повторить",
    closable: true,
    description: "Интеграция с CRM. Папка /Volumes/Архив не найдена",
    id: "failed",
    title: "Расшифровка не сохранена",
    type: "error",
  },
  {
    action: "Сделать точную транскрибацию",
    closable: true,
    description: "Интеграция с CRM. Уточнить расшифровку не получилось",
    id: "refine-failed",
    title: "Расшифровка не сохранена",
    type: "error",
  },
];

/** The toasts of the autosave, at the width of the viewport's. */
export function TranscriptToastStates() {
  return (
    <ul className="bg-surface grid grid-cols-[repeat(3,var(--container-overlay))] items-start gap-4 rounded-lg p-6">
      {TOASTS.map((item) => (
        <li
          className={cn(toastSurfaceClassName, toastContentClassName)}
          key={item.id}
        >
          <ToastIcon type={item.type} />
          <div className="flex min-w-0 flex-1 flex-col">
            <p className="text-foreground text-base">{item.title}</p>
            <p className="text-muted-foreground text-sm">{item.description}</p>
          </div>
          {item.action ? (
            <Button
              className={toastActionClassName}
              data-slot="toast-action"
              size="sm"
              variant={item.type === "error" ? "secondary" : "ghost"}
            >
              {item.action}
            </Button>
          ) : null}
          {item.closable ? (
            <Button
              aria-label="Закрыть"
              className={toastCloseClassName}
              data-slot="toast-close"
              size="icon-sm"
              variant="ghost"
            >
              <XIcon aria-hidden="true" strokeWidth={2.4} />
            </Button>
          ) : null}
        </li>
      ))}
    </ul>
  );
}
