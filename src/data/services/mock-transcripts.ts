import type {
  CallRecording,
  ExportState,
  TranscriptAvailability,
  UnavailableReason,
} from "@/bindings";

import { compareIds, type MockTables } from "./mock-database";

/*
 * The rules of the transcripts' files over the mock database, as Rust has
 * them (transcript-export design.md, decisions 1 and 3): which calls wait
 * for the autosave and whether a refined transcript can be saved. Shared by
 * the service (`./transcript-exports.ts`), the history's rows and the end
 * of a call.
 */

/** A row of `transcript_exports`, and whether its file is "on the disk". */
export interface MockTranscriptExport {
  /** Saved by itself, not from the page «Расшифровка». */
  readonly auto: boolean;
  readonly error: string | null;
  readonly fileExists: boolean;
  readonly path: string | null;
  readonly savedAt: number | null;
  readonly state: ExportState;
}

const WAITING: MockTranscriptExport = {
  auto: true,
  error: null,
  fileExists: false,
  path: null,
  savedAt: null,
  state: "waiting",
};

/** The recordings of a call in the order they started. */
export function recordingsOf(
  tables: MockTables,
  callId: string
): CallRecording[] {
  return [...tables.recordings.values()]
    .filter((item) => item.callId === callId)
    .map((item) => item.recording)
    .sort((a, b) => a.startedAt - b.startedAt || compareIds(a.id, b.id));
}

const unavailable = (reason: UnavailableReason): TranscriptAvailability => ({
  kind: "unavailable",
  reason,
});

/** `availability` of Rust (`transcript_export/availability.rs`). */
export function availabilityOf(
  tables: MockTables,
  callId: string
): TranscriptAvailability {
  if (tables.calls.get(callId)?.status !== "finished") {
    return { kind: "notReady" };
  }
  const recordings = recordingsOf(tables, callId);
  if (recordings.length === 0) {
    return unavailable("noRecordings");
  }
  if (recordings.some((item) => item.transcriptDeleted)) {
    return unavailable("transcriptDeleted");
  }
  const unrefined = recordings.filter(
    (item) => item.transcriptState !== "refined"
  );
  if (unrefined.some((item) => item.audioDeleted)) {
    return unavailable("audioDeleted");
  }
  if (
    unrefined.some(
      ({ transcriptState }) =>
        transcriptState === "live" || transcriptState === "refining"
    )
  ) {
    return { kind: "notReady" };
  }
  if (unrefined.length > 0) {
    return { kind: "refineFailed" };
  }
  return recordings.some((item) => item.segments.length > 0)
    ? { kind: "ready" }
    : unavailable("noPhrases");
}

/** `settings::transcript_autosave`: on unless it was switched off. */
export function autosaveOn(tables: MockTables) {
  return tables.settings.get("transcriptAutosave") !== false;
}

/**
 * The call has just finished: its transcript waits to be saved, if the
 * autosave is on. A call that has a row keeps it. Whether it waits now.
 */
export function waitForTranscript(tables: MockTables, callId: string) {
  if (!autosaveOn(tables) || tables.transcriptExports.has(callId)) {
    return false;
  }
  tables.transcriptExports.set(callId, WAITING);
  return true;
}

/** The recordings with audio are to go through the second pass again. */
export function forgetSecondPass(tables: MockTables, callId: string) {
  for (const recording of recordingsOf(tables, callId)) {
    if (!recording.audioDeleted) {
      tables.recordings.set(recording.id, {
        callId,
        recording: { ...recording, transcriptState: "live" },
      });
    }
  }
}

/** «Расшифровка не сохранена» of the history (`CallOverview.exportFailed`). */
export function exportFailed(tables: MockTables, callId: string) {
  const row = tables.transcriptExports.get(callId);
  return (
    row?.state === "failed" ||
    (row?.state === "waiting" &&
      availabilityOf(tables, callId).kind === "refineFailed")
  );
}
