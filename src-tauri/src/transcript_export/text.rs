//! What the file of a call holds and how it is called
//! (transcript-export design.md, decisions 4 and 5).
//!
//! Only the second pass is read: the live transcript never gets into a
//! file, not even when the refined one is empty. The turns are those of the
//! page «Расшифровка» (`buildTranscript`), except that a new topic does not
//! start one; `turns.fixture.json` holds both sides to the same rule.

use std::fmt::Display;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension};

use crate::{
    error::CommandResult,
    export_file::{clean_name, numbered},
    storage::{
        calls, projects, recordings,
        transcript::{self, TranscriptChannel, TranscriptPass},
    },
};

/// What one side said until the other began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub channel: TranscriptChannel,
    /// Milliseconds since the Unix epoch.
    pub at: i64,
    pub text: String,
}

/// A phrase of a recording, in time order.
struct Phrase {
    channel: TranscriptChannel,
    at: i64,
    text: String,
}

/// Joins the adjacent phrases of one channel of a recording; every
/// recording starts a new turn.
fn join(recordings: impl IntoIterator<Item = Vec<Phrase>>) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for phrases in recordings {
        let first = turns.len();
        for phrase in phrases {
            // One line per turn.
            let text = phrase.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            match turns[first..].last_mut() {
                Some(last) if last.channel == phrase.channel => {
                    last.text.push(' ');
                    last.text.push_str(&text);
                }
                _ => turns.push(Turn {
                    channel: phrase.channel,
                    at: phrase.at,
                    text,
                }),
            }
        }
    }
    turns
}

/// The turns of the refined transcript of every recording of the call, in
/// the order they were said; none without a refined phrase. `NotFound` for
/// an unknown call.
pub fn turns(connection: &Connection, call_id: &str) -> CommandResult<Vec<Turn>> {
    let mut by_recording = Vec::new();
    for recording in recordings::for_call(connection, call_id)? {
        let segments = transcript::of_pass(connection, &recording.id, TranscriptPass::Refined)?;
        by_recording.push(
            segments
                .into_iter()
                .map(|segment| Phrase {
                    channel: segment.channel,
                    at: recording.started_at + segment.start_ms,
                    text: segment.text,
                })
                .collect(),
        );
    }
    Ok(join(by_recording))
}

fn local<Z: TimeZone>(ms: i64, zone: &Z) -> DateTime<Z> {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .with_timezone(zone)
}

/// `**Клиент** (14:12:21): …`, a blank line between the turns, the times in
/// `zone`.
pub fn markdown<Z: TimeZone>(turns: &[Turn], zone: &Z) -> String
where
    Z::Offset: Display,
{
    let lines: Vec<String> = turns
        .iter()
        .map(|turn| {
            let speaker = match turn.channel {
                TranscriptChannel::Me => "Вы",
                TranscriptChannel::Others => "Клиент",
            };
            let time = local(turn.at, zone).format("%H:%M:%S");
            format!("**{speaker}** ({time}): {}\n", turn.text)
        })
        .collect();
    lines.join("\n")
}

/// What the file of a call is called after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    started_at: i64,
    project: Option<String>,
    title: String,
}

