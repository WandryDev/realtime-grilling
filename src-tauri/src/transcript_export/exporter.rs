//! The autosave (transcript-export design.md, decisions 2 and 6): one
//! background task that writes the transcripts waiting in
//! `transcript_exports` into the manager's folder.
//!
//! It is only ever woken: by a call that finished, by the second pass, by
//! deleted audio, by «Повторить». Every time it reads the whole queue again
//! and decides about each call, so the order of those does not matter and a
//! missed one costs nothing.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use chrono::Local;
use rusqlite::Connection;
use tokio::sync::{
    Notify,
    broadcast::{Receiver, error::RecvError},
};

use super::{
    TranscriptSaved,
    availability::{TranscriptAvailability, availability},
    text::{Name, markdown, turns},
};
use crate::{
    error::{CommandError, CommandResult},
    events::{Change, DataChanged, Entity},
    export_file::{Refusals, write_new},
    speech::events::{RefineState, TranscriptRefine},
    storage::{
        recordings, settings,
        transcript_exports::{self, ExportState},
    },
};

/// Runs a closure on the database (blocking).
pub type DbWork<'a> = &'a mut dyn FnMut(&Connection) -> CommandResult<()>;

/// Where the exporter reads and reports: the app, a recorder in tests.
pub trait ExportHost: Send + Sync + 'static {
    /// Runs `work` on the database (blocking).
    fn database(&self, work: DbWork<'_>) -> CommandResult<()>;
    /// To every window, after the write.
    fn data_changed(&self, event: DataChanged);
    /// To every window: a file was saved by itself.
    fn saved(&self, event: TranscriptSaved);
    /// What the default folder is in.
    fn home_dir(&self) -> Option<PathBuf>;
}

/// Runs `work` on the host's database (blocking) and returns its output.
fn database<T>(
    host: &dyn ExportHost,
    work: impl FnOnce(&Connection) -> CommandResult<T>,
) -> CommandResult<T> {
    let mut work = Some(work);
    let mut output = None;
    host.database(&mut |connection| {
        if let Some(work) = work.take() {
            output = Some(work(connection)?);
        }
        Ok(())
    })?;
    output.ok_or_else(|| CommandError::storage("База данных не ответила"))
}

/// The default folder of the transcripts: `Grill/Transcripts` in `home`.
pub fn default_folder(home: &Path) -> PathBuf {
    home.join("Grill").join("Transcripts")
}

struct Inner {
    host: Arc<dyn ExportHost>,
    /// The files that failed are tried once more: the first pass of a
    /// start that reached the database.
    start: AtomicBool,
    wake: Arc<Notify>,
}

impl Drop for Inner {
    /// Lets the tasks see the last handle went.
    fn drop(&mut self) {
        self.wake.notify_one();
    }
}

/// The autosave of the app, in the Tauri state. Cheap to clone; its tasks
/// stop when the last handle goes.
#[derive(Clone)]
pub struct Exporter(Arc<Inner>);

impl Exporter {
    /// Starts the tasks. The first pass tries what failed in a previous run
    /// again. `refining` is the news of the second pass.
    pub fn start(host: Arc<dyn ExportHost>, refining: Receiver<TranscriptRefine>) -> Self {
        let wake = Arc::new(Notify::new());
        let inner = Arc::new(Inner {
            host,
            start: AtomicBool::new(true),
            wake: Arc::clone(&wake),
        });
        wake.notify_one();
        tauri::async_runtime::spawn(run(Arc::downgrade(&inner), wake));
        tauri::async_runtime::spawn(follow(Arc::downgrade(&inner), refining));
        Self(inner)
    }

    /// Something a waiting transcript depends on changed.
    pub fn wake(&self) {
        self.0.wake.notify_one();
    }
}

