use std::path::Path;

use serde_json::json;
use tokio::sync::broadcast::{Sender, channel};

use super::*;
use crate::{
    speech::testing::eventually,
    storage::{
        calls::{self, CallStatus},
        now_ms,
        recordings::TranscriptState,
        retention,
    },
    transcript_export::testing::{FakeHost, names},
};

/// One exporter whose passes the test runs itself.
struct Passes {
    host: Arc<FakeHost>,
    inner: Inner,
}

impl Passes {
    fn new() -> Self {
        Self::over(FakeHost::new())
    }

    /// A new start of the app over the same database.
    fn over(host: Arc<FakeHost>) -> Self {
        let inner = Inner {
            host: Arc::clone(&host) as Arc<dyn ExportHost>,
            start: AtomicBool::new(true),
            wake: Arc::default(),
        };
        Self { host, inner }
    }

    fn run(&self) {
        pass(&self.inner).unwrap();
    }

    fn state(&self, call_id: &str) -> Option<ExportState> {
        self.host.export(call_id).map(|export| export.state)
    }

    fn files(&self) -> Vec<String> {
        names(&self.host.default_folder())
    }
}

fn read(folder: &Path, name: &str) -> String {
    fs::read_to_string(folder.join(name)).unwrap()
}

/// «Обычный звонок», «Папки по умолчанию ещё нет».
#[test]
fn a_finished_and_refined_call_is_saved() {
    let fx = Passes::new();
    let (call, recording) = fx.host.call("Интеграция с CRM");
    fx.host.refine(&recording, &["Точная фраза"]);
    assert!(!fx.host.default_folder().exists());
    fx.host.finish(&call);
    fx.run();

    let files = fx.files();
    assert_eq!(files.len(), 1);
    assert!(
        files[0].ends_with(" Обменник — Интеграция с CRM.md"),
        "{files:?}"
    );
    let text = read(&fx.host.default_folder(), &files[0]);
    assert!(text.starts_with("**Клиент** ("), "{text}");
    assert!(text.ends_with("): Точная фраза\n"), "{text}");

    let path = fx.host.default_folder().join(&files[0]);
    let path = path.to_string_lossy().into_owned();
    let export = fx.host.export(&call).unwrap();
    assert_eq!(export.state, ExportState::Saved);
    assert!(export.auto);
    assert_eq!(export.path.as_deref(), Some(path.as_str()));
    assert_eq!(
        *fx.host.saved.lock().unwrap(),
        [TranscriptSaved {
            call_id: call.clone(),
            title: "Интеграция с CRM".to_owned(),
            path,
        }]
    );
    let events = fx.host.data.lock().unwrap().clone();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].entity, events[0].id.as_str(), events[0].change),
        (Entity::TranscriptExport, call.as_str(), Change::Updated)
    );

    // «Итоги собраны заново»: one file, with its first name.
    fx.host.title(&call, "Другое название");
    fx.run();
    assert_eq!(fx.files(), files);
    assert_eq!(fx.host.saved_count(), 1);
}

/// «Второй проход закончился позже итогов» and the other order,
/// «Завершение ещё можно отменить».
#[test]
fn nothing_is_saved_before_both_the_end_and_the_second_pass() {
    let fx = Passes::new();
    let (late, late_recording) = fx.host.call("Позже");
    fx.host.finish(&late);
    fx.run();
    fx.host.pass(&late_recording, TranscriptState::Refining);
    fx.run();
    assert!(fx.files().is_empty());
    assert_eq!(fx.state(&late), Some(ExportState::Waiting));
    fx.host.refine(&late_recording, &["Точная"]);
    fx.run();
    assert_eq!(fx.files().len(), 1);

    let (early, early_recording) = fx.host.call("Раньше");
    fx.host.refine(&early_recording, &["Точная"]);
    fx.host.status(&early, CallStatus::Finishing);
    fx.run();
    assert_eq!(fx.files().len(), 1, "the end can still be undone");
    fx.host.finish(&early);
    fx.run();
    assert_eq!(fx.files().len(), 2);
}

