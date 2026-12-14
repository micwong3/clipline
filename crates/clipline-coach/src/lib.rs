//! Post-game League coach clips.
//!
//! Pure planning and the `coach/` folder layout live here so they can be
//! tested without Windows. The app cuts the video and calls
//! [`materialize`] after a full-session recording is finalized.
//!
//! Replay-buffer saves are intentionally not a source. The buffer only keeps
//! the trailing window, so it cannot produce one clip per event for a match.

mod bundle;
mod events;
mod settings;
mod windows;

pub use bundle::{
    list_matches, load_recording, materialize, read_match, resolve_session, BundleEvent,
    ClipBundle, ClipCutter, ClipRef, CoachMatchSummary, CutInfo, HudCastStatus, MatchIndex,
    MatchStatus, SessionMedia, FULL_SESSION_NOTE,
};
pub use events::{is_supplemental_coach_event, SourceEvent};
pub use settings::CoachSettings;
pub use windows::{plan_clips, PlannedClip};

#[derive(Debug, thiserror::Error)]
pub enum CoachError {
    #[error("{0}")]
    Message(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

impl CoachError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}
