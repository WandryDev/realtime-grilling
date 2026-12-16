import { Toaster } from "@grill/ui/toast";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type {
  CallRecording,
  PendingTranscripts,
  TranscriptExport,
} from "@/bindings";

/*
 * The files of the transcripts in Tauri mode, over the fake IPC
 * (./helpers/fake-tauri.ts): the card «Файл расшифровки» of «Расшифровка»,
 * the warning of «Удалить запись», the toasts of the main window and
 * Settings → Приватность и хранение. Rust writes the files and decides
 * what can be saved; here a test says what it answers.
 */

const fake = await vi.hoisted(async () => {
  (globalThis as { isTauri?: boolean }).isTauri = true;
  const { createFakeTauri } = await import("./helpers/fake-tauri");
  return createFakeTauri();
});
const nav = vi.hoisted(() => ({ push: vi.fn() }));
const opener = vi.hoisted(() => ({
  revealItemInDir: vi.fn((_path: string) => Promise.resolve()),
}));

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: fake.invoke,
}));
vi.mock("@tauri-apps/api/event", () => ({
  emitTo: vi.fn(() => Promise.resolve()),
  listen: fake.listen,
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "main", listen: fake.listen }),
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(() => Promise.resolve()),
  revealItemInDir: opener.revealItemInDir,
}));

let search = new URLSearchParams();

vi.mock("next/navigation", () => ({
  usePathname: () => "/calls/transcript",
  useRouter: () => ({
    back: vi.fn(),
    prefetch: vi.fn(),
    push: nav.push,
    replace: vi.fn(),
  }),
  useSearchParams: () => search,
}));

const { fakeCall, fakeProject } = await import("./helpers/fake-tauri");
const { TranscriptPage } = await import(
  "@/features/post-call/pages/transcript-page"
);
const { TranscriptToast } = await import(
  "@/features/post-call/transcript-toast"
);
const { PrivacySection } = await import(
  "@/features/settings/pages/privacy-section"
);
const { getSettings, resetSettings, updateSettings } = await import(
  "@/data/settings"
);

const PROJECT = "019a0000-0000-7000-8000-000000000001";
const STARTED = new Date(2026, 11, 16, 14, 5, 0).getTime();
const SAVED_AT = new Date(2026, 11, 16, 14, 50, 0).getTime();
const FOLDER = "/Users/test/Grill/Transcripts";
const NAME = "2026-12-16 14-05 Обменник — Интеграция с CRM.md";
const PATH = `${FOLDER}/${NAME}`;
const DESKTOP = `/Users/test/Desktop/${NAME}`;
const NO_FOLDER = "Папка /Volumes/Архив не найдена";

const SAVE = { name: "Сохранить в файл" };
const REVEAL = { name: "Показать в Finder" };
const RETRY = { name: "Повторить" };
const REFINE = { name: "Сделать точную транскрибацию" };
const CLOSE = { name: "Закрыть" };
const LOST_WARNING = /Без аудио её не будет/u;
const CHECKING = /Проверяю, готова ли точная расшифровка/u;
const NOT_CHECKED = /Не удалось проверить/u;
const FILES_STAY = /останутся на диске/u;
const FILE_GONE = /Файл перемещён или удалён/u;
const NOT_DELETED = /Эти файлы Grill не удаляет/u;
const RETENTION_KEEPS = /тоже остаются на диске/u;
const FOLDER_GONE = /Этой папки нет/u;
const REFINING = /Уточняем расшифровку/u;

/**
 * A call of its own per test: the stores of a call live on between tests,
 * and the list of calls is read once.
 */
const CALLS = Array.from(
  { length: 40 },
  (_, index) =>
    `019a0000-0000-7000-8000-0000000002${String(index).padStart(2, "0")}`
);
let calls = 0;
function newCall() {
  const id = CALLS[calls] ?? "";
  calls += 1;
  return id;
}

