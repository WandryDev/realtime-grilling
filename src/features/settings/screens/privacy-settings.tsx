"use client";

import { ClaudeIcon } from "@grill/ui/brand-icons";
import { Button } from "@grill/ui/button";
import type { DataSummary, TranscriptFolder } from "@/bindings";
import {
  DEFAULT_SETTINGS,
  type SettingChange,
  type SettingsValues,
} from "@/data/settings";
import { cn } from "@/lib/utils";

import {
  ReadonlyField,
  SettingsRow,
  SettingsSection,
  SettingsSelect,
  SettingsSwitch,
} from "../components/settings-rows";
import { SettingsScreen } from "../components/settings-screen";
import { dataSummaryText } from "../format";
import { CheckIcon, FolderIcon } from "../icons";
import {
  AUDIO_RETENTION,
  DATA_POLICY,
  DATA_SUMMARY,
  TRANSCRIPT_FOLDER,
  TRANSCRIPT_RETENTION,
} from "../mock";

/*
 * "Что уходит с компьютера": a gray card that explains, not configures. A
 * green check for what stays local, the agent mark for the one exception.
 */
export function DataPolicyCard({
  className,
  items = DATA_POLICY,
}: {
  className?: string;
  items?: typeof DATA_POLICY;
}) {
  return (
    <section
      aria-labelledby="data-policy-title"
      className={cn(
        "bg-surface flex flex-col gap-3.5 rounded-md p-5",
        className
      )}
    >
      <h2 className="text-base font-semibold" id="data-policy-title">
        Что уходит с компьютера
      </h2>
      <ul className="flex flex-col gap-3.5">
        {items.map((item) => (
          <li className="flex items-start gap-3" key={item.id}>
            <span className="flex size-5 shrink-0 items-center justify-center">
              {item.kind === "agent" ? (
                <ClaudeIcon className="size-3.5" />
              ) : (
                <CheckIcon className="text-confirmed size-4" />
              )}
            </span>
            <span className="min-w-0 flex-1 text-base">{item.text}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** What the row of the folder says; Grill creates only its own folder. */
function folderDescription(folder: TranscriptFolder | null) {
  if (folder && !(folder.exists || folder.isDefault)) {
    return (
      <span className="text-contradiction">
        Этой папки нет: её удалили или диск отключён. Пока её нет, расшифровки
        не сохранятся
      </span>
    );
  }
  return "Новая папка действует на следующие звонки. Эти файлы Grill не удаляет";
}

/**
 * The files of the transcripts: whether new calls save themselves, and
 * where (transcript-export design.md, decisions 6 and 7).
 */
function TranscriptFiles({
  folder,
  onChange,
  onChangeFolder,
  onRevealFolder,
  revealLabel,
  values,
}: {
  folder: TranscriptFolder | null;
  onChange?: SettingChange;
  onChangeFolder?: () => void;
  onRevealFolder?: () => void;
  revealLabel: string;
  values: SettingsValues;
}) {
  return (
    <SettingsSection className="pt-12" title="Файлы расшифровок">
      <SettingsRow
        control={
          <SettingsSwitch
            checked={values.transcriptAutosave}
            id="settings-transcript-autosave"
            onSettingChange={onChange}
            setting="transcriptAutosave"
          />
        }
        description="После звонка точная расшифровка сама ляжет в папку файлом Markdown"
        htmlFor="settings-transcript-autosave"
        title="Сохранять расшифровки в файлы"
      />
      <SettingsRow
        control={
          <div className="flex flex-wrap gap-2">
            <Button
              disabled={!folder?.exists}
              onClick={onRevealFolder}
              variant="secondary"
            >
              {revealLabel}
            </Button>
            <Button
              disabled={!folder}
              onClick={onChangeFolder}
              variant="secondary"
            >
              Изменить
            </Button>
          </div>
        }
        description={folderDescription(folder)}
        title="Папка расшифровок"
      >
        <ReadonlyField icon={<FolderIcon />} title={folder?.path}>
          {folder?.path ?? "…"}
        </ReadonlyField>
      </SettingsRow>
    </SettingsSection>
  );
}

/**
 * "Приватность и хранение": what leaves the computer, how long Rust keeps
 * the audio and the transcripts, the files of the transcripts, «Удалить
 * всё».
 */
export function PrivacySettings({
  folder = TRANSCRIPT_FOLDER,
  onChange,
  onChangeFolder,
  onDeleteAll,
  onRevealFolder,
  revealLabel = "Показать в Finder",
  summary = DATA_SUMMARY,
  values = DEFAULT_SETTINGS,
}: {
  /** The folder of the transcripts' files; `null` until it is read. */
  folder?: TranscriptFolder | null;
  onChange?: SettingChange;
  /** «Изменить» of the folder: the system dialog. */
  onChangeFolder?: () => void;
  /** "Очистить всё": the confirmation dialog. */
  onDeleteAll?: () => void;
  onRevealFolder?: () => void;
  /** «Показать в Finder», «Показать в проводнике» on Windows. */
  revealLabel?: string;
  /** What «Удалить всё» deletes; `null` until the backend answered. */
  summary?: DataSummary | null;
  values?: SettingsValues;
}) {
  return (
    <>
      <DataPolicyCard />
      <SettingsSection className="pt-12" title="Сколько хранить">
        <SettingsRow
          control={
            <SettingsSelect
              defaultValue={values.audioRetention}
              id="settings-audio-retention"
              onSettingChange={onChange}
              options={AUDIO_RETENTION}
              setting="audioRetention"
            />
          }
          description="Потом аудио удалится, расшифровка и итог останутся"
          htmlFor="settings-audio-retention"
          title="Аудиозаписи звонков"
        />
        <SettingsRow
          control={
            <SettingsSelect
              defaultValue={values.transcriptRetention}
              id="settings-transcript-retention"
              onSettingChange={onChange}
              options={TRANSCRIPT_RETENTION}
              setting="transcriptRetention"
            />
          }
          description="Итоги звонков, бриф и профили людей остаются всегда. Расшифровки, сохранённые в файлы, тоже остаются на диске"
          htmlFor="settings-transcript-retention"
          title="Расшифровки"
        />
      </SettingsSection>
      <TranscriptFiles
        folder={folder}
        onChange={onChange}
        onChangeFolder={onChangeFolder}
        onRevealFolder={onRevealFolder}
        revealLabel={revealLabel}
        values={values}
      />
      <SettingsSection className="pt-12" title="Ваши данные">
        <SettingsRow
          control={
            <Button
              className="text-contradiction hover:text-contradiction focus-visible:text-contradiction active:text-contradiction px-3.5"
              onClick={onDeleteAll}
              variant="ghost"
            >
              Очистить всё
            </Button>
          }
          description={summary ? dataSummaryText(summary) : "Считаем…"}
          title="Удалить всё из Grill"
        />
      </SettingsSection>
    </>
  );
}

export function PrivacySettingsScreen({
  className,
  folder,
}: {
  className?: string;
  folder?: TranscriptFolder;
}) {
  return (
    <SettingsScreen className={className} section="privacy">
      <PrivacySettings folder={folder} />
    </SettingsScreen>
  );
}
