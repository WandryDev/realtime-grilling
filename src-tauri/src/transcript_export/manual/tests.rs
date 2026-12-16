use std::{fs, sync::Arc, time::Duration};

use serde_json::json;

use super::*;
use crate::{
    events::testing::RecordingSink,
    recording::ogg_opus::OggOpusWriter,
    speech::{
        refiner::{Refiner, RefinerConfig},
        testing::{Script, eventually},
    },
    transcript_export::{
        exporter::{ExportHost, Exporter},
        testing::{FakeHost, names},
    },
};

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

fn write_opus(path: &Path, samples: &[f32]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(fs::File::create(path).unwrap());
    let mut writer = OggOpusWriter::new(file).unwrap();
    writer.write(samples).unwrap();
    writer.finish().unwrap();
}

fn save_to(host: &FakeHost, call_id: &str, path: &Path) -> CommandResult<String> {
    block_on(save(
        &host.storage,
        &RecordingSink::default(),
        call_id,
        &path.to_string_lossy(),
    ))
}

fn read_export(host: &FakeHost, call_id: &str) -> TranscriptExport {
    block_on(get(&host.storage, call_id)).unwrap()
}

/// «Старый звонок», «Файл удалён на диске»; also with the autosave off.
#[test]
fn an_old_call_is_saved_where_the_manager_says() {
    let host = FakeHost::new();
    host.set(settings::TRANSCRIPT_AUTOSAVE, json!(false));
    let (call, recording) = host.call("Название");
    host.refine(&recording, &["Точная"]);
    host.finish(&call);
    let before = read_export(&host, &call);
    assert_eq!(before.availability, TranscriptAvailability::Ready);
    assert_eq!((before.state, before.file_exists), (None, false));

    let path = host.dir.path().join("Стол.md");
    let saved = save_to(&host, &call, &path).unwrap();
    assert_eq!(Path::new(&saved), path);
    assert!(fs::read_to_string(&path).unwrap().ends_with("Точная\n"));
    let export = read_export(&host, &call);
    assert_eq!(export.state, Some(ExportState::Saved));
    assert_eq!(export.path.as_deref(), Some(saved.as_str()));
    assert!(export.saved_at.is_some() && export.file_exists);
    assert!(!host.export(&call).unwrap().auto);

    // Saved again over the file the dialog asked about.
    fs::write(&path, "старый текст").unwrap();
    save_to(&host, &call, &path).unwrap();
    assert!(fs::read_to_string(&path).unwrap().ends_with("Точная\n"));

    fs::remove_file(&path).unwrap();
    assert!(!read_export(&host, &call).file_exists);
}

/// «Файл другого звонка заменён».
#[test]
fn a_file_replaced_by_another_call_is_no_longer_of_the_first() {
    let host = FakeHost::new();
    let path = host.dir.path().join("Стол.md");
    let [first, second] = ["Первый", "Второй"].map(|title| {
        let (call, recording) = host.call(title);
        host.refine(&recording, &[title]);
        host.finish(&call);
        save_to(&host, &call, &path).unwrap();
        call
    });
    assert!(fs::read_to_string(&path).unwrap().ends_with("Второй\n"));
    let export = read_export(&host, &first);
    assert_eq!(export.availability, TranscriptAvailability::Ready);
    assert_eq!((export.state, export.path), (None, None));
    assert!(read_export(&host, &second).file_exists);
}

/// «Только точная расшифровка».
#[test]
fn only_a_ready_transcript_is_saved_by_hand() {
    let host = FakeHost::new();
    let (call, recording) = host.call("Название");
    let path = host.dir.path().join("файл.md");
    let refused = || {
        assert!(matches!(
            save_to(&host, &call, &path),
            Err(CommandError::Invalid { .. })
        ));
        assert!(!path.exists());
    };
    host.refine(&recording, &["Точная"]);
    refused(); // Not over yet.
    host.finish(&call);
    for state in [
        TranscriptState::Live,
        TranscriptState::Refining,
        TranscriptState::Failed,
        TranscriptState::Skipped,
    ] {
        host.pass(&recording, state);
        refused();
    }
    assert_eq!(read_export(&host, &call).state, Some(ExportState::Waiting));
    host.refine(&recording, &["Точная"]);
    assert!(matches!(
        save_to(&host, &call, Path::new("файл.md")),
        Err(CommandError::Invalid { .. })
    ));
    assert!(matches!(
        save_to(&host, "nope", &path),
        Err(CommandError::NotFound { .. })
    ));
    save_to(&host, &call, &path).unwrap();
}

/// A name without `.md` gets it, and then takes no other file's place.
#[test]
fn the_file_is_always_markdown() {
    let host = FakeHost::new();
    let (call, recording) = host.call("Название");
    host.refine(&recording, &["Точная"]);
    host.finish(&call);
    let folder = host.dir.path().join("папка");
    fs::create_dir(&folder).unwrap();
    for (picked, written) in [
        ("звонок", "звонок.md"),
        ("звонок", "звонок (2).md"),
        ("версия 1.2", "версия 1.2.md"),
        ("ЗАМЕТКА.MD", "ЗАМЕТКА.MD"),
    ] {
        let saved = save_to(&host, &call, &folder.join(picked)).unwrap();
        assert_eq!(Path::new(&saved), folder.join(written));
    }
}

