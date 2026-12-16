//! Commands of the transcripts' files (transcript-export design.md,
//! decision 8). The main window's only: `capabilities/post-call.json`.

use std::path::PathBuf;

use tauri::{AppHandle, Manager, State};

use super::{
    manual::{self, PendingTranscripts, TranscriptExport, TranscriptFolder, TranscriptSaveTarget},
    wake,
};
use crate::{
    error::CommandResult,
    speech::refiner::Refiner,
    storage::{Storage, transcript_exports},
};

fn home(app: &AppHandle) -> Option<PathBuf> {
    app.path().home_dir().ok()
}

/// Whether the call's transcript can be saved and what became of its file.
/// `NotFound` for an unknown call.
#[tauri::command]
#[specta::specta]
pub async fn transcript_export_get(
    storage: State<'_, Storage>,
    call_id: String,
) -> CommandResult<TranscriptExport> {
    manual::get(&storage, &call_id).await
}

/// The calls whose autosave waits for the second pass or failed, newest
/// first, and the folder the last file was saved into by itself.
#[tauri::command]
#[specta::specta]
pub async fn transcript_exports_pending(
    app: AppHandle,
    storage: State<'_, Storage>,
) -> CommandResult<PendingTranscripts> {
    let home = home(&app);
    storage
        .read(move |db| manual::pending(db, home.as_deref()))
        .await
}

/// The folder and the free name «Сохранить в файл» opens the save dialog
/// with; creates the default folder. `NotFound` for an unknown call.
#[tauri::command]
#[specta::specta]
pub async fn transcript_export_prepare(
    app: AppHandle,
    storage: State<'_, Storage>,
    call_id: String,
) -> CommandResult<TranscriptSaveTarget> {
    manual::save_target(&storage, home(&app), &call_id).await
}

/// «Сохранить в файл»: writes the refined transcript to `path`, replacing
/// the file the dialog asked about, and returns the path (always `.md`).
/// `Invalid` unless the refined transcript is ready.
#[tauri::command]
#[specta::specta]
pub async fn transcript_export_save(
    app: AppHandle,
    storage: State<'_, Storage>,
    call_id: String,
    path: String,
) -> CommandResult<String> {
    manual::save(&storage, &app, &call_id, &path).await
}

/// «Повторить»: a failed autosave is tried again, into the folder of the
/// settings now. How it ends comes as `TranscriptSaved` or the call's new
/// error. Nothing for a call that did not fail.
#[tauri::command]
#[specta::specta]
pub async fn transcript_export_retry(
    app: AppHandle,
    storage: State<'_, Storage>,
    call_id: String,
) -> CommandResult<()> {
    storage
        .write(&app, move |db| {
            Ok(((), transcript_exports::retry(db, &call_id)?))
        })
        .await?;
    wake(&app);
    Ok(())
}

/// «Сделать точную транскрибацию»: the second pass of the call's
/// recordings where it failed or was never made runs again, before the
/// other recordings. `Invalid` for a call that is not over or without the
/// audio.
#[tauri::command]
#[specta::specta]
pub async fn transcript_refine_retry(
    app: AppHandle,
    storage: State<'_, Storage>,
    refiner: State<'_, Refiner>,
    call_id: String,
) -> CommandResult<()> {
    let again = storage
        .write(&app, move |db| manual::refine_again(db, &call_id))
        .await?;
    for recording_id in &again {
        refiner.enqueue(recording_id);
    }
    Ok(())
}

/// The folder the transcripts are saved into, and whether it is there.
#[tauri::command]
#[specta::specta]
pub async fn transcript_folder_get(
    app: AppHandle,
    storage: State<'_, Storage>,
) -> CommandResult<TranscriptFolder> {
    manual::current_folder(&storage, home(&app)).await
}
