"use client";

import { levelBarHeight } from "@grill/ui/recording-indicator";
import { Effect, Stream } from "effect";
import { useSyncExternalStore } from "react";

import { runCancelable } from "@/effect/runtime";

import {
  type ChannelState,
  type MicActivity,
  mockMicActivity,
  RecordingBackend,
  type RecordingLevels,
  type RecordingStatus,
} from "./backend";

/*
 * React-facing side of the recorder (`./backend.ts`). The call records
 * through the call session (`src/data/call-session.ts`), so this is:
 * - subscribeToMicActivity / useMicApp: who holds the microphone;
 * - useRecordingWarning / useRecordingLevel: a channel's trouble and the
 *   live levels, for the recording indicators (`./live-indicator.tsx`);
 * - releaseMicDemo: the browser demo's meeting app lets the mic go.
 */

export type { MicActivity, RecordingInput, RecordingLevels } from "./backend";

/* ------------------------------------------------------- Microphone use */

/**
 * Calls `onChange` with every change of who holds the microphone; the
 * returned function stops (call it on unmount). The state at subscribe
 * time is not reported: only what happens while the screen is up.
 */
export function subscribeToMicActivity(
  onChange: (activity: MicActivity) => void
): () => void {
  return runCancelable(
    RecordingBackend.use((recorder) =>
      Stream.runForEach(recorder.micActivity, (activity) =>
        Effect.sync(() => onChange(activity))
      )
    ).pipe(Effect.catch(() => Effect.void))
  );
}

interface SharedFeed<T> {
  get: () => T;
  initial: T;
  subscribe: (listener: () => void) => () => void;
}

/**
 * One shared subscription per window for a value many components read:
 * it starts with the first reader and stops after the last one.
 */
function sharedFeed<T>(
  initial: T,
  start: (set: (value: T) => void) => () => void
): SharedFeed<T> {
  let value = initial;
  let stop: (() => void) | null = null;
  const listeners = new Set<() => void>();
  const set = (next: T) => {
    value = next;
    for (const listener of listeners) {
      listener();
    }
  };
  return {
    get: () => value,
    initial,
    subscribe: (listener) => {
      listeners.add(listener);
      stop ??= start(set);
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          stop?.();
          stop = null;
          value = initial;
        }
      };
    },
  };
}

/** The value of a shared feed; the prerender sees its initial one. */
function useSharedFeed<T>(feed: SharedFeed<T>): T {
  return useSyncExternalStore(feed.subscribe, feed.get, () => feed.initial);
}

const micAppFeed = sharedFeed<string | null>(null, (set) =>
  runCancelable(
    RecordingBackend.use((recorder) =>
      Stream.runForEach(recorder.watchMicActivity, (activity) =>
        Effect.sync(() => {
          if (activity.app) {
            set(activity.app);
          }
        })
      )
    ).pipe(Effect.catch(() => Effect.void))
  )
);

/** The app holding the microphone now (or holding it last), as it changes. */
export function useMicApp(): string | null {
  return useSharedFeed(micAppFeed);
}

/** Browser demo: the meeting app lets the microphone go. */
export function releaseMicDemo() {
  mockMicActivity.release();
}

/* --------------------------------------------------------------- Signal */

/** What the recording indicators draw besides the time. */
interface RecordingSignal {
  /** null before the first reading or when nothing is recorded. */
  level: RecordingLevels | null;
  /** A channel that doesn't capture as it should, said in words. */
  warning: string | null;
}

const NO_SIGNAL: RecordingSignal = { level: null, warning: null };

const ME_WARNINGS: Partial<Record<ChannelState, string>> = {
  noAccess: "Нет доступа к микрофону",
  noDevice: "Микрофон не найден",
  reconnecting: "Микрофон переподключается",
};

const OTHERS_WARNINGS: Partial<Record<ChannelState, string>> = {
  noAccess: "Нет доступа к звуку собеседников",
  noDevice: "Звук собеседников не найден",
  reconnecting: "Звук собеседников переподключается",
  silentUnknownAccess: "Собеседников не слышно: проверьте доступ к звуку",
};

/** The channels' trouble in words; null when both capture. */
export function recordingWarning(status: RecordingStatus): string | null {
  if (status.id === null) {
    return null;
  }
  const parts = [
    ME_WARNINGS[status.channels.me],
    OTHERS_WARNINGS[status.channels.others],
  ].filter((part): part is string => part !== undefined);
  return parts.length > 0 ? parts.join(". ") : null;
}

/** Whether both levels draw the same bars, so the change can be skipped. */
function sameBars(shown: RecordingLevels | null, next: RecordingLevels) {
  return (
    shown !== null &&
    levelBarHeight(shown.me) === levelBarHeight(next.me) &&
    levelBarHeight(shown.others) === levelBarHeight(next.others)
  );
}

/**
 * Runs `start` while the window is shown and stops it while it is hidden
 * (the overlay toggled off, the main window closed to the tray): a hidden
 * window takes no levels, and Rust sends them only to windows listening.
 */
function whileVisible(start: () => () => void): () => void {
  if (typeof document === "undefined") {
    return start();
  }
  let stop: (() => void) | null = null;
  const sync = () => {
    if (document.visibilityState === "hidden") {
      stop?.();
      stop = null;
      return;
    }
    stop ??= start();
  };
  sync();
  document.addEventListener("visibilitychange", sync);
  return () => {
    document.removeEventListener("visibilitychange", sync);
    stop?.();
    stop = null;
  };
}

/*
 * The status at once, then its changes; the levels (~10 Hz) while the
 * window is visible, only those that draw other bars. A hidden window keeps
 * the last level until it shows again and the next one comes.
 */
const signalFeed = sharedFeed<RecordingSignal>(NO_SIGNAL, (set) => {
  let signal = NO_SIGNAL;
  let recording = false;
  const update = (next: RecordingSignal) => {
    signal = next;
    set(next);
  };
  const stopStatus = runCancelable(
    RecordingBackend.use((recorder) =>
      Stream.runForEach(recorder.watchStatus, (status) =>
        Effect.sync(() => {
          recording = status.id !== null;
          update({
            level: recording ? signal.level : null,
            warning: recordingWarning(status),
          });
        })
      )
    ).pipe(Effect.catch(() => Effect.void))
  );
  const stopLevels = whileVisible(() =>
    runCancelable(
      RecordingBackend.use((recorder) =>
        Stream.runForEach(recorder.levels, (level) =>
          Effect.sync(() => {
            if (recording && !sameBars(signal.level, level)) {
              update({ ...signal, level });
            }
          })
        )
      ).pipe(Effect.catch(() => Effect.void))
    )
  );
  return () => {
    stopLevels();
    stopStatus();
  };
});

const warningOf = () => signalFeed.get().warning;
const levelOf = () => signalFeed.get().level;
const noLevel = () => null;
const notSubscribed = () => () => undefined;

/**
 * The channels' warning (null when both capture). It changes with the
 * status only: the levels don't redraw the component reading it.
 */
export function useRecordingWarning(): string | null {
  return useSyncExternalStore(signalFeed.subscribe, warningOf, () => null);
}

/**
 * The live levels of "Я" and "Остальные"; null while nothing is recorded.
 * They change up to 10 times a second: read them in the indicator itself
 * (`LiveRecordingIndicator`), not in a screen. `enabled: false` reads none.
 */
export function useRecordingLevel(enabled = true): RecordingLevels | null {
  return useSyncExternalStore(
    enabled ? signalFeed.subscribe : notSubscribed,
    enabled ? levelOf : noLevel,
    noLevel
  );
}
