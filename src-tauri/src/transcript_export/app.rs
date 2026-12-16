//! The autosave in the app: its database, its windows, the home folder.

use std::{path::PathBuf, sync::Arc};

use tauri::{AppHandle, Manager, Runtime};
use tauri_specta::Event;

use super::{
    TranscriptSaved,
    exporter::{DbWork, ExportHost, Exporter},
};
use crate::{
    error::{CommandError, CommandResult},
    events::{DataChanged, EventSink},
    speech::refiner::Refiner,
    storage::Storage,
};

struct AppExportHost<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> ExportHost for AppExportHost<R> {
    fn database(&self, work: DbWork<'_>) -> CommandResult<()> {
        let storage = self
            .app
            .try_state::<Storage>()
            .ok_or_else(|| CommandError::storage("Хранилище ещё не открыто"))?;
        storage.read_now(|connection| work(connection))
    }

    fn data_changed(&self, event: DataChanged) {
        self.app.data_changed(event);
    }

    fn saved(&self, event: TranscriptSaved) {
        if let Err(error) = event.emit(&self.app) {
            eprintln!("grill: failed to emit transcript-saved: {error}");
        }
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.app.path().home_dir().ok()
    }
}

/// The autosave of the app, listening to its second pass.
pub fn exporter_for_app<R: Runtime>(app: &AppHandle<R>, refiner: &Refiner) -> Exporter {
    Exporter::start(
        Arc::new(AppExportHost { app: app.clone() }),
        refiner.subscribe(),
    )
}

/// Something a waiting transcript depends on changed. Nothing before the
/// setup: the exporter looks at the whole queue when it starts.
pub fn wake<R: Runtime>(app: &AppHandle<R>) {
    if let Some(exporter) = app.try_state::<Exporter>() {
        exporter.wake();
    }
}