/// «Уточнена одна запись из двух».
#[test]
fn a_call_waits_for_every_recording() {
    let fx = Passes::new();
    let (call, first) = fx.host.call("Две записи");
    let second = fx.host.recording(&call);
    fx.host.refine(&first, &["Первая"]);
    fx.host.pass(&second, TranscriptState::Failed);
    fx.host.finish(&call);
    fx.run();
    assert!(fx.files().is_empty());
    assert_eq!(fx.state(&call), Some(ExportState::Waiting));

    fx.host.refine(&second, &["Вторая"]);
    fx.run();
    let text = read(&fx.host.default_folder(), &fx.files()[0]);
    assert!(text.contains("Первая\n\n**Клиент**"), "{text}");
    assert!(text.ends_with("Вторая\n"), "{text}");
}

/// «Автосохранение выключено».
#[test]
fn with_the_autosave_off_nothing_is_saved() {
    let fx = Passes::new();
    // Turned off while the call waited.
    let (waited, recording) = fx.host.call("Ждал");
    fx.host.finish(&waited);
    fx.host.set(settings::TRANSCRIPT_AUTOSAVE, json!(false));
    fx.host.refine(&recording, &["Точная"]);
    let (off, recording) = fx.host.call("Без автосохранения");
    fx.host.refine(&recording, &["Точная"]);
    fx.host.finish(&off);
    fx.run();
    assert_eq!(fx.state(&waited), None);
    assert_eq!(fx.state(&off), None);
    assert!(!fx.host.home().exists(), "not even the folder");

    // Turned on again: they stay unsaved.
    fx.host.set(settings::TRANSCRIPT_AUTOSAVE, json!(true));
    fx.run();
    assert!(fx.files().is_empty());
}

/// «Тишина в записи»: not an error, and the live phrases are not used.
#[test]
fn a_silent_call_leaves_no_file_and_no_error() {
    let fx = Passes::new();
    let (call, recording) = fx.host.call("Тишина");
    fx.host.finish(&call);
    fx.host.refine(&recording, &[]);
    fx.run();
    assert_eq!(fx.state(&call), None);
    assert!(fx.files().is_empty());
    assert_eq!(fx.host.saved_count(), 0);
}

/// «Имя занято».
#[test]
fn a_taken_name_gets_a_number() {
    let fx = Passes::new();
    let (call, recording) = fx.host.call("Название");
    fx.host.refine(&recording, &["Точная"]);
    let name = fx.host.db(|db| Name::of(db, &call)).file(1, &Local);
    let folder = fx.host.default_folder();
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&name), "чужой").unwrap();
    fx.host.finish(&call);
    fx.run();
    assert_eq!(fx.files().len(), 2);
    assert_eq!(read(&folder, &name), "чужой");
    let path = fx.host.export(&call).unwrap().path.unwrap();
    assert!(path.ends_with(" (2).md"), "{path}");
}

/// «Диск отключён», «Повторить», «Папку сменили».
#[test]
fn a_missing_folder_fails_and_a_retry_goes_to_the_current_one() {
    let fx = Passes::new();
    let disk = fx.host.dir.path().join("disk");
    fx.host.choose(&disk);
    let (first, recording) = fx.host.call("Первый");
    fx.host.refine(&recording, &["Точная"]);
    fx.host.finish(&first);
    let (second, recording) = fx.host.call("Второй");
    fx.host.refine(&recording, &["Точная"]);
    fx.host.finish(&second);
    fx.run();
    for call in [&first, &second] {
        let export = fx.host.export(call).unwrap();
        assert_eq!(export.state, ExportState::Failed);
        let error = export.error.unwrap();
        assert!(error.contains(&disk.display().to_string()), "{error}");
    }
    assert!(!disk.exists(), "a chosen folder is never created");
    assert!(!fx.host.home().exists(), "nor is another one used");

    // A failed one is not tried by itself while the app runs.
    fs::create_dir(&disk).unwrap();
    fx.run();
    assert!(names(&disk).is_empty());

    fx.host.db(|db| transcript_exports::retry(db, &first));
    fx.run();
    assert_eq!(names(&disk).len(), 1);
    let export = fx.host.export(&first).unwrap();
    assert_eq!((export.state, export.error), (ExportState::Saved, None));

    let other = fx.host.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    fx.host.choose(&other);
    fx.host.db(|db| transcript_exports::retry(db, &second));
    fx.run();
    assert_eq!(names(&other).len(), 1);
    assert_eq!(names(&disk).len(), 1, "the first file stays where it was");
    assert_eq!(fx.host.saved_count(), 2);
}

