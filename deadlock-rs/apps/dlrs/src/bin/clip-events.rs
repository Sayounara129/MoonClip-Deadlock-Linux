
//! Deadlock gameplay event collector for automatic clip triggering.
//!
//! Attaches to the running Deadlock client, polls live snapshots, and emits
//! structured JSON Lines messages for selected gameplay events.
//!
//! Standard output is the machine-readable protocol consumed by MoonClip.
//! The same messages are also appended to `clip-events.log` for debugging.
//! Diagnostic messages are written exclusively to standard error.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deadlock_reader::Reader;
use deadlock_reader::events::{Event as MatchEvent, EventTracker};
use deadlock_reader::snapshot::LiveSnapshot;

#[path = "../catalog.rs"]
mod catalog;

#[path = "../clip_protocol.rs"]
mod clip_protocol;

use catalog::hero_catalog;
use clip_protocol::ClipMessage;
use deadlock_core::HeroNames;

/// How often to read the game's current state.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Number of consecutive failed memory reads before we stop.
const MAX_CONSECUTIVE_ERRORS: u32 = 20;

/// Entry point for the standalone event collector.
fn main() {
    eprintln!("Attaching to Deadlock...");

    let reader = match Reader::attach() {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("Could not attach to Deadlock: {error}");
            std::process::exit(1);
        }
    };

    eprintln!("Attached. Waiting for gameplay events...");

    let stdout = io::stdout();
    let mut stdout = stdout.lock();

    // Logging is optional: failure to open the file must not disable the
    // machine-readable event stream consumed by MoonClip.
    let mut log_file = match OpenOptions::new()
    .create(true)
    .append(true)
    .open("clip-events.log")
    {
        Ok(file) => Some(BufWriter::new(file)),
        Err(error) => {
            eprintln!("Warning: could not open clip-events.log: {error}");
            None
        }
    };

    if !emit_message(
        &mut stdout,
        &mut log_file,
        &ClipMessage::Status { status: "attached" },
    ) {
        std::process::exit(1);
    }

    let heroes = hero_catalog(Some(&reader));
    let mut tracker = EventTracker::new();
    let mut consecutive_errors = 0;

    loop {
        match reader.live_snapshot() {
            Ok(Some(snapshot)) => {
                consecutive_errors = 0;

                // Both the events and the game clock come from this same snapshot.
                let events = tracker.update(&snapshot);
                let local_slot = snapshot.local_player().and_then(|player| player.slot);

                for event in &events {
                    if let Some(message) =
                        format_event(event, &snapshot, local_slot, &heroes)
                        {
                            if !emit_message(&mut stdout, &mut log_file, &message) {
                                eprintln!("Stopping because the protocol output failed.");
                                return;
                            }
                        }
                }
            }

            // The client can temporarily have no readable snapshot while loading.
            // Do not reset the tracker for these temporary gaps.
            Ok(None) => {}

            Err(error) => {
                consecutive_errors += 1;

                if consecutive_errors == 1 {
                    eprintln!("Warning: unable to read the game: {error}");
                }

                if consecutive_errors >= MAX_CONSECUTIVE_ERRORS {
                    eprintln!(
                        "Stopping: {MAX_CONSECUTIVE_ERRORS} consecutive memory reads failed."
                    );
                    break;
                }
            }
        }

        thread::sleep(POLL_INTERVAL);
    }

    // Tell the parent process that the reader is exiting normally.
    let _ = emit_message(
        &mut stdout,
        &mut log_file,
        &ClipMessage::Status { status: "stopped" },
    );
}

/// Emit one message to stdout and, when available, the debug log.
///
/// A stdout failure is fatal because MoonClip can no longer receive events.
/// A log-file failure disables logging but leaves stdout operational.
fn emit_message(
    stdout: &mut impl Write,
    log_file: &mut Option<BufWriter<File>>,
    message: &ClipMessage,
) -> bool {
    if let Err(error) = clip_protocol::write_message(stdout, message)
        .and_then(|()| stdout.flush())
        {
            eprintln!("Failed to write protocol message to stdout: {error}");
            return false;
        }

        if let Some(log) = log_file.as_mut() {
            let result = clip_protocol::write_message(log, message)
            .and_then(|()| log.flush());

            if let Err(error) = result {
                eprintln!("Warning: disabling clip-events.log after write failure: {error}");
                *log_file = None;
            }
        }

        true
}

