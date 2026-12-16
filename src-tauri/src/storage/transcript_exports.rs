//! Whether a call's transcript is in a file (transcript-export design.md,
//! decision 1).
//!
//! One row per call: `waiting` from the moment the call finished with the
//! autosave on, then `saved` or `failed`. A call without a row was never
//! saved and will not be by itself. The rows are a queue that survives a
//! restart; `crate::transcript_export` works through it.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::{calls, now_ms, settings};
use crate::{
    error::CommandResult,
    events::{Change, DataChanged, Entity},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExportState {
    /// The second pass or the write is ahead.
    Waiting,
    Saved,
    /// The autosave could not write the file.
    Failed,
}

impl ExportState {
    fn parse(text: &str) -> rusqlite::Result<Self> {
        match text {
            "waiting" => Ok(Self::Waiting),
            "saved" => Ok(Self::Saved),
            "failed" => Ok(Self::Failed),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown transcript export state {other}").into(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    pub call_id: String,
    pub state: ExportState,
    /// Saved by itself, not from the page «Расшифровка».
    pub auto: bool,
    pub path: Option<String>,
    pub saved_at: Option<i64>,
    pub error: Option<String>,
}

const SELECT: &str = "SELECT call_id, state, auto, path, saved_at, error FROM transcript_exports";

fn from_row(row: &Row) -> rusqlite::Result<Export> {
    let state: String = row.get(1)?;
    Ok(Export {
        call_id: row.get(0)?,
        state: ExportState::parse(&state)?,
        auto: row.get(2)?,
        path: row.get(3)?,
        saved_at: row.get(4)?,
        error: row.get(5)?,
    })
}

/// The `transcriptExport` event of the call; nothing for a call deleted
/// meanwhile.
fn changed(
    connection: &Connection,
    call_id: &str,
    change: Change,
) -> CommandResult<Vec<DataChanged>> {
    let project_id = calls::project_of(connection, call_id)?;
    Ok(vec![DataChanged::new(
        Entity::TranscriptExport,
        call_id,
        project_id.as_deref(),
        change,
    )])
}

/// The call has just become `finished`: its transcript waits to be saved,
/// if the autosave is on. A call that has a row keeps it.
pub fn wait(connection: &Connection, call_id: &str) -> CommandResult<Vec<DataChanged>> {
    if !settings::transcript_autosave(&settings::get(connection)?) {
        return Ok(Vec::new());
    }
    let added = connection.execute(
        "INSERT INTO transcript_exports (call_id, state, auto, updated_at)
         VALUES (?1, 'waiting', 1, ?2)
         ON CONFLICT (call_id) DO NOTHING",
        params![call_id, now_ms()],
    )?;
    if added == 0 {
        return Ok(Vec::new());
    }
    changed(connection, call_id, Change::Created)
}

pub fn get(connection: &Connection, call_id: &str) -> CommandResult<Option<Export>> {
    Ok(connection
        .query_row(&format!("{SELECT} WHERE call_id = ?1"), [call_id], from_row)
        .optional()?)
}

/// The rows of the autosave not saved yet (`waiting` and `failed`), the
/// newest call first.
pub fn pending(connection: &Connection) -> CommandResult<Vec<Export>> {
    let mut statement = connection.prepare(&format!(
        "{SELECT} WHERE state IN ('waiting', 'failed')
          ORDER BY (SELECT coalesce(c.started_at, c.created_at) FROM calls c
                     WHERE c.id = call_id) DESC, call_id DESC"
    ))?;
    let rows = statement.query_map([], from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The path of the last file saved by itself.
pub fn last_autosaved(connection: &Connection) -> CommandResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT path FROM transcript_exports WHERE state = 'saved' AND auto = 1
              ORDER BY saved_at DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

/// Whether some call's transcript was saved into `path`.
pub fn is_saved_at(connection: &Connection, path: &str) -> CommandResult<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM transcript_exports WHERE path = ?1)",
        [path],
        |row| row.get(0),
    )?)
}

/// `path` now holds the transcript of `call_id`: a call saved there before
/// has no file any more, and its row goes.
fn take_path(
    connection: &Connection,
    call_id: &str,
    path: &str,
) -> CommandResult<Vec<DataChanged>> {
    let mut statement = connection.prepare(
        "DELETE FROM transcript_exports WHERE path = ?1 AND call_id <> ?2 RETURNING call_id",
    )?;
    let rows = statement.query_map([path, call_id], |row| row.get(0))?;
    let replaced: Vec<String> = rows.collect::<Result<_, _>>()?;
    let mut events = Vec::new();
    for id in &replaced {
        events.extend(changed(connection, id, Change::Deleted)?);
    }
    Ok(events)
}

/// `waiting` → `saved` by the autosave. Nothing when the row is gone or no
/// longer waits (the manager saved it by hand meanwhile).
pub fn autosaved(
    connection: &Connection,
    call_id: &str,
    path: &str,
) -> CommandResult<Vec<DataChanged>> {
    let now = now_ms();
    let updated = connection.execute(
        "UPDATE transcript_exports SET state = 'saved', path = ?2, saved_at = ?3, updated_at = ?3
          WHERE call_id = ?1 AND state = 'waiting'",
        params![call_id, path, now],
    )?;
    if updated == 0 {
        return Ok(Vec::new());
    }
    let mut events = take_path(connection, call_id, path)?;
    events.extend(changed(connection, call_id, Change::Updated)?);
    Ok(events)
}

/// `waiting` → `failed` with what the manager reads.
pub fn fail(
    connection: &Connection,
    call_id: &str,
    error: &str,
) -> CommandResult<Vec<DataChanged>> {
    let updated = connection.execute(
        "UPDATE transcript_exports SET state = 'failed', error = ?2, updated_at = ?3
          WHERE call_id = ?1 AND state = 'waiting'",
        params![call_id, error, now_ms()],
    )?;
    if updated == 0 {
        return Ok(Vec::new());
    }
    changed(connection, call_id, Change::Updated)
}

/// `failed` → `waiting` («Повторить»). Nothing for any other state.
pub fn retry(connection: &Connection, call_id: &str) -> CommandResult<Vec<DataChanged>> {
    let updated = connection.execute(
        "UPDATE transcript_exports SET state = 'waiting', error = NULL, updated_at = ?2
          WHERE call_id = ?1 AND state = 'failed'",
        params![call_id, now_ms()],
    )?;
    if updated == 0 {
        return Ok(Vec::new());
    }
    changed(connection, call_id, Change::Updated)
}

/// Every `failed` → `waiting`: the one try of a new start.
pub fn retry_all(connection: &Connection) -> CommandResult<Vec<DataChanged>> {
    let mut events = Vec::new();
    for export in pending(connection)? {
        events.extend(retry(connection, &export.call_id)?);
    }
    Ok(events)
}

/// The call will not be saved by itself: its `waiting` row goes.
pub fn drop_waiting(connection: &Connection, call_id: &str) -> CommandResult<Vec<DataChanged>> {
    let deleted = connection.execute(
        "DELETE FROM transcript_exports WHERE call_id = ?1 AND state = 'waiting'",
        [call_id],
    )?;
    if deleted == 0 {
        return Ok(Vec::new());
    }
    changed(connection, call_id, Change::Deleted)
}

/// The manager saved the transcript into `path`, whatever the row was.
pub fn saved_by_hand(
    connection: &Connection,
    call_id: &str,
    path: &str,
) -> CommandResult<Vec<DataChanged>> {
    connection.execute(
        "INSERT INTO transcript_exports (call_id, state, auto, path, saved_at, updated_at)
         VALUES (?1, 'saved', 0, ?2, ?3, ?3)
         ON CONFLICT (call_id) DO UPDATE SET
           state = 'saved', auto = 0, path = excluded.path, saved_at = excluded.saved_at,
           error = NULL, updated_at = excluded.updated_at",
        params![call_id, path, now_ms()],
    )?;
    let mut events = take_path(connection, call_id, path)?;
    events.extend(changed(connection, call_id, Change::Updated)?);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use rusqlite_migration::Migrations;
    use serde_json::json;

    use super::*;
    use crate::storage::{
        DATABASE_FILE, MIGRATION_LIST, MIGRATIONS,
        calls::{CallCreate, CallStatus, CallUpdate},
        data, open, open_in_memory,
        settings::{SettingsMap, TRANSCRIPT_AUTOSAVE},
    };

    fn call(connection: &Connection) -> String {
        calls::create(connection, CallCreate::default())
            .unwrap()
            .0
            .id
    }

    fn set_status(connection: &Connection, id: &str, status: CallStatus) -> Vec<DataChanged> {
        let patch = CallUpdate {
            status: Some(status),
            ..CallUpdate::default()
        };
        calls::update(connection, id, patch).unwrap().1
    }

    fn autosave(connection: &Connection, on: bool) {
        let patch = SettingsMap::from([(TRANSCRIPT_AUTOSAVE.to_owned(), json!(on))]);
        settings::put(connection, &patch).unwrap();
    }

    fn state(connection: &Connection, id: &str) -> Option<ExportState> {
        get(connection, id).unwrap().map(|export| export.state)
    }

    /// `transcript-export`, «Автосохранение только новых звонков».
    #[test]
    fn only_a_call_that_finishes_with_the_autosave_on_waits() {
        let connection = open_in_memory().unwrap();
        let first = call(&connection);
        set_status(&connection, &first, CallStatus::Finishing);
        assert_eq!(state(&connection, &first), None);
        let events = set_status(&connection, &first, CallStatus::Finished);
        assert_eq!(state(&connection, &first), Some(ExportState::Waiting));
        assert!(events.contains(&DataChanged::new(
            Entity::TranscriptExport,
            &first,
            None,
            Change::Created
        )));

        autosave(&connection, false);
        let off = call(&connection);
        let events = set_status(&connection, &off, CallStatus::Finished);
        assert_eq!(state(&connection, &off), None);
        assert_eq!(events.len(), 1);

        // An edit of a finished call is not its end.
        autosave(&connection, true);
        set_status(&connection, &off, CallStatus::Finished);
        let patch = CallUpdate {
            title: Some("Название".to_owned()),
            ..CallUpdate::default()
        };
        calls::update(&connection, &off, patch).unwrap();
        assert_eq!(state(&connection, &off), None);
    }

    #[test]
    fn a_call_left_by_a_crash_waits_too() {
        let connection = open_in_memory().unwrap();
        let live = call(&connection);
        calls::finish_stale(&connection, 5_000).unwrap();
        assert_eq!(state(&connection, &live), Some(ExportState::Waiting));

        autosave(&connection, false);
        let off = call(&connection);
        calls::finish_stale(&connection, 6_000).unwrap();
        assert_eq!(state(&connection, &off), None);
    }

    /// A start cut short while it finishes the calls finishes them again.
    #[test]
    fn a_call_left_by_a_crash_ends_and_waits_together() {
        let connection = open_in_memory().unwrap();
        let live = call(&connection);
        connection
            .execute_batch(
                "CREATE TEMP TRIGGER broken BEFORE INSERT ON main.transcript_exports
                 BEGIN SELECT raise(ABORT, 'broken'); END;",
            )
            .unwrap();
        assert!(calls::finish_stale(&connection, 5_000).is_err());
        assert_ne!(
            calls::get(&connection, &live).unwrap().status,
            CallStatus::Finished
        );

        connection.execute_batch("DROP TRIGGER broken;").unwrap();
        calls::finish_stale(&connection, 6_000).unwrap();
        assert_eq!(state(&connection, &live), Some(ExportState::Waiting));
    }

    /// `transcript-export`, «Файл другого звонка заменён».
    #[test]
    fn a_file_belongs_to_the_last_call_saved_into_it() {
        let connection = open_in_memory().unwrap();
        let [first, second, third] = [(); 3].map(|()| call(&connection));
        saved_by_hand(&connection, &first, "/a.md").unwrap();
        let events = saved_by_hand(&connection, &second, "/a.md").unwrap();
        let event = |id: &str, change| DataChanged::new(Entity::TranscriptExport, id, None, change);
        assert_eq!(
            events,
            [
                event(&first, Change::Deleted),
                event(&second, Change::Updated)
            ]
        );
        assert_eq!(state(&connection, &first), None);
        assert!(is_saved_at(&connection, "/a.md").unwrap());

        // The manager moved the file away, and its name was free again.
        set_status(&connection, &third, CallStatus::Finished);
        autosaved(&connection, &third, "/a.md").unwrap();
        assert_eq!(state(&connection, &second), None);
        assert_eq!(state(&connection, &third), Some(ExportState::Saved));

        // Saved again into its own file.
        saved_by_hand(&connection, &third, "/a.md").unwrap();
        assert_eq!(state(&connection, &third), Some(ExportState::Saved));
    }

    /// `transcript-export`, «Первый запуск после обновления».
    #[test]
    fn migration_0014_leaves_the_old_calls_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DATABASE_FILE);
        {
            let v13 = Migrations::from_slice(&MIGRATION_LIST[..13]);
            let connection = open(&path, &v13).unwrap();
            connection
                .execute_batch(
                    "INSERT INTO calls (id, title, status, created_at, updated_at)
                       VALUES ('old', 'Старый', 'finished', 1, 1);",
                )
                .unwrap();
        }
        let connection = open(&path, &MIGRATIONS).unwrap();
        calls::finish_stale(&connection, 9_000).unwrap();
        let rows: i64 = connection
            .query_row("SELECT count(*) FROM transcript_exports", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(calls::get(&connection, "old").unwrap().title, "Старый");
    }

    #[test]
    fn the_row_goes_with_its_call_and_with_everything() {
        let mut connection = open_in_memory().unwrap();
        let first = call(&connection);
        set_status(&connection, &first, CallStatus::Finished);
        calls::delete(&connection, &first).unwrap();
        assert_eq!(state(&connection, &first), None);

        let second = call(&connection);
        set_status(&connection, &second, CallStatus::Finished);
        let transaction = connection.transaction().unwrap();
        data::delete_all(&transaction).unwrap();
        transaction.commit().unwrap();
        assert!(pending(&connection).unwrap().is_empty());
    }

    #[test]
    fn a_row_goes_from_waiting_to_its_end() {
        let connection = open_in_memory().unwrap();
        let id = call(&connection);
        // Nothing waits: nothing to mark.
        assert!(autosaved(&connection, &id, "/a.md").unwrap().is_empty());
        assert!(retry(&connection, &id).unwrap().is_empty());

        set_status(&connection, &id, CallStatus::Finished);
        fail(&connection, &id, "Папка не найдена").unwrap();
        let failed = get(&connection, &id).unwrap().unwrap();
        assert_eq!(failed.state, ExportState::Failed);
        assert_eq!(failed.error.as_deref(), Some("Папка не найдена"));
        assert_eq!(pending(&connection).unwrap(), vec![failed]);
        // A failed row is not dropped as a waiting one.
        assert!(drop_waiting(&connection, &id).unwrap().is_empty());

        assert_eq!(retry_all(&connection).unwrap().len(), 1);
        assert_eq!(autosaved(&connection, &id, "/a.md").unwrap().len(), 1);
        let saved = get(&connection, &id).unwrap().unwrap();
        assert_eq!(saved.path.as_deref(), Some("/a.md"));
        assert!(saved.auto);
        assert!(pending(&connection).unwrap().is_empty());
        assert_eq!(
            last_autosaved(&connection).unwrap().as_deref(),
            Some("/a.md")
        );

        saved_by_hand(&connection, &id, "/b.md").unwrap();
        let by_hand = get(&connection, &id).unwrap().unwrap();
        assert_eq!(by_hand.path.as_deref(), Some("/b.md"));
        assert!(!by_hand.auto);
        assert_eq!(last_autosaved(&connection).unwrap(), None);
    }
}