/// «Следующий запуск»: one more try, and its failure shows like the first.
#[test]
fn a_new_start_tries_the_failed_ones_once() {
    let fx = Passes::new();
    let disk = fx.host.dir.path().join("disk");
    fx.host.choose(&disk);
    let (call, recording) = fx.host.call("Название");
    fx.host.refine(&recording, &["Точная"]);
    fx.host.finish(&call);
    fx.run();

    let fx = Passes::over(fx.host);
    fx.run();
    assert_eq!(fx.state(&call), Some(ExportState::Failed));

    fs::create_dir(&disk).unwrap();
    let fx = Passes::over(fx.host);
    fx.run();
    assert_eq!(fx.state(&call), Some(ExportState::Saved));
    assert_eq!(names(&disk).len(), 1);
}

/// `call-details`, «Удалить запись до конца уточнения»; `app-settings`,
/// «Расшифровка удалена по сроку хранения»; «Удалён звонок».
#[test]
fn deleted_data_leaves_the_files_and_drops_what_will_never_be() {
    let fx = Passes::new();
    let (saved, recording) = fx.host.call("Сохранён");
    fx.host.refine(&recording, &["Точная"]);
    fx.host.finish(&saved);
    let (waiting, unrefined) = fx.host.call("Ждёт");
    fx.host.finish(&waiting);
    fx.run();
    assert_eq!(fx.state(&waiting), Some(ExportState::Waiting));
    let files = fx.files();
    assert_eq!(files.len(), 1);

    fx.host
        .db(|db| recordings::mark_audio_deleted(db, &unrefined, 5_000));
    fx.run();
    assert_eq!(fx.state(&waiting), None);

    fx.host.set("transcriptRetention", json!("90"));
    let later = now_ms() + 400 * 24 * 60 * 60 * 1_000;
    let purged = fx.host.db(|db| retention::purge_at(db, later)).0;
    assert!(purged.transcripts.contains(&recording), "{purged:?}");
    fx.run();
    assert_eq!(fx.state(&saved), Some(ExportState::Saved));
    assert_eq!(fx.files(), files);

    fx.host.db(|db| calls::delete(db, &saved));
    fx.run();
    assert_eq!(fx.files(), files);
}

