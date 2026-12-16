"use client";

import { toast } from "@grill/ui/toast";
import { Effect, Exit, Stream } from "effect";
import { useSyncExternalStore } from "react";

import type {
  DataChanged,
  PendingTranscripts,
  TranscriptExport,
  TranscriptFolder,
  TranscriptRefine,
  TranscriptSaved,
} from "@/bindings";
import {
  type AppServices,
  appRuntime,
  inTauri,
  runCancelable,
} from "@/effect/runtime";
import type { BackendError } from "@/effect/tauri";
import { SettingsBackend } from "@/features/settings/backend";

import { DataEvents } from "./services/data-events";
import { TranscriptExportData } from "./services/transcript-exports";
import { getSettings, updateSettings } from "./settings";
import { createStore } from "./store";
import {
  backendErrorOf,
  createSyncedStore,
  createSyncedStores,
  refreshMockStores,
  type Synced,
  useSyncedState,
} from "./synced-store";

/*
 * The files of the refined transcripts for the page «Расшифровка», the
 * card of the main window and Settings (transcript-export design.md,
 * decisions 8, 10 and 11): what `transcript_export_get`,
 * `transcript_exports_pending` and `transcript_folder_get` read, re-read on
 * `DataChanged`, and the progress of the second pass by recording.
 *
 * The progress is followed while something shows it. In the browser the
 * mock exporter writes the mock database on a timer, so its changes re-read
 * the mock stores.
 */

const NO_EXPORT: TranscriptExport = {
  availability: { kind: "notReady" },
  error: null,
  fileExists: false,
  path: null,
  savedAt: null,
  state: null,
};
const NONE: Synced<TranscriptExport> = { data: NO_EXPORT, status: "ready" };
const NOTHING_PENDING: PendingTranscripts = { calls: [], savedFolder: null };

/** A change of the file of some call, or of the call itself. */
const ofCalls = (change: DataChanged) =>
  change.entity === "transcriptExport" || change.entity === "call";

const exportStore = createSyncedStores((callId) => {
  const read = TranscriptExportData.use((data) => data.get(callId));
  return {
    empty: NO_EXPORT,
    live: inTauri,
    onChange: (change) =>
      ofCalls(change) && change.id === callId
        ? { update: Effect.map(read, (view) => () => view) }
        : undefined,
    read,
    runtime: appRuntime,
    seed: () => NO_EXPORT,
  };
});

const readPending = TranscriptExportData.use((data) => data.pending);

const pendingStore = createSyncedStore({
  empty: NOTHING_PENDING,
  live: inTauri,
  // A deleted project takes its calls with it; its name titles the others.
  onChange: (change) =>
    ofCalls(change) || change.entity === "project"
      ? { update: Effect.map(readPending, (pending) => () => pending) }
      : undefined,
  read: readPending,
  runtime: appRuntime,
  seed: () => NOTHING_PENDING,
});

const readFolder = TranscriptExportData.use((data) => data.folder);

const folderStore = createSyncedStore<
  TranscriptFolder | null,
  TranscriptExportData
>({
  empty: null,
  live: inTauri,
  onChange: (change) =>
    change.entity === "settings"
      ? { update: Effect.map(readFolder, (folder) => () => folder) }
      : undefined,
  read: readFolder,
  runtime: appRuntime,
  seed: () => null,
});

/* ------------------------------------------------------------- Progress */

const PERCENT = 100;

/** The second pass of the recordings that sent one, 0–100, by id. */
export type RefineProgress = Readonly<Record<string, number>>;

const NO_PROGRESS: RefineProgress = {};
const progressStore = createStore<RefineProgress>(NO_PROGRESS);

function onRefine({ progress, recordingId, state }: TranscriptRefine) {
  progressStore.set((current) => {
    const { [recordingId]: _ended, ...others } = current;
    return state === "failed"
      ? others
      : {
          ...others,
          // Until the recordings are read again it counts as refined.
          [recordingId]: state === "done" ? PERCENT : progress,
        };
  });
}

/** Browser: what the mock exporter writes by itself shows in the stores. */
const followMockExporter = DataEvents.use((events) =>
  Stream.runForEach(events.changes, (change) =>
    Effect.sync(() => {
      if (
        change.entity === "transcriptExport" ||
        change.entity === "transcript"
      ) {
        refreshMockStores();
      }
    })
  )
).pipe(Effect.ignore);

const followRefining = TranscriptExportData.use((data) =>
  Stream.runForEach(data.refining, (refine) =>
    Effect.sync(() => onRefine(refine))
  )
).pipe(Effect.ignore);

let followers = 0;
let stopFollowing: (() => void) | undefined;

function subscribeToProgress(listener: () => void) {
  const unsubscribe = progressStore.subscribe(listener);
  followers += 1;
  stopFollowing ??= runCancelable(
    inTauri
      ? followRefining
      : Effect.all([followRefining, followMockExporter], {
          concurrency: "unbounded",
          discard: true,
        })
  );
  return () => {
    unsubscribe();
    followers -= 1;
    if (followers === 0) {
      stopFollowing?.();
      stopFollowing = undefined;
      // A pass may end while nobody looks: its last percent would stay.
      progressStore.set(NO_PROGRESS);
    }
  };
}