async fn run(inner: Weak<Inner>, wake: Arc<Notify>) {
    loop {
        wake.notified().await;
        let Some(inner) = inner.upgrade() else {
            return;
        };
        // Files and the database: off the async workers.
        let done = tauri::async_runtime::spawn_blocking(move || pass(&inner)).await;
        match done.map_err(|error| CommandError::storage(error.to_string())) {
            Ok(Ok(())) => {}
            Ok(Err(error)) | Err(error) => {
                eprintln!("grill: the waiting transcripts were not read: {error}");
            }
        }
    }
}

/// The second pass of a recording ended: what can be saved of its call
/// changed, also for a call that does not wait, so the windows read it
/// again; and the queue is looked at.
async fn follow(inner: Weak<Inner>, mut refining: Receiver<TranscriptRefine>) {
    loop {
        let ended = match refining.recv().await {
            Ok(TranscriptRefine {
                state: RefineState::Refining,
                ..
            }) => continue,
            Ok(refine) => Some(refine.recording_id),
            Err(RecvError::Lagged(_)) => None,
            Err(RecvError::Closed) => return,
        };
        let Some(inner) = inner.upgrade() else {
            return;
        };
        if let Some(recording_id) = ended {
            let told = Arc::clone(&inner);
            let _ = tauri::async_runtime::spawn_blocking(move || {
                tell_call(told.host.as_ref(), &recording_id);
            })
            .await;
        }
        inner.wake.notify_one();
    }
}

fn tell_call(host: &dyn ExportHost, recording_id: &str) {
    let recording = database(host, |db| recordings::get(db, recording_id));
    // Deleted meanwhile, or a recording without a call: nothing to say.
    let Ok(recording) = recording else { return };
    if let Some(call_id) = &recording.call_id {
        host.data_changed(DataChanged::new(
            Entity::TranscriptExport,
            call_id,
            recording.project_id.as_deref(),
            Change::Updated,
        ));
    }
}

/// One look at the queue (blocking).
fn pass(inner: &Inner) -> CommandResult<()> {
    let host = inner.host.as_ref();
    if inner.start.load(Ordering::SeqCst) {
        send(host, database(host, transcript_exports::retry_all)?);
        inner.start.store(false, Ordering::SeqCst);
    }
    let waiting = database(host, transcript_exports::pending)?
        .into_iter()
        .filter(|export| export.state == ExportState::Waiting);
    for export in waiting {
        // One call must not hold the others.
        if let Err(error) = settle(host, &export.call_id) {
            eprintln!("grill: the transcript of {}: {error}", export.call_id);
        }
    }
    Ok(())
}

fn send(host: &dyn ExportHost, events: Vec<DataChanged>) {
    for event in events {
        host.data_changed(event);
    }
}

/// What the file of a call is made of.
struct Draft {
    name: Name,
    contents: String,
    /// The folder of the settings; `None` is the default one.
    chosen: Option<PathBuf>,
}

/// What becomes of a waiting call now.
enum Step {
    /// The second pass is ahead, or failed and may be run again.
    Wait,
    /// There will be no file by itself, and that is not an error.
    Drop,
    Write(Draft),
}

fn step(connection: &Connection, call_id: &str) -> CommandResult<Step> {
    match availability(connection, call_id)? {
        TranscriptAvailability::NotReady | TranscriptAvailability::RefineFailed => Ok(Step::Wait),
        TranscriptAvailability::Unavailable { .. } => Ok(Step::Drop),
        TranscriptAvailability::Ready => {
            let settings = settings::get(connection)?;
            if !settings::transcript_autosave(&settings) {
                return Ok(Step::Drop);
            }
            Ok(Step::Write(Draft {
                name: Name::of(connection, call_id)?,
                contents: markdown(&turns(connection, call_id)?, &Local),
                chosen: settings::transcript_folder(&settings),
            }))
        }
    }
}

