import type {
  CallRecording,
  TranscriptExport,
  UnavailableReason,
} from "@/bindings";
import { type RefineProgress, refinePercent } from "@/data/transcript-exports";
import { dayAndTime } from "@/lib/clock";

/*
 * What the card «Файл расшифровки» says about a call's file (transcript-
 * export design.md, decisions 3 and 11): one state out of whether the
 * refined transcript is there, the autosave's row and the second pass.
 */

export type TranscriptFileState =
  /** The second pass is ahead or runs; `null`: no percent to show yet. */
  | { readonly kind: "refining"; readonly percent: number | null }
  /** The autosave is about to write it. */
  | { readonly kind: "saving" }
  /** Refined, no file yet. */
  | { readonly kind: "ready" }
  | {
      /** The refined transcript is still in Grill: it can be saved again. */
      readonly canSave: boolean;
      readonly kind: "saved";
      /** The file is not at `path` any more. */
      readonly missing: boolean;
      readonly path: string;
      /** «16 декабря, 14:50». */
      readonly savedAt: string;
    }
  /** The autosave could not write it. */
  | { readonly error: string; readonly kind: "failed" }
  | {
      /** The second pass was tried; otherwise it was never made. */
      readonly kind: "refineFailed";
      readonly tried: boolean;
    }
  | { readonly kind: "unavailable"; readonly reason: UnavailableReason };

/** The recordings as the percent of the second pass counts them. */
export const refineParts = (recordings: readonly CallRecording[]) =>
  recordings.map(({ id, transcriptState }) => ({
    id,
    refined: transcriptState === "refined",
  }));

/** The state of the card. */
export function transcriptFileOf(
  file: TranscriptExport,
  recordings: readonly CallRecording[],
  progress: RefineProgress
): TranscriptFileState {
  const { availability, error, fileExists, path, savedAt, state } = file;
  if (state === "saved" && path !== null) {
    return {
      canSave: availability.kind === "ready",
      kind: "saved",
      missing: !fileExists,
      path,
      savedAt: dayAndTime(savedAt ?? 0),
    };
  }
  switch (availability.kind) {
    case "notReady":
      return {
        kind: "refining",
        percent: refinePercent(refineParts(recordings), progress),
      };
    case "refineFailed":
      return {
        kind: "refineFailed",
        tried: recordings.some((item) => item.transcriptState === "failed"),
      };
    case "unavailable":
      return { kind: "unavailable", reason: availability.reason };
    default:
  }
  if (state === "failed") {
    return { error: error ?? "Файл не записался", kind: "failed" };
  }
  return { kind: state === "waiting" ? "saving" : "ready" };
}

/**
 * Whether deleting the audio now takes the refined transcript away: some
 * recording still needs its second pass.
 */
export function losesRefined(recordings: readonly CallRecording[]) {
  return recordings.some(
    (item) =>
      item.transcriptState !== "refined" &&
      !item.audioDeleted &&
      !item.transcriptDeleted
  );
}
