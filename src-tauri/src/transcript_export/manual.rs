//! What the windows read about the files, «Сохранить в файл» and «Сделать
//! точную транскрибацию» (transcript-export design.md, decisions 8 and 9).

use std::path::{Path, PathBuf};

use chrono::Local;
use rusqlite::Connection;
use serde::Serialize;
use specta::Type;

use super::{
    availability::{TranscriptAvailability, availability},
    exporter::{default_folder, folder},
    text::{Name, markdown, turns},
};
use crate::{
    error::{CommandError, CommandResult},
    events::{Change, DataChanged, Entity, EventSink},
    export_file::{self, Refusals, clean_name, numbered},
    storage::{
        Storage,
        calls::{self, CallStatus},
        recordings::{self, TranscriptState},
        settings,
        transcript_exports::{self, ExportState},
    },
};

/* What the windows read */

/// The file of a call's transcript, as its page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptExport {
    pub availability: TranscriptAvailability,
    /// `null`: the call was never saved and will not be by itself.
    pub state: Option<ExportState>,
    /// Where it was saved.
    pub path: Option<String>,
    pub saved_at: Option<i64>,
    /// Why the autosave failed.
    pub error: Option<String>,
    /// The file is still at `path`.
    pub file_exists: bool,
}

/// `NotFound` for an unknown call.
pub async fn get(storage: &Storage, call_id: &str) -> CommandResult<TranscriptExport> {
    let id = call_id.to_owned();
    let (availability, export) = storage
        .read(move |db| Ok((availability(db, &id)?, transcript_exports::get(db, &id)?)))
        .await?;
    let Some(export) = export else {
        return Ok(TranscriptExport {
            availability,
            state: None,
            path: None,
            saved_at: None,
            error: None,
            file_exists: false,
        });
    };
    let path = export.path.clone();
    let file_exists = blocking(move || Ok(path.is_some_and(|path| Path::new(&path).is_file())));
    Ok(TranscriptExport {
        availability,
        state: Some(export.state),
        path: export.path,
        saved_at: export.saved_at,
        error: export.error,
        file_exists: file_exists.await?,
    })
}

/// What the card of the main window needs when it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingTranscripts {
    /// The calls of the autosave not saved yet, the newest first.
    pub calls: Vec<PendingTranscript>,
    /// The folder of the last file saved by itself, `~/…` on macOS; `null`
    /// before the first one. The card of the first autosave names it.
    pub saved_folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingTranscript {
    pub call_id: String,
    /// The call's title, or its project's name without one.
    pub title: String,
    pub state: ExportState,
    /// Why the autosave failed.
    pub error: Option<String>,
    pub availability: TranscriptAvailability,
    /// The call's recordings, for the progress of the second pass.
    pub recordings: Vec<PendingRecording>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingRecording {
    pub id: String,
    /// Its second pass is done.
    pub refined: bool,
}

pub fn pending(connection: &Connection, home: Option<&Path>) -> CommandResult<PendingTranscripts> {
    let mut calls = Vec::new();
    for export in transcript_exports::pending(connection)? {
        let id = &export.call_id;
        calls.push(PendingTranscript {
            title: Name::of(connection, id)?.title().to_owned(),
            state: export.state,
            error: export.error,
            availability: availability(connection, id)?,
            recordings: recordings::for_call(connection, id)?
                .into_iter()
                .map(|recording| PendingRecording {
                    refined: recording.transcript_state == TranscriptState::Refined,
                    id: recording.id,
                })
                .collect(),
            call_id: export.call_id,
        });
    }
    let saved_folder = transcript_exports::last_autosaved(connection)?
        .and_then(|path| Path::new(&path).parent().map(|folder| short(folder, home)));
    Ok(PendingTranscripts {
        calls,
        saved_folder,
    })
}

/// `~/Grill/Transcripts` for a folder in the home folder; Windows shows the
/// whole path, `~` says nothing there.
fn short(folder: &Path, home: Option<&Path>) -> String {
    if cfg!(not(windows))
        && let Some(home) = home
        && let Ok(rest) = folder.strip_prefix(home)
        && rest.components().next().is_some()
    {
        return format!("~/{}", rest.display());
    }
    folder.to_string_lossy().into_owned()
}

/// The folder of the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptFolder {
    /// The whole path.
    pub path: String,
    /// `Grill/Transcripts` in the home folder; the app creates it with the
    /// first file, so it may not be there yet.
    pub is_default: bool,
    pub exists: bool,
}

pub async fn current_folder(
    storage: &Storage,
    home: Option<PathBuf>,
) -> CommandResult<TranscriptFolder> {
    let chosen = chosen_folder(storage).await?;
    let is_default = chosen.is_none();
    let path = chosen
        .or_else(|| home.as_deref().map(default_folder))
        .ok_or_else(|| CommandError::external("Не найдена домашняя папка"))?;
    blocking(move || {
        Ok(TranscriptFolder {
            exists: path.is_dir(),
            path: path.to_string_lossy().into_owned(),
            is_default,
        })
    })
    .await
}