fn settle(host: &dyn ExportHost, call_id: &str) -> CommandResult<()> {
    let draft = match database(host, |db| step(db, call_id)) {
        Ok(Step::Wait) | Err(CommandError::NotFound { .. }) => return Ok(()),
        Ok(Step::Drop) => {
            let events = database(host, |db| transcript_exports::drop_waiting(db, call_id))?;
            send(host, events);
            return Ok(());
        }
        Ok(Step::Write(draft)) => draft,
        Err(error) => return Err(error),
    };
    // Outside the database: a slow disk must not hold the app.
    match write(host, &draft) {
        Ok(path) => keep(host, call_id, &draft, &path)?,
        Err(error) => {
            let message = error.to_string();
            send(
                host,
                database(host, |db| transcript_exports::fail(db, call_id, &message))?,
            );
        }
    }
    Ok(())
}

/// What became of a file just written.
enum Written {
    Saved,
    /// Nobody was told about it and no call is saved in it.
    Unwanted,
    /// The manager saved the call by hand into this very file.
    Taken,
}

/// Looks at the call once more and records its new file. While it was being
/// written the call or its transcript may have been deleted, the autosave
/// turned off, or the transcript saved by hand: then the file goes.
fn keep(host: &dyn ExportHost, call_id: &str, draft: &Draft, path: &Path) -> CommandResult<()> {
    let saved_path = path.to_string_lossy().into_owned();
    let (written, events) = database(host, |db| record(db, call_id, &saved_path))?;
    send(host, events);
    match written {
        Written::Saved => host.saved(TranscriptSaved {
            call_id: call_id.to_owned(),
            title: draft.name.title().to_owned(),
            path: saved_path,
        }),
        Written::Unwanted => {
            if let Err(error) = fs::remove_file(path) {
                eprintln!("grill: could not remove {}: {error}", path.display());
            }
        }
        Written::Taken => {}
    }
    Ok(())
}

fn record(
    connection: &Connection,
    call_id: &str,
    path: &str,
) -> CommandResult<(Written, Vec<DataChanged>)> {
    let transaction = connection.unchecked_transaction()?;
    let (saved, events) = match step(&transaction, call_id) {
        Ok(Step::Write(_)) => {
            let events = transcript_exports::autosaved(&transaction, call_id, path)?;
            (!events.is_empty(), events)
        }
        Ok(Step::Drop) => (
            false,
            transcript_exports::drop_waiting(&transaction, call_id)?,
        ),
        Ok(Step::Wait) | Err(CommandError::NotFound { .. }) => (false, Vec::new()),
        Err(error) => return Err(error),
    };
    let written = if saved {
        Written::Saved
    } else if transcript_exports::is_saved_at(&transaction, path)? {
        Written::Taken
    } else {
        Written::Unwanted
    };
    transaction.commit()?;
    Ok((written, events))
}

fn write(host: &dyn ExportHost, draft: &Draft) -> CommandResult<PathBuf> {
    let folder = folder(draft.chosen.clone(), host.home_dir())?;
    write_new(
        &folder,
        |copy| draft.name.file(copy, &Local),
        &draft.contents,
        &Refusals {
            link: "расшифровка не записана",
            full: format!(
                "В папке {} уже слишком много файлов этого звонка",
                folder.display()
            ),
        },
    )
}

/// The folder to write into. The default one is created; a chosen one never
/// is: on a disconnected disk that would make an ordinary folder somewhere
/// else.
pub fn folder(chosen: Option<PathBuf>, home: Option<PathBuf>) -> CommandResult<PathBuf> {
    if let Some(folder) = chosen {
        if !folder.is_dir() {
            return Err(CommandError::external(format!(
                "Папка {} не найдена",
                folder.display()
            )));
        }
        return Ok(folder);
    }
    let home = home.ok_or_else(|| CommandError::external("Не найдена домашняя папка"))?;
    let folder = default_folder(&home);
    fs::create_dir_all(&folder).map_err(|error| {
        CommandError::external(format!(
            "Не удалось создать папку {}: {error}",
            folder.display()
        ))
    })?;
    Ok(folder)
}

#[cfg(test)]
mod tests;
