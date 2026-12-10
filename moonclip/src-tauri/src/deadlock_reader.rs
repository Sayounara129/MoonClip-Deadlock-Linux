//! Manages the optional Deadlock event-reader subprocess.
//!
//! The reader communicates over JSON Lines on stdout. Its diagnostics are
//! forwarded from stderr. Gameplay events are grouped here and saved through
//! MoonClip's normal clip-save pipeline.

use std::time::{Duration, Instant};

use serde::Deserialize;
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::oneshot,
    time::{sleep_until, Instant as TokioInstant},
};

use crate::{commands, state::AppState, storage::DbState};

/// Current reader process and its activation/retry state.
#[derive(Default)]
pub struct Runtime {
    active_id: Option<String>,
    stop: Option<oneshot::Sender<()>>,
    retry_id: Option<String>,
    retry_at: Option<Instant>,
    /// Distinguishes successive processes, including restarts of the same game.
    generation: u64,
}

/// Messages emitted by the reader's JSON Lines protocol.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ReaderMessage {
    /// Reader attachment status.
    Status {
        status: String,
    },
    /// A gameplay event that may contribute to an automatic clip.
    GameEvent {
        event: String,
        observed_at_unix_ms: u64,
        #[serde(default)]
        match_id: Option<String>,
        #[serde(default)]
        game_time: Option<String>,
        #[serde(default)]
        player: Option<String>,
        #[serde(default)]
        hero: Option<String>,
        #[serde(default)]
        player_slot: Option<u32>,
        #[serde(default)]
        delta: Option<u32>,
        #[serde(default)]
        team: Option<String>,
        #[serde(default)]
        total: Option<u32>,
    },
}

/// A group of nearby gameplay events waiting for a quiet period.
struct PendingGroup {
    /// Total number of events in this group.
    event_count: u32,
    /// Number of occurrences of each event type.
    event_counts: std::collections::BTreeMap<String, u32>,
    /// Match identifier associated with this group, if available.
    match_id: Option<String>,
    /// Time after which the group should be saved.
    deadline: Instant,
    /// Minimum-preserving quiet period for this event group.
    quiet_seconds: u64,
}

