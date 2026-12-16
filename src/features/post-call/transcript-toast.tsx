"use client";

import { toast } from "@grill/ui/toast";
import { useRouter } from "next/navigation";
import { type ReactNode, useEffect, useRef } from "react";

import type { PendingTranscripts } from "@/bindings";
import { getSettings, useSettingsState } from "@/data/settings";
import {
  markAutosaveSeen,
  type RefineProgress,
  refinePercent,
  refineTranscript,
  retryTranscript,
  revealTranscript,
  subscribeToSavedTranscripts,
  usePendingTranscripts,
  useRefineProgress,
} from "@/data/transcript-exports";
import { revealLabelNow } from "@/features/onboarding/platform";
import { routes } from "@/lib/routes";

/*
 * The autosave of the transcripts in the main window, on any page
 * (transcript-export design.md, decision 10): toasts, bottom right.
 *
 * The second pass, the errors and the first file come from what is stored,
 * so a window opened later shows them too. A file saved now is an event and
 * leaves on its own. What the user closed stays closed: an error and the
 * first file until the restart, the second pass until its result.
 */

type PendingCall = PendingTranscripts["calls"][number];

interface Note {
  action?: { label: string; run: () => void };
  description: ReactNode;
  id: string;
  /** Changes when the toast has to be drawn again. */
  key: string;
  /** The user closed it. */
  onDismiss: () => void;
  title: ReactNode;
  type: "error" | "loading" | "success";
}

const REFINING = "transcript-refining";
const FIRST = "transcript-first";
const SAVED_TIMEOUT_MS = 8000;

/** Errors (by call and reason) and the first file, closed by the user. */
const dismissed = new Set<string>();
/** Calls whose second pass the user collapsed. */
const collapsed = new Set<string>();

const isRefining = ({ availability, state }: PendingCall) =>
  state === "waiting" && availability.kind === "notReady";

/** The second passes in one toast: the current call and how many more. */
function refiningNote(
  calls: readonly PendingCall[],
  progress: RefineProgress
): Note | undefined {
  const refining = calls.filter(isRefining);
  const waiting = new Set(refining.map(({ callId }) => callId));
  for (const callId of collapsed) {
    if (!waiting.has(callId)) {
      collapsed.delete(callId);
    }
  }
  const shown = refining.filter(({ callId }) => !collapsed.has(callId));
  for (const { callId, recordings, title } of shown) {
    // Without a percent nothing runs: no speech model, or not its turn yet.
    const percent = refinePercent(recordings, progress);
    if (percent !== null) {
      const more = shown.length - 1;
      return {
        description: more > 0 ? `${title} и ещё ${more}` : title,
        id: REFINING,
        key: `${callId} ${percent} ${more} ${title}`,
        onDismiss: () => {
          for (const call of shown) {
            collapsed.add(call.callId);
          }
        },
        title: (
          <>
            Уточняем расшифровку
            {/* The live region would read every step of it. */}
            <span aria-hidden="true">, {percent} %</span>
          </>
        ),
        type: "loading",
      };
    }
  }
}

/** The calls the autosave could not save, one toast each. */
function errorNotes(calls: readonly PendingCall[]): Note[] {
  const notes: Note[] = [];
  const keys = new Set<string>();
  for (const { availability, callId, error, state, title } of calls) {
    const refineFailed = availability.kind === "refineFailed";
    if (!(refineFailed || state === "failed")) {
      continue;
    }
    const reason = refineFailed
      ? "Уточнить расшифровку не получилось"
      : (error ?? "Файл не записался");
    const key = `error ${callId} ${reason}`;
    keys.add(key);
    if (dismissed.has(key)) {
      continue;
    }
    notes.push({
      action: refineFailed
        ? {
            label: "Сделать точную транскрибацию",
            run: () => refineTranscript(callId),
          }
        : { label: "Повторить", run: () => retryTranscript(callId) },
      description: `${title}. ${reason}`,
      id: `transcript-error-${callId}`,
      key,
      onDismiss: () => dismissed.add(key),
      title: "Расшифровка не сохранена",
      type: "error",
    });
  }
  // A call that failed again after a try is news again.
  for (const key of dismissed) {
    if (key !== FIRST && !keys.has(key)) {
      dismissed.delete(key);
    }
  }
  return notes;
}

/** The first file by itself: where they go, and where to change it. */
function firstNote(folder: string, openSettings: () => void): Note {
  const seen = () => {
    dismissed.add(FIRST);
    markAutosaveSeen();
  };
  return {
    action: {
      label: "Настроить",
      run: () => {
        toast.close(FIRST);
        openSettings();
      },
    },
    description: `Расшифровки звонков теперь сами сохраняются в ${folder}`,
    id: FIRST,
    key: `first ${folder}`,
    onDismiss: seen,
    title: "Расшифровка сохранена",
    type: "success",
  };
}

/** The options of a note's toast; `onClose` tells who closed it. */
function optionsOf(note: Note, onClose: () => void) {
  return {
    actionProps: note.action
      ? { children: note.action.label, onClick: note.action.run }
      : undefined,
    description: note.description,
    onClose,
    timeout: 0,
    title: note.title,
    type: note.type,
  };
}

export function TranscriptToast() {
  const router = useRouter();
  const pending = usePendingTranscripts();
  const progress = useRefineProgress();
  const settings = useSettingsState();
  /** The toasts on the screen: the key each was last drawn with. */
  const shown = useRef(new Map<string, string>());

  const { calls, savedFolder } = pending.data;
  const firstFolder =
    settings.status === "ready" && !settings.data.values.transcriptAutosaveSeen
      ? savedFolder
      : null;

  useEffect(() => {
    const open = shown.current;
    const refining = refiningNote(calls, progress);
    const notes = errorNotes(calls);
    if (refining) {
      notes.push(refining);
    }
    if (firstFolder && !dismissed.has(FIRST)) {
      notes.push(
        firstNote(firstFolder, () => router.push(routes.settings("privacy")))
      );
    }
    for (const note of notes) {
      const drawn = open.get(note.id);
      if (drawn === note.key) {
        continue;
      }
      open.set(note.id, note.key);
      const options = optionsOf(note, () => {
        // Closed here, it is out of the map already.
        if (open.delete(note.id)) {
          note.onDismiss();
        }
      });
      if (drawn === undefined) {
        toast.add({ ...options, id: note.id });
      } else {
        toast.update(note.id, options);
      }
    }
    const current = new Set(notes.map(({ id }) => id));
    for (const id of open.keys()) {
      if (!current.has(id)) {
        open.delete(id);
        toast.close(id);
      }
    }
  }, [calls, firstFolder, progress, router]);

  useEffect(
    () =>
      subscribeToSavedTranscripts(({ callId, path, title }) => {
        if (!getSettings().transcriptAutosaveSeen) {
          // The first file has a toast of its own.
          return;
        }
        const id = toast.add({
          actionProps: {
            children: revealLabelNow(),
            onClick: () => {
              toast.close(id);
              revealTranscript(callId, path);
            },
          },
          description: title,
          timeout: SAVED_TIMEOUT_MS,
          title: "Расшифровка сохранена",
          type: "success",
        });
      }),
    []
  );

  useEffect(() => {
    const open = shown.current;
    return () => {
      const ids = [...open.keys()];
      open.clear();
      for (const id of ids) {
        toast.close(id);
      }
    };
  }, []);

  return null;
}