/// «Папки из настроек нет»: the dialog opens elsewhere; the default folder
/// is created; the name is free.
#[test]
fn the_dialog_opens_in_the_folder_of_the_settings() {
    let host = FakeHost::new();
    let (call, _) = host.call("Название");
    let target =
        |host: &FakeHost| block_on(save_target(&host.storage, host.home_dir(), &call)).unwrap();
    let first = target(&host);
    let folder = host.default_folder();
    assert_eq!(first.folder.as_deref(), folder.to_str());
    assert!(folder.is_dir());
    assert!(first.file_name.ends_with(" Обменник — Название.md"));

    fs::write(folder.join(&first.file_name), "").unwrap();
    assert!(target(&host).file_name.ends_with(" (2).md"));

    let disk = host.dir.path().join("disk");
    host.choose(&disk);
    let missing = target(&host);
    assert_eq!(missing.folder, None);
    assert_eq!(missing.file_name, first.file_name);
    assert!(!disk.exists());
}

#[test]
fn the_folder_of_the_settings_says_whether_it_is_there() {
    let host = FakeHost::new();
    let current = || block_on(current_folder(&host.storage, host.home_dir())).unwrap();
    let default = current();
    assert_eq!(Path::new(&default.path), host.default_folder());
    assert!(default.is_default && !default.exists);

    let disk = host.dir.path().join("disk");
    host.choose(&disk);
    assert!(!current().exists);
    fs::create_dir(&disk).unwrap();
    let chosen = current();
    assert_eq!(Path::new(&chosen.path), disk);
    assert!(chosen.exists && !chosen.is_default);
}

#[test]
fn the_card_reads_what_waits_and_the_folder_of_the_last_file() {
    let host = FakeHost::new();
    let home = host.home();
    let read = || host.db(|db| pending(db, Some(&home)));
    let (call, first) = host.call("");
    let second = host.recording(&call);
    host.refine(&first, &["Точная"]);
    host.finish(&call);
    let pending = read();
    assert_eq!(pending.saved_folder, None);
    assert_eq!(pending.calls.len(), 1);
    let waiting = &pending.calls[0];
    assert_eq!(waiting.title, "Обменник");
    assert_eq!(waiting.state, ExportState::Waiting);
    assert_eq!(waiting.availability, TranscriptAvailability::NotReady);
    let refined: Vec<(&str, bool)> = waiting
        .recordings
        .iter()
        .map(|recording| (recording.id.as_str(), recording.refined))
        .collect();
    assert!(refined.contains(&(first.as_str(), true)));
    assert!(refined.contains(&(second.as_str(), false)));

    let path = host.default_folder().join("файл.md");
    let path = path.to_string_lossy().into_owned();
    host.db(|db| transcript_exports::autosaved(db, &call, &path));
    let pending = read();
    assert!(pending.calls.is_empty());
    let folder = pending.saved_folder.unwrap();
    if cfg!(windows) {
        assert_eq!(Path::new(&folder), host.default_folder());
    } else {
        assert_eq!(folder, "~/Grill/Transcripts");
    }
}

/* «Сделать точную транскрибацию» */

/// `speech-recognition`, «Аудио удалено»; a refined recording is left
/// alone, one never refined runs.
#[test]
fn only_the_recordings_that_failed_or_were_never_refined_run_again() {
    let host = FakeHost::new();
    let (call, refined) = host.call("Название");
    let [failed, skipped, queued] = [(); 3].map(|()| host.recording(&call));
    host.refine(&refined, &["Точная"]);
    host.pass(&failed, TranscriptState::Failed);
    host.pass(&skipped, TranscriptState::Skipped);
    let again = || {
        host.storage
            .read_now(|db| refine_again(db, &call))
            .map(|(ids, _)| ids)
    };
    assert!(matches!(again(), Err(CommandError::Invalid { .. })));
    assert_eq!(host.pass_state(&failed), TranscriptState::Failed);

    host.finish(&call);
    let mut ids = again().unwrap();
    ids.sort();
    let mut expected = vec![failed.clone(), skipped.clone()];
    expected.sort();
    assert_eq!(ids, expected);
    assert_eq!(host.pass_state(&failed), TranscriptState::Live);
    assert_eq!(host.pass_state(&skipped), TranscriptState::Live);
    assert_eq!(host.pass_state(&refined), TranscriptState::Refined);
    // Pressed twice: nothing more to do.
    assert!(again().unwrap().is_empty());

    host.db(|db| recordings::mark_audio_deleted(db, &failed, 5_000));
    host.pass(&skipped, TranscriptState::Refined);
    host.pass(&queued, TranscriptState::Refined);
    assert!(matches!(again(), Err(CommandError::Invalid { .. })));
    assert_eq!(host.pass_state(&failed), TranscriptState::Failed);
}

