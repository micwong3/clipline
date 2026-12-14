//! Post-game League coach clips.
//!
//! Planning lives in `clipline-coach`. This module cuts the finalized
//! full-session file, writes `coach/`, and exposes the small settings-page
//! commands. Replay-buffer saves are not a source: the buffer only keeps the
//! trailing window, so it cannot hold one clip per event for a match.

mod jobs;

pub(crate) use jobs::{schedule_full_session, FullSessionFinished};

use std::path::Path;

use tauri::State;

use crate::app::RuntimeState;
use crate::library::StorageSettings;
use crate::service::clips_dir;
use clipline_coach::{CoachMatchSummary, MatchIndex};

#[tauri::command]
pub(crate) fn coach_list_matches(
    settings: State<'_, StorageSettings>,
) -> Result<Vec<CoachMatchSummary>, String> {
    let root = clips_dir(&settings.media_dir())?;
    clipline_coach::list_matches(&root).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn coach_get_match(
    session_dir: String,
    settings: State<'_, StorageSettings>,
) -> Result<MatchIndex, String> {
    let session = resolve_library_session(&settings.media_dir(), &session_dir)?;
    clipline_coach::read_match(&session).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn coach_rebuild_bundles(
    session_dir: String,
    settings: State<'_, StorageSettings>,
    runtime: State<'_, RuntimeState>,
) -> Result<MatchIndex, String> {
    let media_dir = settings.media_dir();
    let coach = runtime
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .settings
        .coach
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        jobs::with_coach_job(|| jobs::rebuild_session(&media_dir, &session_dir, &coach))
    })
    .await
    .map_err(|error| format!("coach rebuild: {error}"))?
}

fn resolve_library_session(
    media_dir: &Path,
    session_dir: &str,
) -> Result<std::path::PathBuf, String> {
    let root = clips_dir(media_dir)?;
    clipline_coach::resolve_session(&root, Path::new(session_dir))
        .map_err(|error| error.to_string())
}