const NO_FILE: TranscriptExport = {
  availability: { kind: "ready" },
  error: null,
  fileExists: false,
  path: null,
  savedAt: null,
  state: null,
};
const SAVED: TranscriptExport = {
  ...NO_FILE,
  fileExists: true,
  path: PATH,
  savedAt: SAVED_AT,
  state: "saved",
};

function recordingOf(
  id: string,
  part: Partial<CallRecording> = {}
): CallRecording {
  return {
    audioDeleted: false,
    durationMs: 60_000,
    endedAt: STARTED + 60_000,
    id,
    meBytes: 400_000,
    othersBytes: 600_000,
    pass: "refined",
    segments: [
      {
        callId: "",
        channel: "others",
        createdAt: 0,
        endMs: 2000,
        id: `${id}-s1`,
        pass: "refined",
        recordingId: id,
        startMs: 1000,
        text: "У нас amoCRM.",
        updatedAt: 0,
      },
    ],
    startedAt: STARTED,
    transcriptDeleted: false,
    transcriptState: "refined",
    ...part,
  };
}

let file: TranscriptExport = NO_FILE;
let recordings: CallRecording[] = [];
let pending: PendingTranscripts = { calls: [], savedFolder: null };

/** Rust changed the file of a call (or its second pass ended). */
const changed = (callId: string) =>
  act(() =>
    fake.dataChanged({
      change: "updated",
      entity: "transcriptExport",
      id: callId,
      projectId: PROJECT,
    })
  );

const refining = (recordingId: string, progress: number) =>
  act(() =>
    fake.emit("transcript-refine", { progress, recordingId, state: "refining" })
  );

const ran = (command: string) =>
  fake.invoked.filter((item) => item.command === command);

fake.db.projects.push(fakeProject(PROJECT, "Обменник"));
for (const id of CALLS) {
  fake.db.calls.push({
    ...fakeCall(id, PROJECT, "Интеграция с CRM"),
    endedAt: STARTED + 60_000,
    startedAt: STARTED,
  });
}

beforeEach(() => {
  resetSettings();
  fake.invoked.length = 0;
  fake.failures.clear();
  fake.answers.clear();
  nav.push.mockClear();
  opener.revealItemInDir.mockClear();
  file = NO_FILE;
  recordings = [];
  pending = { calls: [], savedFolder: null };
  fake.answers.set("call_transcript", () => recordings);
  fake.answers.set("call_questions", () => []);
  fake.answers.set("call_cards", () => ({
    cards: [],
    next: [],
    source: "live",
  }));
  fake.answers.set("summary_get", () => ({ building: null, summary: null }));
  fake.answers.set("proposals_list", () => []);
  fake.answers.set("recording_peaks", () => ({
    durationMs: 60_000,
    me: [0.2],
    others: [0.8],
  }));
  fake.answers.set("transcript_export_get", () => file);
  fake.answers.set("transcript_exports_pending", () => pending);
  fake.answers.set("transcript_export_prepare", () => ({
    fileName: NAME,
    folder: FOLDER,
  }));
});

