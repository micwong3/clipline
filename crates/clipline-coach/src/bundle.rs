//! Coach folder layout: source events, per-clip bundles, and the match index.
//!
//! Nothing here is written into `.markers.json`. A later sync with upstream
//! sidecars can ignore `coach/`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use clipline_events::{ClipAudioTrack, ClipMarkers, LeagueInput, PlayerSummary};
use serde::{Deserialize, Serialize};

use crate::events::{kind_label, SourceEvent};
use crate::settings::CoachSettings;
use crate::windows::{plan_clips, PlannedClip};
use crate::CoachError;

pub const MATCH_VERSION: u32 = 1;
pub const BUNDLE_VERSION: u32 = 1;
pub const SOURCE_VERSION: u32 = 1;
const MAX_COACH_JSON_BYTES: u64 = 8 * 1024 * 1024;

pub const FULL_SESSION_NOTE: &str = "Cut from the full-session recording. Replay-buffer-only mode is not used because the buffer does not keep the whole match.";

/// Result of a keyframe-aligned cut. Times are seconds on the source file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutInfo {
    pub aligned_start_s: f64,
    pub aligned_end_s: f64,
    pub duration_s: f64,
}

/// Cuts one range out of the session recording into `dest`.
pub trait ClipCutter {
    fn cut(
        &mut self,
        source: &Path,
        dest: &Path,
        start_s: f64,
        end_s: f64,
    ) -> Result<CutInfo, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchStatus {
    Running,
    Complete,
    Partial,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudCastStatus {
    /// Combo analysis has not stored confirmed casts for this recording yet.
    NotAnalyzed,
    /// Casts below are the HUD-confirmed ones that fall in this clip.
    Included,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleEvent {
    pub kind: clipline_events::EventKind,
    pub label: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub victim: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assisters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    pub game_time_s: f64,
    /// Seconds from the start of this clip file.
    pub t_s: f64,
    pub involves_local_player: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipBundle {
    pub version: u32,
    pub clip_id: String,
    pub labels: Vec<String>,
    pub source: String,
    pub video: String,
    pub requested_start_s: f64,
    pub requested_end_s: f64,
    pub aligned_start_s: f64,
    pub aligned_end_s: f64,
    pub duration_s: f64,
    pub events: Vec<BundleEvent>,
    pub league_inputs: Vec<LeagueInput>,
    pub hud_casts: Vec<LeagueInput>,
    pub hud_casts_status: HudCastStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_summary: Option<PlayerSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_tracks: Vec<ClipAudioTrack>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipRef {
    pub clip_id: String,
    pub labels: Vec<String>,
    pub game_time_s: f64,
    pub requested_start_s: f64,
    pub requested_end_s: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aligned_start_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aligned_end_s: Option<f64>,
    /// Path relative to the session's `coach/` directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchIndex {
    pub version: u32,
    pub status: MatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub source: String,
    pub note: String,
    pub source_video: String,
    pub duration_s: f64,
    pub settings: CoachSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_summary: Option<PlayerSummary>,
    pub clip_count: usize,
    pub clips: Vec<ClipRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SourceFile {
    version: u32,
    events: Vec<SourceEvent>,
}

/// Everything `materialize` needs from one finalized full-session recording.
#[derive(Debug, Clone)]
pub struct SessionMedia {
    pub session_dir: PathBuf,
    pub video: PathBuf,
    pub duration_s: f64,
    pub events: Vec<SourceEvent>,
    pub league_inputs: Vec<LeagueInput>,
    pub hud_casts: Vec<LeagueInput>,
    pub hud_casts_status: HudCastStatus,
    pub player_summary: Option<PlayerSummary>,
    pub audio_tracks: Vec<ClipAudioTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CoachMatchSummary {
    pub session_dir: String,
    pub session_name: String,
    pub status: MatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub clip_count: usize,
    pub clips: Vec<ClipRef>,
}

/// Write `coach/` for one session. Replaces previous clip files so a rebuild
/// with different toggles does not leave stale cuts behind.
pub fn materialize(
    media: &SessionMedia,
    settings: &CoachSettings,
    cutter: &mut dyn ClipCutter,
) -> Result<MatchIndex, CoachError> {
    let session_dir = canonical_dir(&media.session_dir)?;
    let video = canonical_file(&media.video)?;
    if video.parent() != Some(session_dir.as_path()) {
        return Err(CoachError::message(
            "session recording is not directly inside the session folder",
        ));
    }
    let source_video = video
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| CoachError::message("session recording name is not valid"))?
        .to_string();
    if !media.duration_s.is_finite() || media.duration_s <= 0.0 {
        return Err(CoachError::message(
            "session recording has no positive duration",
        ));
    }

    let coach_dir = session_dir.join("coach");
    let clips_dir = coach_dir.join("clips");
    fs::create_dir_all(&clips_dir)?;
    write_json(
        &coach_dir.join("source-events.json"),
        &SourceFile {
            version: SOURCE_VERSION,
            events: media.events.clone(),
        },
    )?;

    let base = |status, message, clips: Vec<ClipRef>| MatchIndex {
        version: MATCH_VERSION,
        status,
        message,
        source: "full_session".into(),
        note: FULL_SESSION_NOTE.into(),
        source_video: source_video.clone(),
        duration_s: media.duration_s,
        settings: settings.clone(),
        player_summary: media.player_summary.clone(),
        clip_count: clips.iter().filter(|clip| clip.video.is_some()).count(),
        clips,
    };

    if let Err(error) = settings.validate() {
        clear_clip_files(&clips_dir)?;
        let index = base(MatchStatus::Failed, Some(error), Vec::new());
        write_index(&coach_dir, &index)?;
        return Ok(index);
    }
    if !settings.enabled {
        clear_clip_files(&clips_dir)?;
        let index = base(
            MatchStatus::Skipped,
            Some(
                "Coach clips are turned off. Source events were saved so a rebuild can cut clips after you turn them on."
                    .into(),
            ),
            Vec::new(),
        );
        write_index(&coach_dir, &index)?;
        return Ok(index);
    }

    let planned = plan_clips(&media.events, settings, media.duration_s);
    write_index(
        &coach_dir,
        &base(
            MatchStatus::Running,
            Some("Cutting coach clips.".into()),
            Vec::new(),
        ),
    )?;
    clear_clip_files(&clips_dir)?;

    let mut clips = Vec::with_capacity(planned.len());
    for clip in &planned {
        clips.push(cut_one(media, &video, &clips_dir, clip, cutter));
    }
    let failures = clips.iter().filter(|clip| clip.error.is_some()).count();
    let (status, message) = if planned.is_empty() {
        (
            MatchStatus::Complete,
            Some("No selected events in this recording.".into()),
        )
    } else if failures == 0 {
        (MatchStatus::Complete, None)
    } else if failures == clips.len() {
        (MatchStatus::Failed, Some(failure_message(&clips)))
    } else {
        (MatchStatus::Partial, Some(failure_message(&clips)))
    };
    let index = base(status, message, clips);
    write_index(&coach_dir, &index)?;
    Ok(index)
}

fn cut_one(
    media: &SessionMedia,
    video: &Path,
    clips_dir: &Path,
    clip: &PlannedClip,
    cutter: &mut dyn ClipCutter,
) -> ClipRef {
    let video_name = format!("{}.mp4", clip.clip_id);
    let bundle_name = format!("{}.bundle.json", clip.clip_id);
    let dest = clips_dir.join(&video_name);
    let relative_video = format!("clips/{video_name}");
    let relative_bundle = format!("clips/{bundle_name}");
    let mut reference = ClipRef {
        clip_id: clip.clip_id.clone(),
        labels: clip.labels.clone(),
        game_time_s: clip.game_time_s,
        requested_start_s: clip.start_s,
        requested_end_s: clip.end_s,
        aligned_start_s: None,
        aligned_end_s: None,
        video: None,
        bundle: None,
        error: None,
    };
    let cut = match cutter.cut(video, &dest, clip.start_s, clip.end_s) {
        Ok(cut) => cut,
        Err(error) => {
            let _ = fs::remove_file(&dest);
            reference.error = Some(error);
            return reference;
        }
    };
    if !cut.aligned_start_s.is_finite()
        || !cut.aligned_end_s.is_finite()
        || cut.aligned_end_s <= cut.aligned_start_s
    {
        let _ = fs::remove_file(&dest);
        reference.error = Some("clip cut returned an empty range".into());
        return reference;
    }
    let bundle = ClipBundle {
        version: BUNDLE_VERSION,
        clip_id: clip.clip_id.clone(),
        labels: clip.labels.clone(),
        source: "full_session".into(),
        video: relative_video.clone(),
        requested_start_s: clip.start_s,
        requested_end_s: clip.end_s,
        aligned_start_s: cut.aligned_start_s,
        aligned_end_s: cut.aligned_end_s,
        duration_s: cut.aligned_end_s - cut.aligned_start_s,
        events: clip
            .events
            .iter()
            .filter(|event| in_range(event.file_time_s, cut.aligned_start_s, cut.aligned_end_s))
            .map(|event| BundleEvent {
                kind: event.kind,
                label: kind_label(event.kind).unwrap_or("event").to_string(),
                actor: event.actor.clone(),
                victim: event.victim.clone(),
                assisters: event.assisters.clone(),
                subtype: event.subtype.clone(),
                game_time_s: event.game_time_s,
                t_s: event.file_time_s - cut.aligned_start_s,
                involves_local_player: event.involves_local_player,
            })
            .collect(),
        league_inputs: rebase_inputs(&media.league_inputs, cut.aligned_start_s, cut.aligned_end_s),
        hud_casts: rebase_inputs(&media.hud_casts, cut.aligned_start_s, cut.aligned_end_s),
        hud_casts_status: media.hud_casts_status,
        player_summary: media.player_summary.clone(),
        audio_tracks: media.audio_tracks.clone(),
    };
    if let Err(error) = write_json(&clips_dir.join(&bundle_name), &bundle) {
        let _ = fs::remove_file(&dest);
        reference.error = Some(error.to_string());
        return reference;
    }
    reference.aligned_start_s = Some(cut.aligned_start_s);
    reference.aligned_end_s = Some(cut.aligned_end_s);
    reference.video = Some(relative_video);
    reference.bundle = Some(relative_bundle);
    reference
}

fn failure_message(clips: &[ClipRef]) -> String {
    clips
        .iter()
        .filter_map(|clip| {
            clip.error
                .as_ref()
                .map(|error| format!("{}: {error}", clip.clip_id))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn in_range(time_s: f64, start_s: f64, end_s: f64) -> bool {
    time_s.is_finite() && time_s >= start_s && time_s < end_s
}

fn rebase_inputs(inputs: &[LeagueInput], start_s: f64, end_s: f64) -> Vec<LeagueInput> {
    inputs
        .iter()
        .filter(|input| in_range(input.t_s, start_s, end_s))
        .map(|input| LeagueInput {
            t_s: input.t_s - start_s,
            ..input.clone()
        })
        .collect()
}

fn write_index(coach_dir: &Path, index: &MatchIndex) -> Result<(), CoachError> {
    write_json(&coach_dir.join("match.json"), index)
}

/// Read a finalized session back into the inputs a rebuild needs.
///
/// Saved `coach/source-events.json` wins over the marker sidecar so multikills
/// and inhibitor takedowns, which the sidecar does not keep, survive a rebuild.
pub fn load_recording(session_dir: &Path) -> Result<SessionMedia, CoachError> {
    let session_dir = canonical_dir(session_dir)?;
    let video = find_video(&session_dir)?;
    let markers_path = video.with_extension("markers.json");
    let markers: ClipMarkers = read_json(&markers_path)?;
    if !markers.duration_s.is_finite() || markers.duration_s <= 0.0 {
        return Err(CoachError::message(
            "marker sidecar has no positive duration",
        ));
    }
    let events = load_events(&session_dir, &markers)?;
    Ok(SessionMedia {
        session_dir,
        video,
        duration_s: markers.duration_s,
        events,
        league_inputs: markers.league_inputs,
        hud_casts: Vec::new(),
        hud_casts_status: HudCastStatus::NotAnalyzed,
        player_summary: markers.player_summary,
        audio_tracks: markers.audio_tracks,
    })
}

fn load_events(session_dir: &Path, markers: &ClipMarkers) -> Result<Vec<SourceEvent>, CoachError> {
    let path = session_dir.join("coach").join("source-events.json");
    if !regular_file_exists(&path) {
        return Ok(markers
            .markers
            .iter()
            .map(SourceEvent::from_clip_marker)
            .collect());
    }
    let file: SourceFile = read_json(&path)?;
    if file.version != SOURCE_VERSION {
        return Err(CoachError::message(format!(
            "unsupported coach source version {}",
            file.version
        )));
    }
    Ok(file.events)
}

fn find_video(session_dir: &Path) -> Result<PathBuf, CoachError> {
    if let Some(name) = preferred_video_name(session_dir)? {
        let candidate = session_dir.join(&name);
        if regular_file_exists(&candidate) {
            return canonical_file(&candidate);
        }
    }
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in fs::read_dir(session_dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("session") || !name.ends_with(".mp4") || name.ends_with(".recording") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let replace = best
            .as_ref()
            .map(|(time, _)| modified >= *time)
            .unwrap_or(true);
        if replace {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
        .ok_or_else(|| CoachError::message("session folder has no full-session recording"))
}

fn preferred_video_name(session_dir: &Path) -> Result<Option<String>, CoachError> {
    let path = session_dir.join("coach").join("match.json");
    if !regular_file_exists(&path) {
        return Ok(None);
    }
    let index: MatchIndex = match read_json(&path) {
        Ok(index) => index,
        Err(_) => return Ok(None),
    };
    if index.source_video.contains('/')
        || index.source_video.contains('\\')
        || index.source_video.is_empty()
    {
        return Ok(None);
    }
    Ok(Some(index.source_video))
}

/// Read `coach/match.json` from a session folder.
pub fn read_match(session_dir: &Path) -> Result<MatchIndex, CoachError> {
    read_json(&session_dir.join("coach").join("match.json"))
}

/// Match indexes under `media_root`, newest session name first.
pub fn list_matches(media_root: &Path) -> Result<Vec<CoachMatchSummary>, CoachError> {
    if !regular_dir_exists(media_root) {
        return Ok(Vec::new());
    }
    let mut summaries = Vec::new();
    for entry in fs::read_dir(media_root)? {
        let path = entry?.path();
        if !regular_dir_exists(&path) {
            continue;
        }
        let index_path = path.join("coach").join("match.json");
        if !regular_file_exists(&index_path) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_string();
        match read_json::<MatchIndex>(&index_path) {
            Ok(index) => summaries.push(CoachMatchSummary {
                session_dir: path.display().to_string(),
                session_name: name,
                status: index.status,
                message: index.message,
                clip_count: index.clip_count,
                clips: index.clips,
            }),
            Err(error) => summaries.push(CoachMatchSummary {
                session_dir: path.display().to_string(),
                session_name: name,
                status: MatchStatus::Failed,
                message: Some(error.to_string()),
                clip_count: 0,
                clips: Vec::new(),
            }),
        }
    }
    summaries.sort_by(|left, right| right.session_name.cmp(&left.session_name));
    Ok(summaries)
}

/// `session` is either a folder name or an absolute path of a direct child of `root`.
pub fn resolve_session(root: &Path, session: &Path) -> Result<PathBuf, CoachError> {
    let root = canonical_dir(root)?;
    let candidate = if session.is_absolute() {
        session.to_path_buf()
    } else if session.components().count() == 1 {
        root.join(session)
    } else {
        return Err(CoachError::message(
            "session must be a folder name in the media library",
        ));
    };
    let resolved = canonical_dir(&candidate)?;
    if resolved.parent() != Some(root.as_path()) {
        return Err(CoachError::message(
            "session folder is outside the media library",
        ));
    }
    Ok(resolved)
}

fn canonical_dir(path: &Path) -> Result<PathBuf, CoachError> {
    let meta = fs::symlink_metadata(path).map_err(|error| {
        CoachError::message(format!("session folder {}: {error}", path.display()))
    })?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(CoachError::message(format!(
            "session folder {} is not a real directory",
            path.display()
        )));
    }
    path.canonicalize().map_err(CoachError::from)
}

fn canonical_file(path: &Path) -> Result<PathBuf, CoachError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| CoachError::message(format!("recording {}: {error}", path.display())))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(CoachError::message(format!(
            "recording {} is not a regular file",
            path.display()
        )));
    }
    path.canonicalize().map_err(CoachError::from)
}

fn regular_dir_exists(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
}

fn regular_file_exists(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, CoachError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| CoachError::message(format!("{}: {error}", path.display())))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(CoachError::message(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_COACH_JSON_BYTES {
        return Err(CoachError::message(format!(
            "{} is larger than the coach JSON limit",
            path.display()
        )));
    }
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), CoachError> {
    let parent = path
        .parent()
        .ok_or_else(|| CoachError::message("coach path has no parent"))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("coach"),
        std::process::id()
    ));
    let result = (|| -> Result<(), CoachError> {
        let bytes = serde_json::to_vec_pretty(value)?;
        if bytes.len() as u64 > MAX_COACH_JSON_BYTES {
            return Err(CoachError::message("coach JSON is too large to write"));
        }
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
        }
        replace_file(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            fs::remove_file(to)?;
            fs::rename(from, to)
        }
        Err(error) => Err(error),
    }
}

fn clear_clip_files(clips_dir: &Path) -> io::Result<()> {
    if !regular_dir_exists(clips_dir) {
        return Ok(());
    }
    for entry in fs::read_dir(clips_dir)? {
        let path = entry?.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.ends_with(".mp4") || name.ends_with(".bundle.json") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipline_events::{
        ClipAudioTrack, EventKind, GameEvent, GameId, LeagueAction, PlayerSummary,
    };
    use clipline_test_utils::TestDir;

    struct Echo {
        calls: Vec<(f64, f64)>,
    }

    impl ClipCutter for Echo {
        fn cut(
            &mut self,
            _source: &Path,
            dest: &Path,
            start_s: f64,
            end_s: f64,
        ) -> Result<CutInfo, String> {
            self.calls.push((start_s, end_s));
            fs::write(dest, b"mp4").map_err(|error| error.to_string())?;
            Ok(CutInfo {
                aligned_start_s: start_s,
                aligned_end_s: end_s,
                duration_s: end_s - start_s,
            })
        }
    }

    struct ShiftEarlier;
    impl ClipCutter for ShiftEarlier {
        fn cut(
            &mut self,
            _source: &Path,
            dest: &Path,
            start_s: f64,
            end_s: f64,
        ) -> Result<CutInfo, String> {
            fs::write(dest, b"mp4").map_err(|error| error.to_string())?;
            Ok(CutInfo {
                aligned_start_s: (start_s - 2.0).max(0.0),
                aligned_end_s: end_s,
                duration_s: end_s - (start_s - 2.0).max(0.0),
            })
        }
    }

    struct Boom;
    impl ClipCutter for Boom {
        fn cut(
            &mut self,
            _source: &Path,
            _dest: &Path,
            _start_s: f64,
            _end_s: f64,
        ) -> Result<CutInfo, String> {
            panic!("cutter should not run");
        }
    }

    fn event(kind: EventKind, file_time: f64, local: bool) -> SourceEvent {
        SourceEvent {
            file_time_s: file_time,
            game_time_s: file_time + 300.0,
            kind,
            actor: "Me".into(),
            victim: Some("Them".into()),
            assisters: vec!["Ally".into()],
            subtype: (kind == EventKind::Multikill).then(|| "2".into()),
            involves_local_player: local,
        }
    }

    fn media(dir: &Path, events: Vec<SourceEvent>) -> SessionMedia {
        let video = dir.join("session_1.mp4");
        fs::write(&video, b"session").unwrap();
        SessionMedia {
            session_dir: dir.to_path_buf(),
            video,
            duration_s: 1000.0,
            events,
            league_inputs: vec![
                LeagueInput {
                    t_s: 90.0,
                    action: LeagueAction::Q,
                    binding: "Q".into(),
                },
                LeagueInput {
                    t_s: 10.0,
                    action: LeagueAction::W,
                    binding: "W".into(),
                },
            ],
            hud_casts: vec![LeagueInput {
                t_s: 101.0,
                action: LeagueAction::R,
                binding: "R".into(),
            }],
            hud_casts_status: HudCastStatus::Included,
            player_summary: Some(PlayerSummary {
                champion_name: "Senna".into(),
                kills: 1,
                deaths: 0,
                assists: 0,
                creep_score: Some(40),
                game_time_s: Some(400),
                player_name: "Me".into(),
                team: "ORDER".into(),
                participants: Vec::new(),
                summoner_spells: Vec::new(),
                items: Vec::new(),
            }),
            audio_tracks: vec![ClipAudioTrack {
                id: "output".into(),
                track_index: 0,
                label: "Game".into(),
                kind: Some("playback".into()),
            }],
        }
    }

    #[test]
    fn materialize_writes_a_bundle_rebased_to_the_aligned_cut() {
        let dir = TestDir::new("clipline-coach", "aligned");
        let session = media(
            dir.path(),
            vec![event(EventKind::ChampionKill, 100.0, true)],
        );
        let mut cutter = ShiftEarlier;
        let index = materialize(&session, &CoachSettings::default(), &mut cutter).unwrap();
        assert_eq!(index.status, MatchStatus::Complete);
        assert_eq!(index.clip_count, 1);
        assert_eq!(index.clips[0].clip_id, "kill-0640");
        assert_eq!(index.clips[0].aligned_start_s, Some(83.0));
        let bundle: ClipBundle =
            read_json(&dir.path().join("coach/clips/kill-0640.bundle.json")).unwrap();
        assert_eq!(bundle.events.len(), 1);
        assert!((bundle.events[0].t_s - 17.0).abs() < 1e-9);
        assert_eq!(bundle.events[0].game_time_s, 400.0);
        assert_eq!(bundle.league_inputs.len(), 1);
        assert_eq!(bundle.league_inputs[0].action, LeagueAction::Q);
        assert!((bundle.league_inputs[0].t_s - 7.0).abs() < 1e-9);
        assert_eq!(bundle.hud_casts.len(), 1);
        assert_eq!(bundle.hud_casts_status, HudCastStatus::Included);
        assert_eq!(
            bundle.player_summary.as_ref().unwrap().champion_name,
            "Senna"
        );
        assert_eq!(bundle.audio_tracks[0].id, "output");
        assert!(dir.path().join("coach/clips/kill-0640.mp4").is_file());
        let source: SourceFile = read_json(&dir.path().join("coach/source-events.json")).unwrap();
        assert_eq!(source.events.len(), 1);
    }

    #[test]
    fn toggles_change_the_files_a_rebuild_leaves_behind() {
        let dir = TestDir::new("clipline-coach", "rebuild");
        let session = media(
            dir.path(),
            vec![
                event(EventKind::ChampionKill, 100.0, true),
                event(EventKind::ChampionAssist, 400.0, true),
                event(EventKind::ChampionKill, 50.0, false),
            ],
        );
        let mut echo = Echo { calls: Vec::new() };
        let first = materialize(&session, &CoachSettings::default(), &mut echo).unwrap();
        assert_eq!(first.clip_count, 1);
        assert_eq!(echo.calls, vec![(85.0, 108.0)]);
        assert!(dir.path().join("coach/clips/kill-0640.mp4").is_file());

        let assists = CoachSettings {
            clip_kills: false,
            clip_assists: true,
            ..CoachSettings::default()
        };
        let second = materialize(&session, &assists, &mut Echo { calls: Vec::new() }).unwrap();
        assert_eq!(second.clip_count, 1);
        assert_eq!(second.clips[0].labels, vec!["assist".to_string()]);
        assert!(!dir.path().join("coach/clips/kill-0640.mp4").exists());
        assert!(dir
            .path()
            .join(format!("coach/clips/{}.mp4", second.clips[0].clip_id))
            .is_file());
        let source: SourceFile = read_json(&dir.path().join("coach/source-events.json")).unwrap();
        assert_eq!(source.events.len(), 3);
    }

    #[test]
    fn disabled_coach_keeps_source_events_and_does_not_cut() {
        let dir = TestDir::new("clipline-coach", "disabled");
        let session = media(
            dir.path(),
            vec![event(EventKind::ChampionDeath, 20.0, true)],
        );
        let settings = CoachSettings {
            enabled: false,
            ..CoachSettings::default()
        };
        let index = materialize(&session, &settings, &mut Boom).unwrap();
        assert_eq!(index.status, MatchStatus::Skipped);
        assert!(dir.path().join("coach/source-events.json").is_file());
        assert!(fs::read_dir(dir.path().join("coach/clips"))
            .unwrap()
            .next()
            .is_none());
    }

    #[test]
    fn a_failed_cut_is_recorded_and_does_not_pretend_the_clip_exists() {
        struct Fail;
        impl ClipCutter for Fail {
            fn cut(
                &mut self,
                _source: &Path,
                dest: &Path,
                _start_s: f64,
                _end_s: f64,
            ) -> Result<CutInfo, String> {
                fs::write(dest, b"partial").unwrap();
                Err("trim failed".into())
            }
        }
        let dir = TestDir::new("clipline-coach", "fail");
        let session = media(
            dir.path(),
            vec![event(EventKind::ChampionKill, 100.0, true)],
        );
        let index = materialize(&session, &CoachSettings::default(), &mut Fail).unwrap();
        assert_eq!(index.status, MatchStatus::Failed);
        assert!(index.clips[0].video.is_none());
        assert_eq!(index.clips[0].error.as_deref(), Some("trim failed"));
        assert!(!dir.path().join("coach/clips/kill-0640.mp4").exists());
    }

    #[test]
    fn load_prefers_saved_source_events_over_the_sidecar() {
        let dir = TestDir::new("clipline-coach", "load");
        let kill = GameEvent {
            game_id: GameId::LeagueOfLegends,
            kind: EventKind::ChampionKill,
            actor: "Me".into(),
            victim: Some("Them".into()),
            assisters: Vec::new(),
            subtype: None,
            game_time_s: 400.0,
            recording_offset_s: Some(140.0),
            importance: 7,
            involves_local_player: true,
        };
        let markers = ClipMarkers {
            recording_start_s: 40.0,
            duration_s: 1000.0,
            player_summary: None,
            audio_tracks: Vec::new(),
            selected_audio_track_ids: None,
            plays: Vec::new(),
            markers: vec![clipline_events::ClipMarker {
                t_s: 100.0,
                event: kill,
            }],
            bookmarks: Vec::new(),
            league_inputs: Vec::new(),
            plugin_data: None,
        };
        fs::write(dir.path().join("session_9.mp4"), b"video").unwrap();
        fs::write(
            dir.path().join("session_9.markers.json"),
            serde_json::to_vec(&markers).unwrap(),
        )
        .unwrap();
        let multi = event(EventKind::Multikill, 100.5, true);
        fs::create_dir_all(dir.path().join("coach")).unwrap();
        write_json(
            &dir.path().join("coach/source-events.json"),
            &SourceFile {
                version: SOURCE_VERSION,
                events: vec![event(EventKind::ChampionKill, 100.0, true), multi],
            },
        )
        .unwrap();
        let loaded = load_recording(dir.path()).unwrap();
        assert_eq!(loaded.events.len(), 2);
        assert_eq!(loaded.events[1].kind, EventKind::Multikill);
        assert_eq!(loaded.duration_s, 1000.0);
        assert!(loaded.video.ends_with("session_9.mp4"));
    }

    #[test]
    fn list_and_resolve_stay_inside_the_media_root() {
        let dir = TestDir::new("clipline-coach", "list");
        let session = dir.path().join("2026-12-14 02-00 league");
        fs::create_dir_all(&session).unwrap();
        let recording = media(&session, vec![event(EventKind::ChampionKill, 30.0, true)]);
        materialize(
            &recording,
            &CoachSettings::default(),
            &mut Echo { calls: Vec::new() },
        )
        .unwrap();
        let listed = list_matches(dir.path()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session_name, "2026-12-14 02-00 league");
        assert_eq!(listed[0].clip_count, 1);
        let resolved = resolve_session(dir.path(), Path::new("2026-12-14 02-00 league")).unwrap();
        assert_eq!(resolved, session.canonicalize().unwrap());
        assert!(resolve_session(dir.path(), Path::new("missing/nested")).is_err());
    }
}