impl Name {
    /// The call's title, else its summary's. Not a topic, as the history
    /// shows: that does not name the call. `NotFound` for an unknown call.
    pub fn of(connection: &Connection, call_id: &str) -> CommandResult<Self> {
        let call = calls::get(connection, call_id)?;
        let project = match &call.project_id {
            Some(id) => Some(projects::get(connection, id)?.name),
            None => None,
        };
        let mut title = call.title.trim().to_owned();
        if title.is_empty() {
            title = connection
                .query_row(
                    "SELECT title FROM call_summaries WHERE call_id = ?1",
                    [call_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default();
        }
        Ok(Self {
            started_at: call.started_at.unwrap_or(call.created_at),
            project,
            title: title.trim().to_owned(),
        })
    }

    /// The call's title, or its project's without one: what the windows
    /// call it.
    pub fn title(&self) -> &str {
        match &self.project {
            Some(project) if self.title.is_empty() => project,
            _ if self.title.is_empty() => NO_PROJECT,
            _ => &self.title,
        }
    }

    /// `2026-12-16 14-05 Обменник — Интеграция с CRM.md`, the date and time
    /// in `zone`; `copy` from 2 adds « (2)».
    pub fn file<Z: TimeZone>(&self, copy: u32, zone: &Z) -> String
    where
        Z::Offset: Display,
    {
        let started = local(self.started_at, zone).format("%Y-%m-%d %H-%M");
        let project = self.project.as_deref().map(clean_name).unwrap_or_default();
        let project = if project.is_empty() {
            NO_PROJECT
        } else {
            &project
        };
        let title = clean_name(&self.title);
        let stem = if title.is_empty() {
            format!("{started} {project}")
        } else {
            format!("{started} {project} — {title}")
        };
        numbered(&stem, copy)
    }
}

const NO_PROJECT: &str = "Без проекта";

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use serde::Deserialize;

    use super::*;
    use crate::storage::{open_in_memory, transcript::SegmentInput};

    const FIXTURE: &str = include_str!("turns.fixture.json");

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        utc_offset_hours: i32,
        recordings: Vec<FixtureRecording>,
        turns: Vec<FixtureTurn>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureRecording {
        started_at: i64,
        segments: Vec<FixtureSegment>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureSegment {
        channel: TranscriptChannel,
        start_ms: i64,
        text: String,
    }

    #[derive(Deserialize)]
    struct FixtureTurn {
        channel: TranscriptChannel,
        at: i64,
        text: String,
    }

    fn fixture() -> Fixture {
        serde_json::from_str(FIXTURE).unwrap()
    }

    fn zone() -> FixedOffset {
        FixedOffset::east_opt(2 * 3_600).unwrap()
    }

    /// 16 December 2026, 14:05 in [`zone`].
    const STARTED: i64 = 1_797_422_700_000;

    fn name(project: Option<&str>, title: &str) -> Name {
        Name {
            started_at: STARTED,
            project: project.map(str::to_owned),
            title: title.to_owned(),
        }
    }

    /// `transcript-export`, «Две фразы клиента подряд», «Звонок из двух
    /// записей»: the turns of the shared fixture, from the database.
    #[test]
    fn the_turns_are_those_of_the_page() {
        let fixture = fixture();
        let connection = open_in_memory().unwrap();
        let call_id = calls::create(&connection, calls::CallCreate::default())
            .unwrap()
            .0
            .id;
        for recording in &fixture.recordings {
            let id = recordings::create(
                &connection,
                &recordings::RecordingLinks::call(&call_id),
                recording.started_at,
                |id| recordings::RecordingFiles {
                    me: format!("{id}/me"),
                    others: format!("{id}/others"),
                },
            )
            .unwrap();
            let segments = recording
                .segments
                .iter()
                .map(|segment| SegmentInput {
                    channel: segment.channel,
                    start_ms: segment.start_ms,
                    end_ms: segment.start_ms + 500,
                    text: segment.text.clone(),
                })
                .collect();
            transcript::replace_refined(&connection, &id, segments).unwrap();
        }
        let expected: Vec<Turn> = fixture
            .turns
            .into_iter()
            .map(|turn| Turn {
                channel: turn.channel,
                at: turn.at,
                text: turn.text,
            })
            .collect();
        let turns = turns(&connection, &call_id).unwrap();
        assert_eq!(turns, expected);

        let zone = FixedOffset::east_opt(fixture.utc_offset_hours * 3_600).unwrap();
        assert_eq!(
            markdown(&turns, &zone),
            "**Клиент** (14:12:21): Заявки приходят из формы. Менеджер заносит их в CRM руками.\n\
             \n\
             **Вы** (14:12:40): Сколько их в день?\n\
             \n\
             **Клиент** (14:12:44): Около сорока.\n\
             \n\
             **Клиент** (14:40:02): Вернулись, продолжим.\n\
             \n\
             **Вы** (14:40:05): Да. Что с правами?\n"
        );
    }

    /// `transcript-export`, «Только точная расшифровка».
    #[test]
    fn the_live_pass_gives_no_turns() {
        let connection = open_in_memory().unwrap();
        let call_id = calls::create(&connection, calls::CallCreate::default())
            .unwrap()
            .0
            .id;
        let links = recordings::RecordingLinks::call(&call_id);
        let id = recordings::create(&connection, &links, STARTED, |_| {
            recordings::RecordingFiles {
                me: "me".to_owned(),
                others: "others".to_owned(),
            }
        })
        .unwrap();
        let phrase = SegmentInput {
            channel: TranscriptChannel::Others,
            start_ms: 0,
            end_ms: 500,
            text: "Живая фраза".to_owned(),
        };
        transcript::append_live(&connection, &id, phrase).unwrap();
        assert!(turns(&connection, &call_id).unwrap().is_empty());
        // Refined, and nothing recognized: the page falls back to the live
        // pass, the file does not.
        transcript::replace_refined(&connection, &id, Vec::new()).unwrap();
        assert!(turns(&connection, &call_id).unwrap().is_empty());
    }

    #[test]
    fn a_phrase_stays_on_one_line_and_an_empty_one_is_left_out() {
        let phrase = |channel, text: &str| Phrase {
            channel,
            at: STARTED,
            text: text.to_owned(),
        };
        let turns = join([vec![
            phrase(TranscriptChannel::Others, "Первая\nстрока"),
            phrase(TranscriptChannel::Me, "  "),
            phrase(TranscriptChannel::Others, "вторая"),
        ]]);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].text, "Первая строка вторая");
    }