describe("«Файл расшифровки»", () => {
  async function openCard(callId: string) {
    search = new URLSearchParams({ id: callId });
    render(
      <Toaster>
        <TranscriptPage />
      </Toaster>
    );
    const heading = await screen.findByRole("heading", {
      name: "Файл расшифровки",
    });
    return within(heading.parentElement as HTMLElement);
  }

  it("shows when and where the file was saved, and reveals it", async () => {
    const user = userEvent.setup();
    recordings = [recordingOf("r-saved")];
    file = SAVED;
    const card = await openCard(newCall());

    expect(card.getByText("Сохранено 16 декабря, 14:50")).toBeTruthy();
    expect(card.getByText(PATH)).toBeTruthy();
    expect(card.getByRole("button", SAVE)).toBeTruthy();
    await user.click(card.getByRole("button", REVEAL));
    expect(opener.revealItemInDir).toHaveBeenCalledWith(PATH);
  });

  it("says the file is gone from the disk and saves it again", async () => {
    recordings = [recordingOf("r-gone")];
    file = { ...SAVED, fileExists: false };
    const card = await openCard(newCall());

    expect(card.getByText(FILE_GONE)).toBeTruthy();
    expect(card.queryByRole("button", REVEAL)).toBeNull();
    expect(card.getByRole("button", SAVE)).toBeTruthy();
  });

  it("keeps the saved file once the transcript is deleted from Grill", async () => {
    recordings = [recordingOf("r-kept", { transcriptDeleted: true })];
    file = {
      ...SAVED,
      availability: { kind: "unavailable", reason: "transcriptDeleted" },
    };
    const card = await openCard(newCall());

    expect(card.getByRole("button", REVEAL)).toBeTruthy();
    expect(card.queryByRole("button", SAVE)).toBeNull();
  });

  it("offers nothing when the audio is gone before the second pass", async () => {
    recordings = [
      recordingOf("r-lost", { audioDeleted: true, transcriptState: "skipped" }),
    ];
    file = {
      ...NO_FILE,
      availability: { kind: "unavailable", reason: "audioDeleted" },
    };
    const card = await openCard(newCall());

    expect(
      card.getByText("Точной расшифровки нет, аудио удалено")
    ).toBeTruthy();
    expect(card.queryByRole("button")).toBeNull();
  });

  it("runs a failed second pass again, with its percent, then saves by hand", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [
      recordingOf("r-again-1"),
      recordingOf("r-again-2", { pass: "live", transcriptState: "failed" }),
    ];
    file = { ...NO_FILE, availability: { kind: "refineFailed" } };
    fake.answers.set("transcript_refine_retry", () => {
      recordings = recordings.map((item) =>
        item.transcriptState === "failed"
          ? { ...item, transcriptState: "refining" }
          : item
      );
      file = { ...NO_FILE, availability: { kind: "notReady" } };
      changed(callId);
      return null;
    });
    const card = await openCard(callId);

    expect(card.getByText("Уточнить расшифровку не получилось")).toBeTruthy();
    expect(card.queryByRole("button", SAVE)).toBeNull();
    await user.click(card.getByRole("button", REFINE));
    expect(
      await card.findByText("Точная расшифровка ещё не готова")
    ).toBeTruthy();
    refining("r-again-2", 43);
    expect(await card.findByText("Уточняем расшифровку, 72 %")).toBeTruthy();

    recordings = recordings.map((item) => ({
      ...item,
      transcriptState: "refined",
    }));
    file = NO_FILE;
    changed(callId);
    expect(await card.findByRole("button", SAVE)).toBeTruthy();
  });

  it("offers the second pass again after it failed again", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [
      recordingOf("r-twice", { pass: "live", transcriptState: "failed" }),
    ];
    const failed: TranscriptExport = {
      ...NO_FILE,
      availability: { kind: "refineFailed" },
    };
    file = failed;
    fake.answers.set("transcript_refine_retry", () => {
      file = { ...NO_FILE, availability: { kind: "notReady" } };
      changed(callId);
      return null;
    });
    const card = await openCard(callId);
    await user.click(card.getByRole("button", REFINE));
    refining("r-twice", 10);
    expect(await card.findByText("Уточняем расшифровку, 10 %")).toBeTruthy();

    file = failed;
    act(() =>
      fake.emit("transcript-refine", {
        progress: 10,
        recordingId: "r-twice",
        state: "failed",
      })
    );
    changed(callId);
    expect(
      await card.findByText("Уточнить расшифровку не получилось")
    ).toBeTruthy();
    expect(card.getByRole("button", REFINE)).toBeTruthy();
    expect(screen.getByText("У нас amoCRM.")).toBeTruthy();
  });

  it("saves where the dialog says, and shows the new file", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [recordingOf("r-manual")];
    let offered: unknown;
    fake.answers.set("plugin:dialog|save", (args) => {
      offered = args;
      return DESKTOP;
    });
    fake.answers.set("transcript_export_save", (args) => {
      file = { ...SAVED, path: String(args.path) };
      changed(callId);
      return args.path;
    });
    const card = await openCard(callId);
    await user.click(card.getByRole("button", SAVE));

    expect(await card.findByText(DESKTOP)).toBeTruthy();
    expect(offered).toMatchObject({ options: { defaultPath: PATH } });
    expect(ran("transcript_export_save")[0]?.args).toEqual({
      callId,
      path: DESKTOP,
    });
  });

  it("changes nothing when the dialog is closed", async () => {
    const user = userEvent.setup();
    recordings = [recordingOf("r-cancel")];
    fake.answers.set("plugin:dialog|save", () => null);
    const card = await openCard(newCall());
    await user.click(card.getByRole("button", SAVE));

    await waitFor(() => expect(ran("plugin:dialog|save")).toHaveLength(1));
    expect(ran("transcript_export_save")).toHaveLength(0);
    expect(
      card.getByText("Точная расшифровка готова, файла ещё нет")
    ).toBeTruthy();
    expect(screen.queryByText("Расшифровка не сохранилась")).toBeNull();
  });

  it("opens the dialog elsewhere when the folder of the settings is gone", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [recordingOf("r-nofolder")];
    fake.answers.set("transcript_export_prepare", () => ({
      fileName: NAME,
      folder: null,
    }));
    let offered: unknown;
    fake.answers.set("plugin:dialog|save", (args) => {
      offered = args;
      return DESKTOP;
    });
    fake.answers.set("transcript_export_save", () => DESKTOP);
    const card = await openCard(callId);
    await user.click(card.getByRole("button", SAVE));

    await waitFor(() => expect(ran("transcript_export_save")).toHaveLength(1));
    expect(offered).toMatchObject({ options: { defaultPath: NAME } });
  });

  it("shows why the autosave failed, with «Повторить»", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [recordingOf("r-failed")];
    file = { ...NO_FILE, error: NO_FOLDER, state: "failed" };
    fake.answers.set("transcript_export_retry", () => {
      file = SAVED;
      changed(callId);
      return null;
    });
    const card = await openCard(callId);

    expect(card.getByText("Не сохранено")).toBeTruthy();
    expect(card.getByText(NO_FOLDER)).toBeTruthy();
    await user.click(card.getByRole("button", RETRY));
    expect(await card.findByText("Сохранено 16 декабря, 14:50")).toBeTruthy();
  });

  it("warns in «Удалить запись» while the second pass is not over", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [
      recordingOf("r-warn", { pass: "live", transcriptState: "refining" }),
    ];
    file = { ...NO_FILE, availability: { kind: "notReady" } };
    fake.answers.set("call_audio_delete", () => {
      recordings = recordings.map((item) => ({ ...item, audioDeleted: true }));
      file = {
        ...NO_FILE,
        availability: { kind: "unavailable", reason: "audioDeleted" },
      };
      fake.dataChanged({
        change: "updated",
        entity: "call",
        id: callId,
        projectId: PROJECT,
      });
      return null;
    });
    const card = await openCard(callId);
    refining("r-warn", 43);
    expect(await card.findByText("Уточняем расшифровку, 43 %")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Удалить запись" }));
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.getByText(LOST_WARNING)).toBeTruthy();
    await user.click(dialog.getByRole("button", { name: "Удалить запись" }));
    expect(
      await card.findByText("Точной расшифровки нет, аудио удалено")
    ).toBeTruthy();
    expect(screen.queryByText("Расшифровка не сохранена")).toBeNull();
  });

  it("doesn't warn once everything is refined", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [recordingOf("r-nowarn")];
    fake.answers.set("call_audio_delete", () => {
      recordings = recordings.map((item) => ({ ...item, audioDeleted: true }));
      fake.dataChanged({
        change: "updated",
        entity: "call",
        id: callId,
        projectId: PROJECT,
      });
      return null;
    });
    const card = await openCard(callId);
    await user.click(screen.getByRole("button", { name: "Удалить запись" }));
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.queryByText(LOST_WARNING)).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Удалить запись" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(card.getByRole("button", SAVE)).toBeTruthy();
  });

  it("deletes nothing before the recordings are read, and reads them again", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    recordings = [
      recordingOf("r-unread", { pass: "live", transcriptState: "refining" }),
    ];
    file = { ...NO_FILE, availability: { kind: "notReady" } };
    const failed = Promise.withResolvers<CallRecording[]>();
    fake.answers.set("call_transcript", () => failed.promise);
    search = new URLSearchParams({ id: callId });
    render(
      <Toaster>
        <TranscriptPage />
      </Toaster>
    );

    const remove = { name: "Удалить запись" };
    await user.click(await screen.findByRole("button", remove));
    const dialog = within(await screen.findByRole("alertdialog"));
    const confirm = () =>
      dialog.getByRole<HTMLButtonElement>("button", remove).disabled;
    expect(dialog.getByText(CHECKING)).toBeTruthy();
    expect(confirm()).toBe(true);

    failed.reject({ kind: "storage", message: "База занята" });
    expect(await dialog.findByText(NOT_CHECKED)).toBeTruthy();
    expect(confirm()).toBe(true);

    fake.answers.set("call_transcript", () => recordings);
    await user.click(dialog.getByRole("button", RETRY));
    expect(await dialog.findByText(LOST_WARNING)).toBeTruthy();
    expect(confirm()).toBe(false);
    expect(ran("call_audio_delete")).toHaveLength(0);
  });
});