/// Build a readable filename from the events collected in a group.
///
/// Event identifiers are converted from snake_case to title case.
/// Match IDs are restricted to safe filename characters.
fn build_clip_name(group: &PendingGroup) -> String {
    let mut parts = Vec::new();

    for (event, count) in &group.event_counts {
        let label = event
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();

            match chars.next() {
                Some(first) => {
                    format!("{}{}", first.to_uppercase(), chars.as_str())
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

        if label.is_empty() {
            continue;
        }

        if *count > 1 {
            parts.push(format!("{label} x{count}"));
        } else {
            parts.push(label);
        }
    }

    if let Some(match_id) = &group.match_id {
        let safe_id: String = match_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();

        if !safe_id.is_empty() {
            parts.push(format!("Match {safe_id}"));
        }
    }

    let name = if parts.is_empty() {
        "Deadlock Highlights".to_string()
    } else {
        parts.join(", ")
    };

    // Keep filenames reasonably short, even with many different event types.
    name.chars().take(180).collect()
}

/// Synchronize the reader process with the currently active game.
///
/// The persisted registration UUID must match the active window UUID. An
/// empty or missing setting disables the reader. Failed starts are retried
/// after a short cooldown rather than on every game-poller tick.
pub async fn sync(app: &AppHandle, active_game_id: Option<&str>) {
    let selected_id = app
    .state::<DbState>()
    .get_settings()
    .ok()
    .and_then(|settings| settings.get("deadlock_reader_input_id").cloned())
    .filter(|id| !id.trim().is_empty());

    let desired_id = selected_id
    .filter(|id| active_game_id == Some(id.as_str()));

    let state = app.state::<AppState>();
    let mut runtime = state.deadlock_reader.lock().await;

    if runtime.active_id == desired_id {
        return;
    }

    // Stop the previous reader before switching registrations.
    if let Some(stop) = runtime.stop.take() {
        let _ = stop.send(());
    }
    runtime.active_id = None;

    if runtime.retry_id != desired_id {
        runtime.retry_id = None;
        runtime.retry_at = None;
    }

    let Some(id) = desired_id else {
        return;
    };

    if runtime
        .retry_at
        .is_some_and(|retry_at| Instant::now() < retry_at)
        {
            return;
        }

        let executable = std::env::var_os("MOONCLIP_DEADLOCK_READER")
        .unwrap_or_else(|| "clip-events".into());

    let (stop_tx, stop_rx) = oneshot::channel();
    runtime.generation = runtime.generation.wrapping_add(1);
    let generation = runtime.generation;
    runtime.active_id = Some(id.clone());
    runtime.stop = Some(stop_tx);

    eprintln!(
        "[moonclip] starting Deadlock reader for registration {id}: {}",
        executable.to_string_lossy()
    );

    tauri::async_runtime::spawn(run_reader(
        app.clone(),
                                           id,
                                           generation,
                                           executable,
                                           stop_rx,
    ));
}

/// Run the reader, consume its output, and supervise its termination.
async fn run_reader(
    app: AppHandle,
    registration_id: String,
    generation: u64,
    executable: std::ffi::OsString,
    stop_rx: oneshot::Receiver<()>,
) {
    let mut child = match Command::new(executable)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true)
    .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!("[moonclip] could not start Deadlock reader: {error}");
            finish(&app, &registration_id, generation, true).await;
            return;
        }
    };

    let Some(stdout) = child.stdout.take() else {
        eprintln!("[moonclip] Deadlock reader stdout was not available");
        let _ = child.kill().await;
        finish(&app, &registration_id, generation, true).await;
        return;
    };

    let stderr_task = child.stderr.take().map(|stderr| {
        tauri::async_runtime::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                eprintln!("[deadlock-reader] {line}");
            }
        })
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut stop_rx = stop_rx;
    let mut pending: Option<PendingGroup> = None;
    let mut stopped = false;

    loop {
        let deadline = pending.as_ref().map(|group| group.deadline);

        tokio::select! {
            _ = &mut stop_rx => {
                stopped = true;
                break;
            }

            line = lines.next_line() => {
                match line {
                    Ok(Some(line)) => {
                        match serde_json::from_str::<ReaderMessage>(&line) {
                            Ok(ReaderMessage::Status { status }) => {
                                eprintln!("[moonclip] Deadlock reader status: {status}");
                            }
                            Ok(ReaderMessage::GameEvent {
                                event,
                                observed_at_unix_ms,
                                match_id,
                                game_time,
                                player,
                                hero,
                                player_slot,
                                delta,
                                team,
                                total,
                            }) => {
                                eprintln!(
                                    "[moonclip] Deadlock event: {event} time={game_time:?} \
player={player:?} hero={hero:?} slot={player_slot:?} \
delta={delta:?} team={team:?} total={total:?} \
match={match_id:?} observed_at={observed_at_unix_ms}"
                                );

                                let group = pending.get_or_insert_with(|| PendingGroup {
                                    event_count: 0,
                                    event_counts: std::collections::BTreeMap::new(),
                                                                       match_id: None,
                                                                       deadline: Instant::now(),
                                                                       quiet_seconds: 0,
                                });

                                group.event_count = group.event_count.saturating_add(1);

                                let count = group.event_counts.entry(event.clone()).or_insert(0);
                                *count = count.saturating_add(1);

                                if group.match_id.is_none() {
                                    group.match_id = match_id;
                                }

                                // More events shorten the quiet period, down
                                // to one second, so fights produce one clip.
                                let quiet_seconds =
                                10_u64.saturating_sub(u64::from(group.event_count)).max(1);

                                // Calculate the candidate delay, but never shorten the group's
                                // established quiet period.
                                let candidate = 10_u64
                                .saturating_sub(u64::from(group.event_count))
                                .max(1);

                                group.quiet_seconds = group.quiet_seconds.max(candidate);
                                group.deadline = Instant::now() + Duration::from_secs(group.quiet_seconds);
                            }
                            Err(error) => {
                                eprintln!(
                                    "[moonclip] invalid Deadlock reader message: {error}; \
line={line}"
                                );
                            }
                        }
                    }
                    Ok(None) => {
                        eprintln!("[moonclip] Deadlock reader closed stdout");
                        break;
                    }
                    Err(error) => {
                        eprintln!("[moonclip] error reading Deadlock reader stdout: {error}");
                        break;
                    }
                }
            }

            _ = async {
                match deadline {
                    Some(deadline) => {
                        sleep_until(TokioInstant::from_std(deadline)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            } => {
                if let Some(group) = pending.take() {
                    let custom_stem = build_clip_name(&group);

                    eprintln!(
                        "[moonclip] saving automatic Deadlock clip: {custom_stem}"
                    );

                    if let Err(error) =
                        commands::do_save_clip_with_name(&app, Some(custom_stem)).await
                        {
                            eprintln!("[moonclip] automatic Deadlock clip failed: {error}");
                        }
                }
            }
        }
    }

    // Explicit stops happen when the active registration changes. Unexpected
    // process exits receive a retry cooldown.
    if stopped {
        let _ = child.kill().await;
    }

    let _ = child.wait().await;

    if let Some(task) = stderr_task {
        let _ = task.await;
    }

    finish(&app, &registration_id, generation, !stopped).await;
}

/// Clear the matching process state and optionally schedule a retry.
async fn finish(
    app: &AppHandle,
    registration_id: &str,
    generation: u64,
    retry: bool,
) {
    let state = app.state::<AppState>();
    let mut runtime = state.deadlock_reader.lock().await;

    // Ignore an old process if a newer reader has already started.
    if runtime.active_id.as_deref() != Some(registration_id)
        || runtime.generation != generation
        {
            return;
        }

    runtime.active_id = None;
    runtime.stop = None;

    if retry {
        runtime.retry_id = Some(registration_id.to_string());
        runtime.retry_at = Some(Instant::now() + Duration::from_secs(15));
        eprintln!("[moonclip] Deadlock reader exited; retrying in 15 seconds");
    }
}