/// Convert a relevant game event into a structured protocol message.
///
/// Events without a clip trigger return None and are silently ignored.
fn format_event(
    event: &MatchEvent,
    snapshot: &LiveSnapshot,
    local_slot: Option<u32>,
    heroes: &deadlock_data::HeroCatalog,
) -> Option<ClipMessage> {
    let match_id = snapshot.match_id.map(|id| id.to_string());
    let game_time = format_clock(snapshot.clock.playing_seconds());
    let observed_at_unix_ms = unix_timestamp_ms();

    match event {
        MatchEvent::Kill { slot, delta, .. } if *slot == local_slot => {
            let (player, hero, player_slot) =
            player_details(snapshot, *slot, heroes);

            Some(ClipMessage::GameEvent {
                event: "kill",
                observed_at_unix_ms,
                match_id,
                game_time,
                player,
                hero,
                player_slot,
                delta: Some(*delta),
                 team: None,
                 total: None,
            })
        }

        MatchEvent::Death { slot, delta, .. } if *slot == local_slot => {
            let (player, hero, player_slot) =
            player_details(snapshot, *slot, heroes);

            Some(ClipMessage::GameEvent {
                event: "death",
                observed_at_unix_ms,
                match_id,
                game_time,
                player,
                hero,
                player_slot,
                delta: Some(*delta),
                 team: None,
                 total: None,
            })
        }

        MatchEvent::Assist { slot, delta, .. } if *slot == local_slot => {
            let (player, hero, player_slot) =
            player_details(snapshot, *slot, heroes);

            Some(ClipMessage::GameEvent {
                event: "assist",
                observed_at_unix_ms,
                match_id,
                game_time,
                player,
                hero,
                player_slot,
                delta: Some(*delta),
                 team: None,
                 total: None,
            })
        }

        MatchEvent::ObjectiveDestroyed { kind, team } => {
            // Midboss has its own dedicated event. Avoid producing a duplicate
            // signal if it also appears in the objective-destruction diff.
            let event_type = match kind.label() {
                "guardian" => "guardian_destroyed",
                "walker" => "walker_destroyed",
                "base_guardian" => "base_guardian_destroyed",
                "patron" => "patron_destroyed",
                "shrine" => "shrine_destroyed",
                _ => return None,
            };

            // This identifies the team that lost the structure, not the player
            // who destroyed it.
            let team_name = team
            .as_ref()
            .and_then(|team| snapshot.team_names.get(team))
            .cloned();

            Some(ClipMessage::GameEvent {
                event: event_type,
                observed_at_unix_ms,
                match_id,
                game_time,
                player: None,
                hero: None,
                player_slot: None,
                delta: None,
                team: team_name,
                total: None,
            })
        }

        MatchEvent::MidbossKilled { total } => {
            Some(ClipMessage::GameEvent {
                event: "midboss_killed",
                observed_at_unix_ms,
                match_id,
                game_time,
                player: None,
                hero: None,
                player_slot: None,
                delta: None,
                team: None,
                total: Some(*total),
            })
        }

        MatchEvent::PatronPhaseDestroyed { team } => {
            let team_name = team
            .and_then(|team| snapshot.team_names.get(&team).cloned());

            Some(ClipMessage::GameEvent {
                event: "patron_phase_destroyed",
                observed_at_unix_ms,
                match_id,
                game_time,
                player: None,
                hero: None,
                player_slot: None,
                delta: None,
                team: team_name,
                total: None,
            })
        }

        // Match transitions, purchases, levels, and other events do not
        // trigger clips in this first implementation.
        _ => None,
    }
}

/// Look up the player's name and localized hero name using their lobby slot.
///
/// The event tracker gives us a slot rather than a player name. The current
/// snapshot provides the corresponding player information, while the hero
/// catalog resolves internal hero IDs into readable names.
fn player_details(
    snapshot: &LiveSnapshot,
    slot: Option<u32>,
    heroes: &deadlock_data::HeroCatalog,
) -> (Option<String>, Option<String>, Option<u32>) {
    let player = slot.and_then(|slot| {
        snapshot
        .players
        .iter()
        .find(|player| player.slot == Some(slot))
    });

    let name = player.and_then(|player| player.name.clone());

    let hero = player
    .and_then(|player| player.hero_id)
    .map(|hero| heroes.display_name(hero));

    (name, hero, slot)
}

/// Format the in-game clock as minutes and seconds.
///
/// Unknown or invalid clock values are omitted from the protocol message.
fn format_clock(seconds: Option<f32>) -> Option<String> {
    match seconds {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => {
            let seconds = seconds as u32;
            Some(format!("{}:{:02}", seconds / 60, seconds % 60))
        }
        _ => None,
    }
}

/// Return the current wall-clock time as Unix milliseconds.
///
/// This avoids adding a date/time dependency just for event timestamps.
fn unix_timestamp_ms() -> u128 {
    SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .unwrap_or_default()
    .as_millis()
}
