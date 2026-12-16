//! The refined transcript of a call as a Markdown file (transcript-export):
//! saved by itself once the call is over and its second pass is done, or by
//! the manager from the page «Расшифровка».

pub mod app;
pub mod availability;
pub mod commands;
pub mod exporter;
pub mod manual;
pub mod text;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

pub use app::{exporter_for_app, wake};

/// The transcript of a call was saved to a file by itself, «Повторить»
/// included: the main window says so. What the manager saves by hand sends
/// none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSaved {
    pub call_id: String,
    /// The call's title, or its project's name without one.
    pub title: String,
    pub path: String,
}

#[cfg(test)]
mod testing;
