//! Background cut that runs after a full-session file is published.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use clipline_coach::{ClipCutter, CutInfo, HudCastStatus, MatchIndex, SessionMedia, SourceEvent};
use clipline_events::{ClipAudioTrack, ClipMarker, ClipMarkers, LeagueInput, PlayerSummary};

use crate::settings::{settings_path, AppSettings, CoachSettings};

static JOBS: Mutex<()> = Mutex::new(());

/// One finalized full-session recording the coach pass may cut.
pub(crate) struct FullSessionFinished {
    pub(crate) video: PathBuf,
    pub(crate) duration_s: f64,
    pub(crate) markers: Vec<ClipMarker>,
    pub(crate) league_inputs: Vec<LeagueInput>,
    pub(crate) player_summary: Option<PlayerSummary>,
    pub(crate) audio_tracks: Vec<ClipAudioTrack>,
    pub(crate) league_game: bool,
}

pub(crate) fn with_coach_job<T>(work: impl FnOnce() -> T) -> T {
    let _guard = JOBS.lock().unwrap_or_else(|error| error.into_inner());
    work()
}

/// Spawn the cut after the session file and its sidecar are published.
///
/// The recorder thread does not wait. A non-League session is ignored.
pub(crate) fn schedule_full_session(finished: FullSessionFinished) {
    if !finished.league_game || !finished.duration_s.is_finite() || finished.duration_s <= 0.0 {
        return;
    }
    if std::thread::Builder::new()
        .name("clipline-coach".into())
        .spawn(move || {
            with_coach_job(|| {
                if let Err(error) = cut_finished(finished) {
                    tracing::warn!(event = "coach_bundles_failed", %error);
                }
            });
        })
        .is_err()
    {
        tracing::warn!(
            event = "coach_bundles_failed",
            error = "failed to start coach thread"
        );
    }
}

pub(crate) fn rebuild_session(
    media_dir: &Path,
    session_dir: &str,
    settings: &CoachSettings,
) -> Result<MatchIndex, String> {
    let root = crate::service::clips_dir(media_dir)?;
    let session = clipline_coach::resolve_session(&root, Path::new(session_dir))
        .map_err(|error| error.to_string())?;
    let mut media = clipline_coach::load_recording(&session).map_err(|error| error.to_string())?;
    apply_hud(&mut media);
    let mut cutter = Mp4Cutter;
    clipline_coach::materialize(&media, settings, &mut cutter).map_err(|error| error.to_string())
}

fn cut_finished(finished: FullSessionFinished) -> Result<(), String> {
    let settings = load_saved_settings()?;
    let session_dir = finished
        .video
        .parent()
        .ok_or_else(|| "recording has no session folder".to_string())?
        .to_path_buf();
    let mut media = SessionMedia {
        session_dir,
        video: finished.video.clone(),
        duration_s: finished.duration_s,
        events: finished
            .markers
            .iter()
            .map(SourceEvent::from_clip_marker)
            .collect(),
        league_inputs: finished.league_inputs,
        hud_casts: Vec::new(),
        hud_casts_status: HudCastStatus::NotAnalyzed,
        player_summary: finished.player_summary,
        audio_tracks: finished.audio_tracks,
    };
    apply_hud(&mut media);
    let mut cutter = Mp4Cutter;
    let index = clipline_coach::materialize(&media, &settings, &mut cutter)
        .map_err(|error| error.to_string())?;
    tracing::info!(
        event = "coach_bundles_ready",
        status = ?index.status,
        clips = index.clip_count,
        session = %media.session_dir.display(),
    );
    Ok(())
}

fn load_saved_settings() -> Result<CoachSettings, String> {
    let path = settings_path();
    if !path.is_file() {
        return Ok(CoachSettings::default());
    }
    Ok(AppSettings::load_from(&path)?.coach)
}

fn apply_hud(media: &mut SessionMedia) {
    let markers = ClipMarkers {
        recording_start_s: 0.0,
        duration_s: media.duration_s,
        player_summary: media.player_summary.clone(),
        audio_tracks: media.audio_tracks.clone(),
        selected_audio_track_ids: None,
        plays: Vec::new(),
        markers: Vec::new(),
        bookmarks: Vec::new(),
        league_inputs: media.league_inputs.clone(),
        plugin_data: None,
    };
    match crate::library::coach_confirmed_casts(&media.video, &markers) {
        Some(casts) => {
            media.hud_casts = casts;
            media.hud_casts_status = HudCastStatus::Included;
        }
        None => {
            media.hud_casts.clear();
            media.hud_casts_status = HudCastStatus::NotAnalyzed;
        }
    }
}

struct Mp4Cutter;

impl ClipCutter for Mp4Cutter {
    fn cut(
        &mut self,
        source: &Path,
        dest: &Path,
        start_s: f64,
        end_s: f64,
    ) -> Result<CutInfo, String> {
        let info = clipline_mp4::trim_keyframe_aligned_file(source, dest, start_s, end_s)
            .map_err(|error| error.to_string())?;
        Ok(CutInfo {
            aligned_start_s: info.aligned_start_s,
            aligned_end_s: info.aligned_end_s,
            duration_s: info.duration_s,
        })
    }
}