type PendingCall = PendingTranscripts["calls"][number];

const waiting = (
  callId: string,
  part: Partial<PendingCall> = {}
): PendingCall => ({
  availability: { kind: "notReady" },
  callId,
  error: null,
  recordings: [{ id: `${callId}-r`, refined: false }],
  state: "waiting",
  title: "Интеграция с CRM",
  ...part,
});

describe("TranscriptToast", () => {
  async function openWindow() {
    const view = render(
      <Toaster>
        <TranscriptToast />
      </Toaster>
    );
    await waitFor(() =>
      expect(fake.handlers.get("transcript-saved")?.size).toBeTruthy()
    );
    // The store of the pending ones lives on: it reads again.
    changed("any");
    return view;
  }

  /** The toasts show their crosses to assistive tech once expanded. */
  async function close(user: UserEvent) {
    await user.hover(screen.getByRole("dialog"));
    await user.click(await screen.findByRole("button", CLOSE));
  }

  const seen = () =>
    act(async () => {
      await updateSettings({ transcriptAutosaveSeen: true });
    });
  const saved = (callId: string) =>
    act(() =>
      fake.emit("transcript-saved", {
        callId,
        path: PATH,
        title: "Интеграция с CRM",
      })
    );

  it("says a transcript is saved, with «Показать в Finder», and leaves", async () => {
    const user = userEvent.setup();
    await seen();
    await openWindow();
    saved(newCall());

    expect(await screen.findByText("Расшифровка сохранена")).toBeTruthy();
    expect(document.querySelector('[data-slot="toast-close"]')).toBeNull();
    await user.click(screen.getByRole("button", REVEAL));
    expect(opener.revealItemInDir).toHaveBeenCalledWith(PATH);
    await waitFor(() =>
      expect(screen.queryByText("Расшифровка сохранена")).toBeNull()
    );
  });

  it("shows a stored error to a window opened later, until the file is saved", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    pending = {
      calls: [
        waiting(callId, {
          availability: { kind: "ready" },
          error: NO_FOLDER,
          state: "failed",
        }),
      ],
      savedFolder: null,
    };
    fake.answers.set("transcript_export_retry", () => {
      pending = { calls: [], savedFolder: null };
      changed(callId);
      return null;
    });
    await openWindow();

    expect(await screen.findByText("Расшифровка не сохранена")).toBeTruthy();
    expect(screen.getByText(`Интеграция с CRM. ${NO_FOLDER}`)).toBeTruthy();
    await user.click(screen.getByRole("button", RETRY));
    await waitFor(() =>
      expect(screen.queryByText("Расшифровка не сохранена")).toBeNull()
    );
    expect(ran("transcript_export_retry")[0]?.args).toEqual({ callId });
  });

  it("doesn't show a closed error again", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    pending = {
      calls: [
        waiting(callId, {
          availability: { kind: "ready" },
          error: NO_FOLDER,
          state: "failed",
        }),
      ],
      savedFolder: null,
    };
    await openWindow();
    await screen.findByText("Расшифровка не сохранена");
    await close(user);
    await waitFor(() =>
      expect(screen.queryByText("Расшифровка не сохранена")).toBeNull()
    );
    const reads = ran("transcript_exports_pending").length;
    changed(callId);
    await waitFor(() =>
      expect(ran("transcript_exports_pending").length).toBeGreaterThan(reads)
    );
    expect(screen.queryByText("Расшифровка не сохранена")).toBeNull();
  });

  it("keeps the collapsed second pass away until its result", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    const other = newCall();
    pending = {
      calls: [waiting(callId), waiting(other)],
      savedFolder: null,
    };
    await openWindow();
    // No percent: no model, or not its turn.
    expect(screen.queryByText(REFINING)).toBeNull();
    refining(`${callId}-r`, 43);

    expect(await screen.findByText(REFINING)).toBeTruthy();
    expect(screen.getByText("Интеграция с CRM и ещё 1")).toBeTruthy();
    expect(screen.getByText(", 43 %").getAttribute("aria-hidden")).toBe("true");
    refining(`${callId}-r`, 60);
    expect(await screen.findByText(", 60 %")).toBeTruthy();

    await close(user);
    await waitFor(() => expect(screen.queryByText(REFINING)).toBeNull());
    refining(`${callId}-r`, 80);
    expect(screen.queryByText(REFINING)).toBeNull();

    pending = {
      calls: [
        waiting(callId, {
          availability: { kind: "ready" },
          error: NO_FOLDER,
          state: "failed",
        }),
      ],
      savedFolder: null,
    };
    changed(callId);
    expect(await screen.findByText("Расшифровка не сохранена")).toBeTruthy();
  });

  it("offers the second pass again when it failed itself", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    pending = {
      calls: [waiting(callId, { availability: { kind: "refineFailed" } })],
      savedFolder: null,
    };
    fake.answers.set("transcript_refine_retry", () => null);
    await openWindow();

    expect(await screen.findByText("Расшифровка не сохранена")).toBeTruthy();
    expect(screen.queryByRole("button", RETRY)).toBeNull();
    await user.click(screen.getByRole("button", REFINE));
    await waitFor(() =>
      expect(ran("transcript_refine_retry")[0]?.args).toEqual({ callId })
    );
  });

  it("says nothing when the audio was deleted before the second pass", async () => {
    pending = {
      calls: [
        waiting(newCall(), {
          availability: { kind: "unavailable", reason: "audioDeleted" },
        }),
      ],
      savedFolder: null,
    };
    await openWindow();
    await waitFor(() =>
      expect(ran("transcript_exports_pending").length).toBeGreaterThan(0)
    );
    expect(screen.queryByText("Расшифровка не сохранена")).toBeNull();
  });

  it("introduces the folder with the first file, then shows ordinary ones", async () => {
    const user = userEvent.setup();
    const callId = newCall();
    pending = { calls: [], savedFolder: "~/Grill/Transcripts" };
    await openWindow();
    saved(callId);

    expect(
      await screen.findByText(
        "Расшифровки звонков теперь сами сохраняются в ~/Grill/Transcripts"
      )
    ).toBeTruthy();
    expect(screen.getAllByText("Расшифровка сохранена")).toHaveLength(1);
    expect(document.querySelector('[data-slot="toast-close"]')).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Настроить" }));
    expect(nav.push).toHaveBeenCalledWith("/settings/privacy");
    await waitFor(() =>
      expect(getSettings().transcriptAutosaveSeen).toBe(true)
    );
    await waitFor(() =>
      expect(screen.queryByText("Расшифровка сохранена")).toBeNull()
    );

    saved(newCall());
    expect(await screen.findByText("Расшифровка сохранена")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Настроить" })).toBeNull();
    expect(screen.getByRole("button", REVEAL)).toBeTruthy();
  });
});