async fn chosen_folder(storage: &Storage) -> CommandResult<Option<PathBuf>> {
    storage
        .read(|db| Ok(settings::transcript_folder(&settings::get(db)?)))
        .await
}

/// Runs work on files off the async workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| CommandError::external(error.to_string()))?
}

/* «Сохранить в файл» */

/// What the save dialog opens with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSaveTarget {
    /// The folder of the settings; `null` when it is not there: the dialog
    /// opens where the system puts it.
    pub folder: Option<String>,
    /// The call's file name, free in `folder`.
    pub file_name: String,
}

/// The folder and the name for the save dialog of a call. The default
/// folder is created, as the autosave does. `NotFound` for an unknown call.
pub async fn save_target(
    storage: &Storage,
    home: Option<PathBuf>,
    call_id: &str,
) -> CommandResult<TranscriptSaveTarget> {
    let id = call_id.to_owned();
    let name = storage.read(move |db| Name::of(db, &id)).await?;
    let chosen = chosen_folder(storage).await?;
    blocking(move || {
        let file = |copy| name.file(copy, &Local);
        Ok(folder(chosen, home).map_or_else(
            |_| TranscriptSaveTarget {
                folder: None,
                file_name: file(1),
            },
            |folder| TranscriptSaveTarget {
                file_name: export_file::free_name(&folder, file),
                folder: Some(folder.to_string_lossy().into_owned()),
            },
        ))
    })
    .await
}

/// Writes the transcript to the `path` the manager picked, over the file
/// the dialog asked about, and returns where it is. `Invalid` unless the
/// refined transcript is ready; `External` when the file can't be written.
pub async fn save(
    storage: &Storage,
    sink: &impl EventSink,
    call_id: &str,
    path: &str,
) -> CommandResult<String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(CommandError::invalid("Нужен полный путь файла"));
    }
    let id = call_id.to_owned();
    let contents = storage
        .read(move |db| {
            if availability(db, &id)? != TranscriptAvailability::Ready {
                return Err(CommandError::invalid(
                    "Точной расшифровки этого звонка ещё нет",
                ));
            }
            Ok(markdown(&turns(db, &id)?, &Local))
        })
        .await?;
    let written = blocking(move || write_picked(&path, &contents)).await?;
    let written = written.to_string_lossy().into_owned();
    let (id, path) = (call_id.to_owned(), written.clone());
    storage
        .write(sink, move |db| {
            Ok(((), transcript_exports::saved_by_hand(db, &id, &path)?))
        })
        .await?;
    Ok(written)
}

/// The file is always `.md`. A name without it was not the one the dialog
/// asked about, so what is at the completed name stays.
fn write_picked(path: &Path, contents: &str) -> CommandResult<PathBuf> {
    let is_markdown = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    if is_markdown {
        export_file::replace(path, contents)?;
        return Ok(path.to_owned());
    }
    let stem = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = clean_name(&stem);
    let folder = path.parent().unwrap_or(path);
    export_file::write_new(
        folder,
        |copy| numbered(&stem, copy),
        contents,
        &Refusals {
            link: "расшифровка не записана",
            full: format!("В папке {} имя «{stem}» занято", folder.display()),
        },
    )
}

/* «Сделать точную транскрибацию» */

/// Puts the recordings of a finished call whose second pass failed or was
/// never made back to `live`, and returns them in the order they started:
/// queue them after the commit. Refined ones stay. Nothing to do while the
/// pass already runs. `Invalid` for a call that is not over, or when no
/// such recording has its audio and transcript.
pub fn refine_again(
    connection: &Connection,
    call_id: &str,
) -> CommandResult<(Vec<String>, Vec<DataChanged>)> {
    let call = calls::get(connection, call_id)?;
    if call.status != CallStatus::Finished {
        return Err(CommandError::invalid("Звонок ещё не завершён"));
    }
    let mut again = Vec::new();
    let mut lost = false;
    for recording in recordings::for_call(connection, call_id)? {
        if !matches!(
            recording.transcript_state,
            TranscriptState::Failed | TranscriptState::Skipped
        ) {
            continue;
        }
        if recording.audio_deleted_at.is_some() || recording.transcript_deleted_at.is_some() {
            lost = true;
            continue;
        }
        recordings::set_transcript_state(connection, &recording.id, TranscriptState::Live)?;
        again.push(recording.id);
    }
    if again.is_empty() {
        if lost {
            return Err(CommandError::invalid(
                "Аудио или расшифровка удалены: точную расшифровку не сделать",
            ));
        }
        return Ok((again, Vec::new()));
    }
    let event = DataChanged::new(
        Entity::TranscriptExport,
        call_id,
        call.project_id.as_deref(),
        Change::Updated,
    );
    Ok((again, vec![event]))
}

#[cfg(test)]
mod tests;