/// «Источник исчез во время записи»: the file is written, then the call is
/// looked at once more.
#[test]
fn a_file_whose_call_changed_while_it_was_written_goes() {
    let later = now_ms() + 400 * 24 * 60 * 60 * 1_000;
    type Meanwhile = Box<dyn Fn(&FakeHost, &str, &Path)>;
    let cases: [(&str, Meanwhile, Option<ExportState>, usize); 5] = [
        (
            "the call is deleted",
            Box::new(|host, call, _| {
                host.db(|db| calls::delete(db, call));
            }),
            None,
            0,
        ),
        (
            "the transcript is deleted",
            Box::new(move |host, _, _| {
                host.set("transcriptRetention", json!("90"));
                host.db(|db| retention::purge_at(db, later));
            }),
            None,
            0,
        ),
        (
            "the autosave is off",
            Box::new(|host, _, _| host.set(settings::TRANSCRIPT_AUTOSAVE, json!(false))),
            None,
            0,
        ),
        (
            "saved by hand elsewhere",
            Box::new(|host, call, _| {
                host.db(|db| transcript_exports::saved_by_hand(db, call, "/Стол.md"));
            }),
            Some(ExportState::Saved),
            0,
        ),
        (
            "saved by hand into the same file",
            Box::new(|host, call, path| {
                let path = path.to_string_lossy();
                host.db(|db| transcript_exports::saved_by_hand(db, call, &path));
            }),
            Some(ExportState::Saved),
            1,
        ),
    ];
    for (case, meanwhile, state, files) in cases {
        let fx = Passes::new();
        let (call, recording) = fx.host.call("Название");
        fx.host.refine(&recording, &["Точная"]);
        fx.host.finish(&call);
        let Step::Write(draft) = fx.host.db(|db| step(db, &call)) else {
            panic!("{case}: nothing to write");
        };
        let path = write(fx.host.as_ref(), &draft).unwrap();
        meanwhile(&fx.host, &call, &path);
        keep(fx.host.as_ref(), &call, &draft, &path).unwrap();
        assert_eq!(fx.files().len(), files, "{case}");
        assert_eq!(fx.state(&call), state, "{case}");
        assert_eq!(fx.host.saved_count(), 0, "{case}");
    }
}

/* The tasks */

fn news(recording_id: &str, state: RefineState) -> TranscriptRefine {
    TranscriptRefine {
        recording_id: recording_id.to_owned(),
        progress: 100,
        state,
    }
}

fn start(host: &Arc<FakeHost>) -> (Exporter, Sender<TranscriptRefine>) {
    let (refiner, refining) = channel(8);
    let exporter = Exporter::start(Arc::clone(host) as Arc<dyn ExportHost>, refining);
    (exporter, refiner)
}

#[test]
fn the_end_of_a_call_and_of_the_second_pass_wake_it() {
    let host = FakeHost::new();
    let (exporter, refiner) = start(&host);

    let (first, recording) = host.call("Первый");
    host.refine(&recording, &["Точная"]);
    host.finish(&first);
    exporter.wake();
    eventually("the call that finished", || host.saved_count() == 1);

    let (second, recording) = host.call("Второй");
    host.finish(&second);
    host.refine(&recording, &["Точная"]);
    refiner.send(news(&recording, RefineState::Done)).unwrap();
    eventually("the second pass", || host.saved_count() == 2);
    assert_eq!(names(&host.default_folder()).len(), 2);
}

/// The second pass ends without a write to the call: the windows hear that
/// what can be saved changed, also of a call that does not wait.
#[test]
fn a_failed_second_pass_tells_the_windows() {
    let host = FakeHost::new();
    host.set(settings::TRANSCRIPT_AUTOSAVE, json!(false));
    let (_exporter, refiner) = start(&host);
    let (call, recording) = host.call("Старый");
    host.finish(&call);
    host.pass(&recording, TranscriptState::Failed);
    refiner
        .send(news(&recording, RefineState::Refining))
        .unwrap();
    refiner.send(news(&recording, RefineState::Failed)).unwrap();
    eventually("the event", || !host.data.lock().unwrap().is_empty());
    let events = host.data.lock().unwrap().clone();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].entity, &events[0].id),
        (Entity::TranscriptExport, &call)
    );
    assert!(events[0].project_id.is_some());
}

/// «Приложение закрыли во время уточнения».
#[test]
fn a_call_that_waited_for_a_restart_is_saved_after_it() {
    let host = FakeHost::new();
    let (first_run, refiner) = start(&host);
    let (call, recording) = host.call("Название");
    host.pass(&recording, TranscriptState::Refining);
    host.finish(&call);
    first_run.wake();
    drop((first_run, refiner));

    let (_second_run, refiner) = start(&host);
    host.refine(&recording, &["Точная"]);
    refiner.send(news(&recording, RefineState::Done)).unwrap();
    eventually("saved", || host.saved_count() == 1);
    assert_eq!(names(&host.default_folder()).len(), 1);
}