describe("Приватность и хранение", () => {
  let folder = { exists: true, isDefault: true, path: FOLDER };
  beforeEach(() => {
    folder = { exists: true, isDefault: true, path: FOLDER };
    fake.answers.set("transcript_folder_get", () => {
      const chosen = fake.db.settings.transcriptFolder;
      return typeof chosen === "string"
        ? { ...folder, isDefault: false, path: chosen }
        : folder;
    });
  });

  const folderRead = () =>
    act(() =>
      fake.dataChanged({
        change: "updated",
        entity: "settings",
        id: "transcriptFolder",
        projectId: null,
      })
    );

  it("saves by itself into Grill/Transcripts by default", async () => {
    const user = userEvent.setup();
    render(<PrivacySection />);
    folderRead();

    expect(await screen.findByText(FOLDER)).toBeTruthy();
    const autosave = screen.getByRole("switch", {
      name: "Сохранять расшифровки в файлы",
    });
    expect(autosave.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(NOT_DELETED)).toBeTruthy();
    expect(screen.getByText(RETENTION_KEEPS)).toBeTruthy();
    await user.click(screen.getByRole("button", REVEAL));
    expect(opener.revealItemInDir).toHaveBeenCalledWith(FOLDER);

    await user.click(autosave);
    await waitFor(() =>
      expect(ran("settings_update").at(-1)?.args).toMatchObject({
        patch: { transcriptAutosave: false },
      })
    );
  });

  it("changes the folder by the system dialog; a closed one changes nothing", async () => {
    const user = userEvent.setup();
    let picked: string | null = null;
    fake.answers.set("plugin:dialog|open", () => picked);
    render(<PrivacySection />);
    folderRead();
    await screen.findByText(FOLDER);
    const change = screen.getByRole("button", { name: "Изменить" });
    const writes = ran("settings_update").length;

    await user.click(change);
    await waitFor(() => expect(ran("plugin:dialog|open")).toHaveLength(1));
    expect(ran("settings_update")).toHaveLength(writes);
    expect(screen.getByText(FOLDER)).toBeTruthy();

    picked = "/Users/test/Архив";
    await user.click(change);
    expect(await screen.findByText("/Users/test/Архив")).toBeTruthy();
    expect(ran("settings_update").at(-1)?.args).toMatchObject({
      patch: { transcriptFolder: "/Users/test/Архив" },
    });
  });

  it("says the chosen folder is gone and offers another", async () => {
    folder = { exists: false, isDefault: false, path: "/Volumes/Архив" };
    render(<PrivacySection />);
    folderRead();

    expect(await screen.findByText(FOLDER_GONE)).toBeTruthy();
    expect(
      screen.getByRole("button", REVEAL).hasAttribute("data-disabled")
    ).toBe(true);
    expect(
      screen
        .getByRole("button", { name: "Изменить" })
        .hasAttribute("data-disabled")
    ).toBe(false);
  });

  it("names the folder whose files «Удалить всё» leaves", async () => {
    const user = userEvent.setup();
    render(<PrivacySection />);
    folderRead();
    await screen.findByText(FOLDER);
    await user.click(screen.getByRole("button", { name: "Очистить всё" }));

    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.getByText(FILES_STAY).textContent).toContain(FOLDER);
  });
});