/// `speech-recognition`, «Повтор после ошибки», «Запись до появления
/// распознавания», «Повтор во время звонка»; `transcript-export`, «Новый
/// звонок после повторного прохода», «Старый звонок после повторного
/// прохода», «Снова ошибка»: through the real second pass.
#[test]
fn the_second_pass_runs_again_and_a_new_call_is_then_saved() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::{
        speech::{
            recognizer::RecognizerError,
            testing::{FakeHost as SpeechFake, segment},
        },
        storage::calls::{CallCreate, CallUpdate},
        vad::detector::test_audio::{fixture, read_wav},
    };

    /// The exporter over the second pass's database.
    struct Shared(Arc<SpeechFake>, PathBuf);
    impl ExportHost for Shared {
        fn database(&self, work: super::super::exporter::DbWork<'_>) -> CommandResult<()> {
            work(&self.0.db.lock().unwrap())
        }
        fn data_changed(&self, _event: DataChanged) {}
        fn saved(&self, _event: super::super::TranscriptSaved) {}
        fn home_dir(&self) -> Option<PathBuf> {
            Some(self.1.clone())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let speech = SpeechFake::new(Some(dir.path()));
    let broken = Arc::new(AtomicBool::new(true));
    let engine = Arc::clone(&broken);
    let script = Script::new(move |_, _| {
        if engine.load(Ordering::SeqCst) {
            return Err(RecognizerError::Inference("broken".into()));
        }
        Ok(vec![segment("точная")])
    });
    let refiner = Refiner::start(
        speech.as_host(),
        script.recognizer(),
        RefinerConfig {
            progress_every: Duration::ZERO,
            pause_poll: Duration::from_millis(5),
            ..RefinerConfig::default()
        },
    );
    let home = dir.path().join("home");
    let folder = default_folder(&home);
    let _exporter = Exporter::start(
        Arc::new(Shared(Arc::clone(&speech), home)),
        refiner.subscribe(),
    );

    let audio = read_wav(&fixture("two-phrases.wav"));
    let call = |autosave: bool, state: TranscriptState| {
        let (call, recording, files) = speech.db(|db| {
            let patch = settings::SettingsMap::from([(
                settings::TRANSCRIPT_AUTOSAVE.to_owned(),
                json!(autosave),
            )]);
            settings::put(db, &patch).unwrap();
            let call = calls::create(db, CallCreate::default()).unwrap().0.id;
            let links = recordings::RecordingLinks::call(&call);
            let id = recordings::create(db, &links, 1_000, |id| recordings::RecordingFiles {
                me: format!("{id}/me.opus"),
                others: format!("{id}/others.opus"),
            })
            .unwrap();
            recordings::finish(db, &id, 60_000).unwrap();
            recordings::set_transcript_state(db, &id, state).unwrap();
            let patch = CallUpdate {
                status: Some(CallStatus::Finished),
                ..CallUpdate::default()
            };
            calls::update(db, &call, patch).unwrap();
            let files = recordings::get(db, &id).unwrap().files;
            (call, id, files)
        });
        for file in [files.me, files.others] {
            write_opus(&dir.path().join(file), &audio);
        }
        (call, recording)
    };
    let again = |call: &str| {
        for id in speech.db(|db| refine_again(db, call)).unwrap().0 {
            refiner.enqueue(&id);
        }
    };
    let is = |call: &str, expected| speech.db(|db| availability(db, call).unwrap()) == expected;

    let (new, _) = call(true, TranscriptState::Failed);
    again(&new);
    eventually("failed again", || {
        is(&new, TranscriptAvailability::RefineFailed) && script.calls() > 0
    });
    assert!(names(&folder).is_empty());
    let state = speech.db(|db| transcript_exports::get(db, &new).unwrap().unwrap().state);
    assert_eq!(state, ExportState::Waiting);

    // During another recording the pass waits.
    broken.store(false, Ordering::SeqCst);
    speech.paused.store(true, Ordering::SeqCst);
    again(&new);
    std::thread::sleep(Duration::from_millis(100));
    assert!(is(&new, TranscriptAvailability::NotReady));
    speech.paused.store(false, Ordering::SeqCst);
    // Not only the file: until its row says so the call can still lose it.
    eventually("saved", || {
        speech.db(|db| transcript_exports::get(db, &new).unwrap().unwrap().state)
            == ExportState::Saved
    });
    assert_eq!(names(&folder).len(), 1);

    // From before the recognition, finished without the autosave.
    let (old, _) = call(false, TranscriptState::Skipped);
    speech.db(|db| {
        let on =
            settings::SettingsMap::from([(settings::TRANSCRIPT_AUTOSAVE.to_owned(), json!(true))]);
        settings::put(db, &on).unwrap();
    });
    again(&old);
    eventually("refined", || is(&old, TranscriptAvailability::Ready));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        names(&folder).len(),
        1,
        "an old call is not saved by itself"
    );
    assert!(
        speech
            .db(|db| transcript_exports::get(db, &old).unwrap())
            .is_none()
    );
}
