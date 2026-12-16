import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Context, Effect, Layer, PubSub, Stream } from "effect";

import {
  commands,
  events,
  type PendingTranscripts,
  type TranscriptExport,
  type TranscriptFolder,
  type TranscriptRefine,
  type TranscriptSaved,
  type TranscriptSaveTarget,
} from "@/bindings";
import { BackendError, call, listen } from "@/effect/tauri";
import { pad2 } from "@/lib/clock";

import { compareIds, invalid, MockDatabase, notFound } from "./mock-database";
import {
  autosaveOn,
  availabilityOf,
  type MockTranscriptExport,
  recordingsOf,
} from "./mock-transcripts";

/*
 * The file of a call's refined transcript (transcript-export design.md,
 * decisions 8, 9 and 12). Rust saves it by itself after the call; the
 * windows read what became of it (`get`, `pending`), save it by hand
 * (`prepare` → `pickFile` → `save`), try a failed autosave again (`retry`)
 * and run a failed second pass again (`refineRetry`).
 *
 * `refining` is the progress of every recording's second pass, `saved` a
 * file the autosave wrote («Повторить» included). Everything else comes as
 * `DataChanged` of `transcriptExport`, whose `id` is the call.
 *
 * `layerMock` plays the second pass on a timer and then the autosave, over
 * the mock database, and writes no file. A folder of another disk
 * (`/Volumes/…`) isn't connected at the first try, so the browser shows the
 * error and «Повторить» too.
 */
export class TranscriptExportData extends Context.Service<
  TranscriptExportData,
  {
    /** Whether a call's transcript can be saved, and its file. */
    readonly get: (
      callId: string
    ) => Effect.Effect<TranscriptExport, BackendError>;
    /** The calls the autosave has not saved yet, newest first. */
    readonly pending: Effect.Effect<PendingTranscripts, BackendError>;
    /** The folder and the free name for the save dialog. */
    readonly prepare: (
      callId: string
    ) => Effect.Effect<TranscriptSaveTarget, BackendError>;
    /** The system save dialog; `null` when it was closed. */
    readonly pickFile: (
      target: TranscriptSaveTarget
    ) => Effect.Effect<string | null, BackendError>;
    /** Writes the refined transcript; where the file is. */
    readonly save: (
      callId: string,
      path: string
    ) => Effect.Effect<string, BackendError>;
    /** «Повторить»: a failed autosave, into the folder of the settings now. */
    readonly retry: (callId: string) => Effect.Effect<void, BackendError>;
    /** «Сделать точную транскрибацию». */
    readonly refineRetry: (callId: string) => Effect.Effect<void, BackendError>;
    /** The folder of the settings. */
    readonly folder: Effect.Effect<TranscriptFolder, BackendError>;
    /** The system folder dialog, opened at `current`; `null`: closed. */
    readonly pickFolder: (
      current: string | null
    ) => Effect.Effect<string | null, BackendError>;
    readonly refining: Stream.Stream<TranscriptRefine, BackendError>;
    readonly saved: Stream.Stream<TranscriptSaved, BackendError>;
  }