/** The second passes heard of while something follows them. */
export function useRefineProgress(): RefineProgress {
  return useSyncExternalStore(
    subscribeToProgress,
    progressStore.get,
    () => NO_PROGRESS
  );
}

/**
 * How far the second pass of a call is: the average over its recordings, a
 * refined one counts as 100, one that has not started as 0. `null` while no
 * pass was heard of (waiting for its turn, no speech model).
 */
export function refinePercent(
  recordings: readonly { readonly id: string; readonly refined: boolean }[],
  progress: RefineProgress
): number | null {
  const heard = recordings.some(
    ({ id, refined }) => !refined && progress[id] !== undefined
  );
  if (!heard) {
    return null;
  }
  const sum = recordings.reduce(
    (total, { id, refined }) =>
      total + (refined ? PERCENT : (progress[id] ?? 0)),
    0
  );
  return Math.round(sum / recordings.length);
}

/* ---------------------------------------------------------------- Reads */

/** Whether the transcript of a call can be saved, and its file. */
export function useTranscriptExport(
  callId: string | null | undefined
): Synced<TranscriptExport> {
  return useSyncedState(callId ? exportStore(callId) : undefined, NONE);
}

/** The calls the autosave has not saved yet, for the card. */
export function usePendingTranscripts(): Synced<PendingTranscripts> {
  return pendingStore.useState();
}

/** The folder of the settings; `null` until it is read. */
export function useTranscriptFolder(): TranscriptFolder | null {
  return folderStore.use();
}

/** Every file the autosave writes while subscribed. */
export function subscribeToSavedTranscripts(
  onSaved: (saved: TranscriptSaved) => void
): () => void {
  return runCancelable(
    TranscriptExportData.use((data) =>
      Stream.runForEach(data.saved, (saved) =>
        Effect.sync(() => onSaved(saved))
      )
    ).pipe(Effect.ignore)
  );
}

/* -------------------------------------------------------------- Actions */

/** Runs a question to the system; `undefined` and a toast when it failed. */
async function ask<A>(
  effect: Effect.Effect<A, BackendError, AppServices>,
  title: string
): Promise<A | undefined> {
  const exit = await appRuntime.runPromiseExit(effect);
  if (Exit.isSuccess(exit)) {
    return exit.value;
  }
  toast.add({
    description: backendErrorOf(exit).message,
    title,
    type: "error",
  });
}

const SAVE_FAILED = "Расшифровка не сохранилась";

/**
 * «Сохранить в файл»: the system save dialog, then the file. A closed
 * dialog changes nothing; a failure is a toast.
 */
export async function saveTranscript(callId: string) {
  const path = await ask(
    TranscriptExportData.use((data) =>
      Effect.flatMap(data.prepare(callId), data.pickFile)
    ),
    SAVE_FAILED
  );
  if (path) {
    await exportStore(callId).mutate(
      TranscriptExportData.use((data) => data.save(callId, path)),
      { error: SAVE_FAILED }
    );
  }
}

/** «Повторить»: the autosave tries again, into the folder chosen now. */
export function retryTranscript(callId: string) {
  return pendingStore.mutate(
    TranscriptExportData.use((data) => data.retry(callId)),
    { error: SAVE_FAILED }
  );
}

/** «Сделать точную транскрибацию»: the second pass runs again. */
export function refineTranscript(callId: string) {
  return exportStore(callId).mutate(
    TranscriptExportData.use((data) => data.refineRetry(callId)),
    { error: "Не получилось начать точную транскрибацию" }
  );
}

/** «Показать в Finder» of a saved file. */
export async function revealTranscript(callId: string, path: string) {
  await ask(
    SettingsBackend.use((backend) => backend.revealInFinder(path)),
    "Не получилось показать файл"
  );
  // The file may be gone since the state was read.
  await exportStore(callId).refresh();
}

/** «Показать в Finder» of the folder. */
export async function revealTranscriptFolder(path: string) {
  await ask(
    SettingsBackend.use((backend) => backend.revealInFinder(path)),
    "Не получилось открыть папку"
  );
  await folderStore.refresh();
}

/** «Изменить»: the folder dialog, then the setting. Closed: nothing. */
export async function changeTranscriptFolder() {
  const folder = await ask(
    TranscriptExportData.use((data) =>
      data.pickFolder(folderStore.get()?.path ?? null)
    ),
    "Не получилось выбрать папку"
  );
  if (folder) {
    await updateSettings({ transcriptFolder: folder });
    await folderStore.refresh();
  }
}

/** The card of the first autosave was closed: it doesn't show again. */
export function markAutosaveSeen() {
  if (!getSettings().transcriptAutosaveSeen) {
    updateSettings({ transcriptAutosaveSeen: true });
  }
}
