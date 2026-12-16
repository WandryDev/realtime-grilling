//! A database, folders and calls for the tests of the transcripts' files.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};

use super::{
    TranscriptSaved,
    exporter::{DbWork, ExportHost},
};
use crate::{
    error::CommandResult,
    events::DataChanged,
    storage::{
        Storage,
        calls::{self, CallCreate, CallStatus, CallUpdate},
        now_ms,
        projects::{self, ProjectCreate},
        recordings::{self, RecordingFiles, RecordingLinks, TranscriptState},
        settings::{self, SettingsMap},
        transcript::{self, SegmentInput, TranscriptChannel},
        transcript_exports::{self, Export},
    },
};

pub struct FakeHost {
    pub storage: Storage,
    pub dir: tempfile::TempDir,
    pub data: Mutex<Vec<DataChanged>>,
    pub saved: Mutex<Vec<TranscriptSaved>>,
}

impl ExportHost for FakeHost {
    fn database(&self, work: DbWork<'_>) -> CommandResult<()> {
        self.storage.read_now(|connection| work(connection))
    }

    fn data_changed(&self, event: DataChanged) {
        self.data.lock().unwrap().push(event);
    }

    fn saved(&self, event: TranscriptSaved) {
        self.saved.lock().unwrap().push(event);
    }

    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home())
    }
}

fn phrase(text: &str) -> SegmentInput {
    SegmentInput {
        channel: TranscriptChannel::Others,
        start_ms: 0,
        end_ms: 500,
        text: text.to_owned(),
    }
}

impl FakeHost {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            storage: Storage::in_memory(),
            dir: tempfile::tempdir().unwrap(),
            data: Mutex::default(),
            saved: Mutex::default(),
        })
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn default_folder(&self) -> PathBuf {
        self.home().join("Grill").join("Transcripts")
    }

    pub fn db<T>(&self, work: impl FnOnce(&rusqlite::Connection) -> CommandResult<T>) -> T {
        self.storage.read_now(work).unwrap()
    }

    pub fn set(&self, key: &str, value: Value) {
        self.db(|db| settings::put(db, &SettingsMap::from([(key.to_owned(), value)])));
    }

    pub fn choose(&self, folder: &Path) {
        self.set(settings::TRANSCRIPT_FOLDER, json!(folder));
    }

    /// A call of the project «Обменник» with one stopped recording: a live
    /// phrase, its second pass ahead.
    pub fn call(&self, title: &str) -> (String, String) {
        let call_id = self.db(|db| {
            let project = projects::create(
                db,
                ProjectCreate {
                    name: "Обменник".to_owned(),
                    ..ProjectCreate::default()
                },
            )?
            .0;
            let input = CallCreate {
                project_id: Some(project.id),
                title: Some(title.to_owned()),
                ..CallCreate::default()
            };
            Ok(calls::create(db, input)?.0.id)
        });
        let recording_id = self.recording(&call_id);
        (call_id, recording_id)
    }

    pub fn recording(&self, call_id: &str) -> String {
        self.db(|db| {
            let links = RecordingLinks::call(call_id);
            let id = recordings::create(db, &links, 1_000, |id| RecordingFiles {
                me: format!("{id}/me"),
                others: format!("{id}/others"),
            })?;
            recordings::finish(db, &id, 2_000)?;
            transcript::append_live(db, &id, phrase("живая"))?;
            Ok(id)
        })
    }

    pub fn status(&self, call_id: &str, status: CallStatus) {
        let patch = CallUpdate {
            status: Some(status),
            ..CallUpdate::default()
        };
        self.db(|db| calls::update(db, call_id, patch));
    }

    pub fn finish(&self, call_id: &str) {
        let patch = CallUpdate {
            status: Some(CallStatus::Finished),
            ended_at: Some(Some(now_ms())),
            ..CallUpdate::default()
        };
        self.db(|db| calls::update(db, call_id, patch));
    }

    pub fn title(&self, call_id: &str, title: &str) {
        let patch = CallUpdate {
            title: Some(title.to_owned()),
            ..CallUpdate::default()
        };
        self.db(|db| calls::update(db, call_id, patch));
    }

    /// The second pass of the recording is done.
    pub fn refine(&self, recording_id: &str, texts: &[&str]) {
        let segments = texts.iter().map(|text| phrase(text)).collect();
        self.db(|db| transcript::replace_refined(db, recording_id, segments));
    }

    pub fn pass(&self, recording_id: &str, state: TranscriptState) {
        self.db(|db| recordings::set_transcript_state(db, recording_id, state));
    }

    pub fn pass_state(&self, recording_id: &str) -> TranscriptState {
        self.db(|db| recordings::get(db, recording_id))
            .transcript_state
    }

    pub fn export(&self, call_id: &str) -> Option<Export> {
        self.db(|db| transcript_exports::get(db, call_id))
    }

    pub fn saved_count(&self) -> usize {
        self.saved.lock().unwrap().len()
    }
}

/// The names in a folder, sorted; none when it is not there.
pub fn names(folder: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}
