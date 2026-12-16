"use client";

import { Button } from "@grill/ui/button";
import type { ReactNode } from "react";
import type { UnavailableReason } from "@/bindings";
import { cn } from "@/lib/utils";

import { DocumentIcon } from "../icons";
import type { TranscriptFileState } from "../transcript-file";
import { SideCard } from "./call-window";

/*
 * «Файл расшифровки» over the recording's card on «Расшифровка»: whether the
 * refined transcript is saved to a file, where, and what can be done. Grill
 * never deletes the file, so the card doesn't offer it.
 */

const UNAVAILABLE: Record<UnavailableReason, string> = {
  audioDeleted: "Точной расшифровки нет, аудио удалено",
  noPhrases: "В записи не нашлось ни одной фразы, сохранять нечего",
  noRecordings: "У звонка нет записи, сохранять нечего",
  transcriptDeleted: "Расшифровка удалена по сроку хранения",
};

export interface TranscriptFileActions {
  /** «Сделать точную транскрибацию». */
  onRefine?: () => void;
  /** «Повторить» of a failed autosave. */
  onRetry?: () => void;
  onReveal?: () => void;
  /** «Сохранить в файл»: the system save dialog. */
  onSave?: () => void;
}

function Action({
  children,
  onClick,
}: {
  children: ReactNode;
  onClick?: () => void;
}) {
  return (
    <Button onClick={onClick} size="sm" variant="secondary">
      {children}
    </Button>
  );
}

function FilePath({ path }: { path: string }) {
  return (
    <p className="text-muted-foreground text-sm wrap-anywhere" translate="no">
      {path}
    </p>
  );
}

/** What the state says, and its buttons. */
function contentOf(
  state: TranscriptFileState,
  { onRefine, onRetry, onReveal, onSave }: TranscriptFileActions,
  revealLabel: string
): { actions?: ReactNode; text: ReactNode } {
  const save = <Action onClick={onSave}>Сохранить в файл</Action>;
  switch (state.kind) {
    case "refining":
      return {
        text: (
          <p>
            {state.percent === null
              ? "Точная расшифровка ещё не готова"
              : `Уточняем расшифровку, ${state.percent} %`}
          </p>
        ),
      };
    case "saving":
      return { text: <p>Сохраняем в папку расшифровок…</p> };
    case "ready":
      return {
        actions: save,
        text: <p>Точная расшифровка готова, файла ещё нет</p>,
      };
    case "saved":
      return {
        actions:
          state.missing && !state.canSave ? undefined : (
            <>
              {state.missing ? null : (
                <Action onClick={onReveal}>{revealLabel}</Action>
              )}
              {state.canSave ? save : null}
            </>
          ),
        text: (
          <>
            <p>Сохранено {state.savedAt}</p>
            {state.missing ? (
              <p className="text-contradiction">
                Файл перемещён или удалён, здесь его больше нет:
              </p>
            ) : null}
            <FilePath path={state.path} />
          </>
        ),
      };
    case "failed":
      return {
        actions: (
          <>
            <Action onClick={onRetry}>Повторить</Action>
            {save}
          </>
        ),
        text: (
          <>
            <p className="text-contradiction">Не сохранено</p>
            <p className="text-muted-foreground break-words">{state.error}</p>
          </>
        ),
      };
    case "refineFailed":
      return {
        actions: (
          <Action onClick={onRefine}>Сделать точную транскрибацию</Action>
        ),
        text: (
          <>
            <p>
              {state.tried
                ? "Уточнить расшифровку не получилось"
                : "Точной расшифровки ещё нет"}
            </p>
            <p className="text-muted-foreground">
              Живая расшифровка на месте, в файл сохраняется только точная.
            </p>
          </>
        ),
      };
    default:
      return { text: <p>{UNAVAILABLE[state.reason]}</p> };
  }
}

export function TranscriptFileCard({
  className,
  revealLabel = "Показать в Finder",
  state,
  ...actions
}: TranscriptFileActions & {
  className?: string;
  /** «Показать в проводнике» on Windows. */
  revealLabel?: string;
  state: TranscriptFileState;
}) {
  const content = contentOf(state, actions, revealLabel);
  return (
    <SideCard className={cn("gap-2", className)}>
      <h2 className="flex items-center gap-2 text-sm font-medium">
        <DocumentIcon className="text-muted-foreground size-3.5 shrink-0" />
        Файл расшифровки
      </h2>
      <div className="flex flex-col gap-1 text-sm">{content.text}</div>
      {content.actions ? (
        <div className="mt-1 flex flex-wrap gap-2">{content.actions}</div>
      ) : null}
    </SideCard>
  );
}