>()("grill/data/services/TranscriptExportData") {
  static readonly layerTauri = Layer.succeed(TranscriptExportData, {
    folder: call(() => commands.transcriptFolderGet()),
    get: (callId) => call(() => commands.transcriptExportGet(callId)),
    pending: call(() => commands.transcriptExportsPending()),
    pickFile: ({ fileName, folder }) =>
      dialog(() =>
        saveDialog({
          // A name alone opens the dialog where the system puts it.
          defaultPath: folder === null ? fileName : joined(folder, fileName),
          filters: [{ extensions: ["md"], name: "Markdown" }],
          title: "Сохранить расшифровку",
        })
      ),
    pickFolder: (current) =>
      dialog(() =>
        open({
          canCreateDirectories: true,
          directory: true,
          multiple: false,
          title: "Папка расшифровок",
          ...(current === null ? {} : { defaultPath: current }),
        })
      ),
    prepare: (callId) => call(() => commands.transcriptExportPrepare(callId)),
    refineRetry: (callId) =>
      Effect.asVoid(call(() => commands.transcriptRefineRetry(callId))),
    refining: listen(events.transcriptRefine),
    retry: (callId) =>
      Effect.asVoid(call(() => commands.transcriptExportRetry(callId))),
    save: (callId, path) =>
      call(() => commands.transcriptExportSave(callId, path)),
    saved: listen(events.transcriptSaved),
  });

  static readonly layerMock = Layer.effect(
    TranscriptExportData,
    Effect.gen(function* () {
      const database = yield* MockDatabase;
      const { tables } = database;
      const refining = yield* PubSub.unbounded<TranscriptRefine>();
      const saved = yield* PubSub.unbounded<TranscriptSaved>();
      /** Recordings whose second pass plays now. */
      const running = new Set<string>();
      /** Calls whose file waited for a disk that was not there. */
      const refused = new Set<string>();

      const stored = Effect.fnUntraced(function* (callId: string) {
        const found = tables.calls.get(callId);
        if (!found) {
          return yield* notFound(`Звонок ${callId} не найден`);
        }
        return found;
      });

      /** The call's title, or its project's name without one. */
      const titleOf = (callId: string) => {
        const found = tables.calls.get(callId);
        return (
          found?.title.trim() ||
          tables.summaries.get(callId)?.title.trim() ||
          projectOf(callId)
        );
      };
      const projectOf = (callId: string) => {
        const projectId = tables.calls.get(callId)?.projectId;
        return tables.projects.get(projectId ?? "")?.name ?? NO_PROJECT;
      };

      const folderNow = () => {
        const chosen = tables.settings.get("transcriptFolder");
        return typeof chosen === "string" ? chosen : MOCK_DEFAULT_FOLDER;
      };

      /** The name of the call's file, free among the mock's files. */
      const freeName = (callId: string, folder: string) => {
        const found = tables.calls.get(callId);
        const started = new Date(found?.startedAt ?? found?.createdAt ?? 0);
        const title = titleOf(callId);
        const project = projectOf(callId);
        const stem = [
          `${fileTime(started)} ${clean(project)}`,
          ...(title === project ? [] : [clean(title)]),
        ].join(" — ");
        const taken = new Set(
          [...tables.transcriptExports.values()].flatMap((row) =>
            row.path !== null && row.fileExists ? [row.path] : []
          )
        );
        let name = `${stem}.md`;
        for (let copy = 2; taken.has(`${folder}/${name}`); copy += 1) {
          name = `${stem} (${copy}).md`;
        }
        return name;
      };

      const changed = (callId: string) =>
        database.emit(
          "transcriptExport",
          callId,
          tables.calls.get(callId)?.projectId ?? null,
          "updated"
        );

      const write = Effect.fnUntraced(function* (
        callId: string,
        row: MockTranscriptExport
      ) {
        tables.transcriptExports.set(callId, row);
        yield* changed(callId);
      });

      /** The autosave of one waiting call, as the Rust exporter's. */
      const settle = Effect.fnUntraced(function* (callId: string) {
        const row = tables.transcriptExports.get(callId);
        if (row?.state !== "waiting") {
          return;
        }
        const { kind } = availabilityOf(tables, callId);
        if (kind === "notReady" || kind === "refineFailed") {
          return;
        }
        if (kind === "unavailable" || !autosaveOn(tables)) {
          tables.transcriptExports.delete(callId);
          yield* changed(callId);
          return;
        }
        const folder = folderNow();
        if (folder.startsWith(OTHER_DISK) && !refused.has(callId)) {
          refused.add(callId);
          yield* write(callId, {
            ...row,
            error: `Папка ${folder} не найдена`,
            state: "failed",
          });
          return;
        }
        refused.delete(callId);
        const path = `${folder}/${freeName(callId, folder)}`;
        const { now } = yield* database.stamp;
        yield* write(callId, {
          auto: true,
          error: null,
          fileExists: true,
          path,
          savedAt: now,
          state: "saved",
        });
        yield* PubSub.publish(saved, { callId, path, title: titleOf(callId) });
      });

      const setPass = (recordingId: string, state: "refined" | "refining") =>
        Effect.gen(function* () {
          const item = tables.recordings.get(recordingId);
          if (!item) {
            return;
          }
          tables.recordings.set(recordingId, {
            ...item,
            recording: { ...item.recording, transcriptState: state },
          });
          const projectId = tables.calls.get(item.callId)?.projectId ?? null;
          yield* database.emit("transcript", recordingId, projectId, "updated");
        });

      const progressed = (
        recordingId: string,
        progress: number,
        state: TranscriptRefine["state"]
      ) => PubSub.publish(refining, { progress, recordingId, state });

      /** The second pass of a recording, then what became of its call. */
      const refine = Effect.fnUntraced(function* (
        callId: string,
        recordingId: string
      ) {
        yield* setPass(recordingId, "refining");
        for (let step = 0; step < MOCK_REFINE_STEPS; step += 1) {
          yield* progressed(
            recordingId,
            Math.round((step / MOCK_REFINE_STEPS) * PERCENT),
            "refining"
          );
          yield* Effect.sleep(MOCK_REFINE_STEP_MS);
        }
        running.delete(recordingId);
        if (tables.recordings.get(recordingId)?.recording.audioDeleted) {
          return;
        }
        yield* setPass(recordingId, "refined");
        yield* progressed(recordingId, PERCENT, "done");
        yield* changed(callId);
      });

      /** Starts the passes the call waits for, then looks at its file. */
      const look = Effect.fnUntraced(function* (callId: string) {
        for (const recording of recordingsOf(tables, callId)) {
          if (
            recording.transcriptState === "live" &&
            !recording.audioDeleted &&
            !running.has(recording.id)
          ) {
            running.add(recording.id);
            yield* Effect.forkDetach(refine(callId, recording.id));
          }
        }
        yield* settle(callId);
      });

      // The exporter: like Rust's, it only ever looks at what is stored.
      yield* database.changes.pipe(
        Stream.runForEach((change) =>
          change.entity === "transcriptExport" || change.entity === "call"
            ? look(change.id)
            : Effect.void
        ),
        Effect.forkScoped({ startImmediately: true })
      );

      const get = Effect.fnUntraced(function* (callId: string) {
        yield* stored(callId);
        const row = tables.transcriptExports.get(callId);
        return {
          availability: availabilityOf(tables, callId),
          error: row?.error ?? null,
          fileExists: row?.fileExists ?? false,
          path: row?.path ?? null,
          savedAt: row?.savedAt ?? null,
          state: row?.state ?? null,
        } satisfies TranscriptExport;
      });

      const pending = Effect.sync((): PendingTranscripts => {
        const startOf = (callId: string) => {
          const found = tables.calls.get(callId);
          return found?.startedAt ?? found?.createdAt ?? 0;
        };
        const rows = [...tables.transcriptExports];
        const [last] = rows
          .flatMap(([, row]) => (row.auto && row.path !== null ? [row] : []))
          .sort((a, b) => (b.savedAt ?? 0) - (a.savedAt ?? 0));
        return {
          calls: rows
            .filter(([, row]) => row.state !== "saved")
            .sort(([a], [b]) => startOf(b) - startOf(a) || compareIds(b, a))
            .map(([callId, row]) => ({
              availability: availabilityOf(tables, callId),
              callId,
              error: row.error,
              recordings: recordingsOf(tables, callId).map((recording) => ({
                id: recording.id,
                refined: recording.transcriptState === "refined",
              })),
              state: row.state,
              title: titleOf(callId),
            })),
          savedFolder: last?.path ? short(folderOf(last.path)) : null,
        };
      });

      const prepare = Effect.fnUntraced(function* (callId: string) {
        yield* stored(callId);
        const folder = folderNow();
        return { fileName: freeName(callId, folder), folder };
      });

      const save = Effect.fnUntraced(function* (callId: string, path: string) {
        yield* stored(callId);
        if (availabilityOf(tables, callId).kind !== "ready") {
          return yield* invalid("Точной расшифровки этого звонка ещё нет");
        }
        const { now } = yield* database.stamp;
        yield* write(callId, {
          auto: false,
          error: null,
          fileExists: true,
          path,
          savedAt: now,
          state: "saved",
        });
        return path;
      });

      const retry = Effect.fnUntraced(function* (callId: string) {
        const row = tables.transcriptExports.get(callId);
        if (row?.state === "failed") {
          yield* write(callId, { ...row, error: null, state: "waiting" });
        }
      });

      const refineRetry = Effect.fnUntraced(function* (callId: string) {
        const found = yield* stored(callId);
        if (found.status !== "finished") {
          return yield* invalid("Звонок ещё не завершён");
        }
        const missed = recordingsOf(tables, callId).filter(
          ({ transcriptState }) =>
            transcriptState === "failed" || transcriptState === "skipped"
        );
        const again = missed.filter(
          (recording) =>
            !(recording.audioDeleted || recording.transcriptDeleted)
        );
        if (again.length === 0 && missed.length > 0) {
          return yield* invalid(
            "Аудио или расшифровка удалены: точную расшифровку не сделать"
          );
        }
        for (const recording of again) {
          tables.recordings.set(recording.id, {
            callId,
            recording: { ...recording, transcriptState: "live" },
          });
        }
        if (again.length > 0) {
          yield* changed(callId);
        }
      });

      return TranscriptExportData.of({
        folder: Effect.sync(() => ({
          exists: true,
          isDefault: folderNow() === MOCK_DEFAULT_FOLDER,
          path: folderNow(),
        })),
        get,
        pending,
        pickFile: ({ fileName, folder }) =>
          Effect.succeed(`${folder ?? MOCK_HOME}/${fileName}`),
        pickFolder: () => Effect.succeed(MOCK_PICKED_FOLDER),
        prepare,
        refineRetry,
        refining: Stream.fromPubSub(refining),
        retry,
        save,
        saved: Stream.fromPubSub(saved),
      });
    })
  );
}

