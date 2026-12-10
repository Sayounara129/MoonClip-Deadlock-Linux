
//! JSON Lines protocol shared between the Deadlock event reader and MoonClip.
//!
//! Every message is serialized as one JSON object followed by a newline.
//! Standard output is reserved for protocol messages; diagnostics belong on
//! standard error.

use serde::Serialize;
use std::io::{self, Write};

/// A message sent from the reader to MoonClip.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipMessage {
    /// Reports the reader's current attachment state.
    Status {
        status: &'static str,
    },

    /// Reports a gameplay event that may trigger a clip.
    GameEvent {
        event: &'static str,
        observed_at_unix_ms: u128,

        #[serde(skip_serializing_if = "Option::is_none")]
        match_id: Option<String>,

        #[serde(skip_serializing_if = "Option::is_none")]
        game_time: Option<String>,

        #[serde(skip_serializing_if = "Option::is_none")]
        player: Option<String>,

        #[serde(skip_serializing_if = "Option::is_none")]
        hero: Option<String>,

        #[serde(skip_serializing_if = "Option::is_none")]
        player_slot: Option<u32>,

        #[serde(skip_serializing_if = "Option::is_none")]
        delta: Option<u32>,

        #[serde(skip_serializing_if = "Option::is_none")]
        team: Option<String>,

        #[serde(skip_serializing_if = "Option::is_none")]
        total: Option<u32>,
    },
}

/// Write one protocol message as a JSON line.
///
/// The caller is responsible for flushing the writer when appropriate.
pub fn write_message(writer: &mut impl Write, message: &ClipMessage) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, message)?;
    writer.write_all(b"\n")
}