    #[test]
    fn the_file_is_named_after_the_time_the_project_and_the_call() {
        let file = |project, title| name(project, title).file(1, &zone());
        assert_eq!(
            file(Some("Обменник"), "Интеграция с CRM"),
            "2026-12-16 14-05 Обменник — Интеграция с CRM.md"
        );
        // «Итоги не собрались».
        assert_eq!(file(Some("Обменник"), ""), "2026-12-16 14-05 Обменник.md");
        // «Звонок без проекта».
        assert_eq!(
            file(None, "Знакомство"),
            "2026-12-16 14-05 Без проекта — Знакомство.md"
        );
        // «Запрещённые символы».
        assert_eq!(
            file(Some("Обменник"), "CRM: импорт/экспорт?"),
            "2026-12-16 14-05 Обменник — CRM импортэкспорт.md"
        );
        assert_eq!(file(Some("???"), "/"), "2026-12-16 14-05 Без проекта.md");
        assert_eq!(
            name(Some("Обменник"), "").file(2, &zone()),
            "2026-12-16 14-05 Обменник (2).md"
        );
    }

    #[test]
    fn the_title_is_the_calls_then_the_summarys() {
        let connection = open_in_memory().unwrap();
        let project = projects::create(
            &connection,
            projects::ProjectCreate {
                name: "Обменник".to_owned(),
                ..projects::ProjectCreate::default()
            },
        )
        .unwrap()
        .0;
        let input = calls::CallCreate {
            project_id: Some(project.id),
            started_at: Some(STARTED),
            ..calls::CallCreate::default()
        };
        let call_id = calls::create(&connection, input).unwrap().0.id;
        assert_eq!(
            Name::of(&connection, &call_id).unwrap(),
            name(Some("Обменник"), "")
        );
        assert_eq!(Name::of(&connection, &call_id).unwrap().title(), "Обменник");

        connection
            .execute(
                "INSERT INTO call_summaries (call_id, state, title, content, built_at, created_at, updated_at)
                 VALUES (?1, 'ready', ' Интеграция с CRM ', '{}', 1, 1, 1)",
                [&call_id],
            )
            .unwrap();
        assert_eq!(
            Name::of(&connection, &call_id).unwrap(),
            name(Some("Обменник"), "Интеграция с CRM")
        );

        let patch = calls::CallUpdate {
            title: Some("Своё".to_owned()),
            ..calls::CallUpdate::default()
        };
        calls::update(&connection, &call_id, patch).unwrap();
        assert_eq!(Name::of(&connection, &call_id).unwrap().title(), "Своё");
    }
}
