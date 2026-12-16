//! Whether a call's transcript can be in a file (transcript-export
//! design.md, decision 3): one rule for the autosave, the page, the card and
//! the history.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    error::CommandResult,
    storage::{
        calls::{self, CallStatus},
        recordings::{self, Recording, TranscriptState},
        transcript::{self, TranscriptPass},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TranscriptAvailability {
    /// The call is not over, or its second pass is ahead.
    NotReady,
    /// The second pass of a recording failed or was never made, and can be
    /// run: the audio is there.
    RefineFailed,
    /// There is no refined transcript and there will be none.
    Unavailable {
        reason: UnavailableReason,
    },
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UnavailableReason {
    NoRecordings,
    /// The retention period deleted the transcript.
    TranscriptDeleted,
    /// The audio was deleted before the second pass was done.
    AudioDeleted,
    /// The second pass recognized nothing.
    NoPhrases,
}

/// `NotFound` for an unknown call.
pub fn availability(
    connection: &Connection,
    call_id: &str,
) -> CommandResult<TranscriptAvailability> {
    use TranscriptAvailability::{NotReady, Ready, RefineFailed, Unavailable};

    if calls::get(connection, call_id)?.status != CallStatus::Finished {
        return Ok(NotReady);
    }
    let recordings = recordings::for_call(connection, call_id)?;
    let unavailable = |reason| Ok(Unavailable { reason });
    if recordings.is_empty() {
        return unavailable(UnavailableReason::NoRecordings);
    }
    if recordings
        .iter()
        .any(|recording| recording.transcript_deleted_at.is_some())
    {
        return unavailable(UnavailableReason::TranscriptDeleted);
    }
    let unrefined: Vec<&Recording> = recordings
        .iter()
        .filter(|recording| recording.transcript_state != TranscriptState::Refined)
        .collect();
    if unrefined
        .iter()
        .any(|recording| recording.audio_deleted_at.is_some())
    {
        return unavailable(UnavailableReason::AudioDeleted);
    }
    if unrefined.iter().any(|recording| {
        matches!(
            recording.transcript_state,
            TranscriptState::Live | TranscriptState::Refining
        )
    }) {
        return Ok(NotReady);
    }
    if !unrefined.is_empty() {
        return Ok(RefineFailed);
    }
    for recording in &recordings {
        if !transcript::of_pass(connection, &recording.id, TranscriptPass::Refined)?.is_empty() {
            return Ok(Ready);
        }
    }
    unavailable(UnavailableReason::NoPhrases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{
        calls::{CallCreate, CallUpdate},
        open_in_memory,
        recordings::{RecordingFiles, RecordingLinks},
        transcript::{SegmentInput, TranscriptChannel},
    };

    /// A recording of the table below.
    #[derive(Clone, Copy)]
    struct Rec {
        state: TranscriptState,
        audio: bool,
        /// Phrases of its refined pass.
        phrases: usize,
        transcript_deleted: bool,
    }

    const fn rec(state: TranscriptState) -> Rec {
        Rec {
            state,
            audio: true,
            phrases: matches!(state, TranscriptState::Refined) as usize,
            transcript_deleted: false,
        }
    }

    const fn no_audio(state: TranscriptState) -> Rec {
        Rec {
            audio: false,
            ..rec(state)
        }
    }

    fn phrase() -> SegmentInput {
        SegmentInput {
            channel: TranscriptChannel::Others,
            start_ms: 0,
            end_ms: 500,
            text: "Фраза".to_owned(),
        }
    }

    fn of(status: CallStatus, recs: &[Rec]) -> TranscriptAvailability {
        let connection = open_in_memory().unwrap();
        let call_id = calls::create(&connection, CallCreate::default())
            .unwrap()
            .0
            .id;
        for rec in recs {
            let links = RecordingLinks::call(&call_id);
            let id = recordings::create(&connection, &links, 1_000, |id| RecordingFiles {
                me: format!("{id}/me"),
                others: format!("{id}/others"),
            })
            .unwrap();
            recordings::finish(&connection, &id, 2_000).unwrap();
            // The live pass always has phrases: it must not count.
            transcript::append_live(&connection, &id, phrase()).unwrap();
            let refined = vec![phrase(); rec.phrases];
            transcript::replace_refined(&connection, &id, refined).unwrap();
            if !rec.audio {
                recordings::mark_audio_deleted(&connection, &id, 3_000).unwrap();
            }
            recordings::set_transcript_state(&connection, &id, rec.state).unwrap();
            if rec.transcript_deleted {
                connection
                    .execute(
                        "UPDATE recordings SET transcript_deleted_at = 4000 WHERE id = ?1",
                        [&id],
                    )
                    .unwrap();
            }
        }
        let patch = CallUpdate {
            status: Some(status),
            ..CallUpdate::default()
        };
        calls::update(&connection, &call_id, patch).unwrap();
        availability(&connection, &call_id).unwrap()
    }

    #[test]
    fn every_answer() {
        use TranscriptAvailability::{NotReady, Ready, RefineFailed, Unavailable};
        use TranscriptState::{Failed, Live, Refined, Refining, Skipped};

        let unavailable = |reason| Unavailable { reason };
        let silent = Rec {
            phrases: 0,
            ..rec(Refined)
        };
        let deleted = Rec {
            transcript_deleted: true,
            ..rec(Refined)
        };
        let table: &[(&str, &[Rec], TranscriptAvailability)] = &[
            ("refined", &[rec(Refined)], Ready),
            ("two refined", &[rec(Refined), rec(Refined)], Ready),
            ("refined, audio deleted", &[no_audio(Refined)], Ready),
            ("one of two is silent", &[silent, rec(Refined)], Ready),
            ("queued", &[rec(Live)], NotReady),
            ("running", &[rec(Refining)], NotReady),
            ("one of two", &[rec(Refined), rec(Live)], NotReady),
            (
                "one runs, one failed",
                &[rec(Failed), rec(Refining)],
                NotReady,
            ),
            ("failed", &[rec(Failed)], RefineFailed),
            ("never made", &[rec(Skipped)], RefineFailed),
            (
                "one refined, one failed",
                &[rec(Refined), rec(Failed)],
                RefineFailed,
            ),
            (
                "no recordings",
                &[],
                unavailable(UnavailableReason::NoRecordings),
            ),
            (
                "failed without audio",
                &[no_audio(Failed)],
                unavailable(UnavailableReason::AudioDeleted),
            ),
            (
                "one runs, one lost its audio",
                &[rec(Refining), no_audio(Failed)],
                unavailable(UnavailableReason::AudioDeleted),
            ),
            (
                "refined, only live phrases",
                &[silent],
                unavailable(UnavailableReason::NoPhrases),
            ),
            (
                "deleted by the retention period",
                &[deleted],
                unavailable(UnavailableReason::TranscriptDeleted),
            ),
        ];
        for (name, recs, expected) in table {
            assert_eq!(of(CallStatus::Finished, recs), *expected, "{name}");
        }
        // «Завершение ещё можно отменить».
        assert_eq!(of(CallStatus::Finishing, &[rec(Refined)]), NotReady);
        assert_eq!(of(CallStatus::Live, &[no_audio(Failed)]), NotReady);
    }
}