const PERCENT = 100;
/** The second pass of the mock: four steps of half a second. */
export const MOCK_REFINE_STEPS = 4;
export const MOCK_REFINE_STEP_MS = 500;

const MOCK_HOME = "/Users/dima";
export const MOCK_DEFAULT_FOLDER = `${MOCK_HOME}/Grill/Transcripts`;
const OTHER_DISK = "/Volumes/";
/** What the mock's folder dialog picks. */
export const MOCK_PICKED_FOLDER = `${OTHER_DISK}Архив/Расшифровки`;
/** In the file name of a call without a project. */
const NO_PROJECT = "Без проекта";

/** Runs a system dialog; it answers `null` when it was closed. */
const dialog = (ask: () => Promise<string | null>) =>
  Effect.tryPromise({
    catch: (cause) =>
      new BackendError({
        kind: "Transport",
        message: cause instanceof Error ? cause.message : String(cause),
      }),
    try: ask,
  });

const WINDOWS_PATH = /^(?:[a-z]:|\\\\)/iu;

/** A file in a folder, with the separator of the folder's system. */
function joined(folder: string, fileName: string) {
  const separator = WINDOWS_PATH.test(folder) ? "\\" : "/";
  return folder.endsWith(separator)
    ? `${folder}${fileName}`
    : `${folder}${separator}${fileName}`;
}

const folderOf = (path: string) => path.slice(0, path.lastIndexOf("/"));

const short = (folder: string) =>
  folder.startsWith(`${MOCK_HOME}/`)
    ? `~${folder.slice(MOCK_HOME.length)}`
    : folder;

const FORBIDDEN_IN_NAMES = /[<>:"/\\|?*]/gu;
const clean = (text: string) => text.replaceAll(FORBIDDEN_IN_NAMES, "").trim();

/** `2026-12-16 14-05`. */
function fileTime(date: Date) {
  const day = [
    date.getFullYear(),
    pad2(date.getMonth() + 1),
    pad2(date.getDate()),
  ].join("-");
  return `${day} ${pad2(date.getHours())}-${pad2(date.getMinutes())}`;
}
