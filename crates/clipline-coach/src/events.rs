//! League moments the coach pipeline can turn into clips.

use clipline_events::{ClipMarker, EventKind};
use serde::{Deserialize, Serialize};

use crate::settings::CoachSettings;

/// One timeline event on the full-session file clock.
///
/// `file_time_s` is seconds from the start of the session recording, not the
/// recorder's raw offset and not game time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceEvent {
    pub file_time_s: f64,
    pub game_time_s: f64,
    pub kind: EventKind,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub victim: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assisters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    pub involves_local_player: bool,
}

impl SourceEvent {
    /// `ClipMarker::t_s` is already file-relative. The event's recording
    /// offset is left on the recorder clock, so it is not the file time.
    pub fn from_clip_marker(marker: &ClipMarker) -> Self {
        let event = &marker.event;
        Self {
            file_time_s: marker.t_s,
            game_time_s: event.game_time_s,
            kind: event.kind,
            actor: event.actor.clone(),
            victim: event.victim.clone(),
            assisters: event.assisters.clone(),
            subtype: event.subtype.clone(),
            involves_local_player: event.involves_local_player,
        }
    }
}

/// Kinds the review sidecar drops, but coach clips still need.
///
/// `MarkerLog` only keeps review events. Multikills and inhibitor takedowns
/// are normalized and then discarded before the sidecar is written.
pub fn is_supplemental_coach_event(kind: EventKind) -> bool {
    matches!(kind, EventKind::Multikill | EventKind::InhibKilled)
}

pub(crate) fn event_selected(settings: &CoachSettings, event: &SourceEvent) -> bool {
    if !event.involves_local_player {
        return false;
    }
    match event.kind {
        EventKind::ChampionKill => settings.clip_kills,
        EventKind::ChampionDeath => settings.clip_deaths,
        EventKind::ChampionAssist => settings.clip_assists,
        EventKind::Multikill => settings.clip_multikills,
        EventKind::DragonKill
        | EventKind::BaronKill
        | EventKind::HeraldKill
        | EventKind::TurretKilled
        | EventKind::InhibKilled => settings.clip_objectives,
        _ => false,
    }
}

pub(crate) fn kind_label(kind: EventKind) -> Option<&'static str> {
    Some(match kind {
        EventKind::ChampionKill => "kill",
        EventKind::ChampionDeath => "death",
        EventKind::ChampionAssist => "assist",
        EventKind::Multikill => "multikill",
        EventKind::DragonKill => "dragon",
        EventKind::BaronKill => "baron",
        EventKind::HeraldKill => "herald",
        EventKind::TurretKilled => "turret",
        EventKind::InhibKilled => "inhib",
        _ => return None,
    })
}

/// Lower ranks name the clip. A death in a merged fight wins over the kill.
pub(crate) fn kind_rank(kind: EventKind) -> u8 {
    match kind {
        EventKind::ChampionDeath => 0,
        EventKind::Multikill => 1,
        EventKind::ChampionKill => 2,
        EventKind::BaronKill => 3,
        EventKind::DragonKill => 4,
        EventKind::HeraldKill => 5,
        EventKind::InhibKilled => 6,
        EventKind::TurretKilled => 7,
        EventKind::ChampionAssist => 8,
        _ => 255,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipline_events::{GameEvent, GameId};

    fn marker(kind: EventKind, t_s: f64, local: bool) -> ClipMarker {
        ClipMarker {
            t_s,
            event: GameEvent {
                game_id: GameId::LeagueOfLegends,
                kind,
                actor: "Me".into(),
                victim: Some("Them".into()),
                assisters: vec!["Ally".into()],
                subtype: Some("3".into()),
                game_time_s: 492.0,
                recording_offset_s: Some(t_s + 40.0),
                importance: 7,
                involves_local_player: local,
            },
        }
    }

    #[test]
    fn file_time_comes_from_the_marker_not_the_recorder_offset() {
        let source = SourceEvent::from_clip_marker(&marker(EventKind::ChampionKill, 12.5, true));
        assert_eq!(source.file_time_s, 12.5);
        assert_eq!(source.game_time_s, 492.0);
        assert_eq!(source.subtype.as_deref(), Some("3"));
        assert_eq!(source.assisters, vec!["Ally".to_string()]);
    }

    #[test]
    fn selection_requires_the_local_player_and_the_toggle() {
        let settings = CoachSettings::default();
        let kill = SourceEvent::from_clip_marker(&marker(EventKind::ChampionKill, 1.0, true));
        let bystander = SourceEvent::from_clip_marker(&marker(EventKind::ChampionKill, 1.0, false));
        let assist = SourceEvent::from_clip_marker(&marker(EventKind::ChampionAssist, 1.0, true));
        let dragon = SourceEvent::from_clip_marker(&marker(EventKind::DragonKill, 1.0, true));
        let inhib = SourceEvent::from_clip_marker(&marker(EventKind::InhibKilled, 1.0, true));
        assert!(event_selected(&settings, &kill));
        assert!(!event_selected(&settings, &bystander));
        assert!(!event_selected(&settings, &assist));
        assert!(!event_selected(&settings, &dragon));
        assert!(!event_selected(&settings, &inhib));

        let mut objectives = settings.clone();
        objectives.clip_objectives = true;
        assert!(event_selected(&objectives, &dragon));
        assert!(event_selected(&objectives, &inhib));
        assert!(!event_selected(
            &objectives,
            &SourceEvent::from_clip_marker(&marker(EventKind::DragonKill, 1.0, false))
        ));
    }

    #[test]
    fn supplemental_kinds_are_the_ones_the_sidecar_drops() {
        assert!(is_supplemental_coach_event(EventKind::Multikill));
        assert!(is_supplemental_coach_event(EventKind::InhibKilled));
        assert!(!is_supplemental_coach_event(EventKind::ChampionKill));
        assert!(!is_supplemental_coach_event(EventKind::Ace));
    }
}
