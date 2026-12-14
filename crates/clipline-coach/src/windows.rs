//! Pre/post windows around selected events, merged when they overlap.

use std::collections::HashSet;

use crate::events::{event_selected, kind_label, kind_rank, SourceEvent};
use crate::settings::CoachSettings;

/// One clip to cut from the session recording.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedClip {
    pub clip_id: String,
    pub labels: Vec<String>,
    /// Selected events in file-time order.
    pub events: Vec<SourceEvent>,
    pub start_s: f64,
    pub end_s: f64,
    /// Game clock of the event that named the clip.
    pub game_time_s: f64,
}

/// Build clip windows for `duration_s` of session media.
///
/// An invalid or disabled settings value yields no clips. The caller reports
/// that separately so a disabled coach pass can still keep source events.
pub fn plan_clips(
    events: &[SourceEvent],
    settings: &CoachSettings,
    duration_s: f64,
) -> Vec<PlannedClip> {
    if settings.validate().is_err()
        || !settings.enabled
        || !duration_s.is_finite()
        || duration_s <= 0.0
    {
        return Vec::new();
    }

    let mut selected: Vec<&SourceEvent> = events
        .iter()
        .filter(|event| {
            event.file_time_s.is_finite()
                && (0.0..duration_s).contains(&event.file_time_s)
                && event_selected(settings, event)
        })
        .collect();
    selected.sort_by(|left, right| {
        left.file_time_s
            .total_cmp(&right.file_time_s)
            .then(left.game_time_s.total_cmp(&right.game_time_s))
            .then(kind_rank(left.kind).cmp(&kind_rank(right.kind)))
    });

    struct Window {
        start_s: f64,
        end_s: f64,
        events: Vec<SourceEvent>,
    }

    let mut windows: Vec<Window> = Vec::new();
    for event in selected {
        let start_s = (event.file_time_s - settings.pre_roll_s).max(0.0);
        let end_s = (event.file_time_s + settings.post_roll_s).min(duration_s);
        if end_s <= start_s {
            continue;
        }
        if let Some(current) = windows.last_mut() {
            if start_s <= current.end_s + settings.merge_gap_s {
                current.start_s = current.start_s.min(start_s);
                current.end_s = current.end_s.max(end_s);
                current.events.push(event.clone());
                continue;
            }
        }
        windows.push(Window {
            start_s,
            end_s,
            events: vec![event.clone()],
        });
    }

    let mut used = HashSet::new();
    windows
        .into_iter()
        .map(|window| {
            let primary = window
                .events
                .iter()
                .min_by(|left, right| {
                    kind_rank(left.kind).cmp(&kind_rank(right.kind)).then(
                        left.file_time_s
                            .total_cmp(&right.file_time_s)
                            .then(left.game_time_s.total_cmp(&right.game_time_s)),
                    )
                })
                .expect("window has an event");
            let label = kind_label(primary.kind).unwrap_or("event");
            let game_time_s = primary.game_time_s;
            let base = format!("{label}-{}", clock_stamp(game_time_s));
            let clip_id = unique_id(&mut used, base);
            let mut labels = Vec::new();
            for event in &window.events {
                if let Some(label) = kind_label(event.kind) {
                    if !labels.iter().any(|existing: &String| existing == label) {
                        labels.push(label.to_string());
                    }
                }
            }
            PlannedClip {
                clip_id,
                labels,
                events: window.events,
                start_s: window.start_s,
                end_s: window.end_s,
                game_time_s,
            }
        })
        .collect()
}

fn clock_stamp(game_time_s: f64) -> String {
    let total = game_time_s.max(0.0).floor() as u64;
    format!("{:02}{:02}", total / 60, total % 60)
}

fn unique_id(used: &mut HashSet<String>, base: String) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipline_events::EventKind;

    fn ev(kind: EventKind, file_time: f64, game_time: f64, local: bool) -> SourceEvent {
        SourceEvent {
            file_time_s: file_time,
            game_time_s: game_time,
            kind,
            actor: if local { "Me".into() } else { "Them".into() },
            victim: Some("Target".into()),
            assisters: Vec::new(),
            subtype: None,
            involves_local_player: local,
        }
    }

    #[test]
    fn default_window_is_fifteen_before_and_eight_after() {
        let clips = plan_clips(
            &[ev(EventKind::ChampionKill, 100.0, 492.0, true)],
            &CoachSettings::default(),
            1000.0,
        );
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].start_s, 85.0);
        assert_eq!(clips[0].end_s, 108.0);
        assert_eq!(clips[0].clip_id, "kill-0812");
        assert_eq!(clips[0].labels, vec!["kill".to_string()]);
    }

    #[test]
    fn windows_clamp_to_the_recording() {
        let clips = plan_clips(
            &[ev(EventKind::ChampionDeath, 2.0, 70.0, true)],
            &CoachSettings::default(),
            6.0,
        );
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].start_s, 0.0);
        assert_eq!(clips[0].end_s, 6.0);
        assert_eq!(clips[0].clip_id, "death-0110");
    }

    #[test]
    fn teamfight_overlaps_merge_and_a_death_names_the_clip() {
        let events = vec![
            ev(EventKind::ChampionKill, 100.0, 490.0, true),
            ev(EventKind::ChampionAssist, 102.0, 492.0, true),
            ev(EventKind::ChampionDeath, 105.0, 495.0, true),
            ev(EventKind::Multikill, 108.0, 498.0, true),
            ev(EventKind::ChampionKill, 111.0, 501.0, true),
        ];
        let settings = CoachSettings {
            clip_assists: true,
            ..CoachSettings::default()
        };
        let clips = plan_clips(&events, &settings, 1000.0);
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].events.len(), 5);
        assert_eq!(clips[0].start_s, 85.0);
        assert_eq!(clips[0].end_s, 119.0);
        assert_eq!(clips[0].clip_id, "death-0815");
        assert_eq!(
            clips[0].labels,
            vec![
                "kill".to_string(),
                "assist".to_string(),
                "death".to_string(),
                "multikill".to_string(),
            ]
        );
    }

    #[test]
    fn events_outside_each_others_windows_stay_separate() {
        let clips = plan_clips(
            &[
                ev(EventKind::ChampionKill, 100.0, 400.0, true),
                ev(EventKind::ChampionKill, 140.0, 440.0, true),
            ],
            &CoachSettings::default(),
            1000.0,
        );
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].end_s, 108.0);
        assert_eq!(clips[1].start_s, 125.0);
    }

    #[test]
    fn merge_gap_bridges_a_short_quiet_stretch() {
        // Kill window is [85, 108]. Death window is [115, 138]. The 7s gap
        // stays two clips until merge_gap_s reaches that quiet stretch.
        let far = [
            ev(EventKind::ChampionKill, 100.0, 400.0, true),
            ev(EventKind::ChampionDeath, 130.0, 430.0, true),
        ];
        assert_eq!(plan_clips(&far, &CoachSettings::default(), 1000.0).len(), 2);
        let bridged = CoachSettings {
            merge_gap_s: 7.0,
            ..CoachSettings::default()
        };
        let merged = plan_clips(&far, &bridged, 1000.0);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].start_s, 85.0);
        assert_eq!(merged[0].end_s, 138.0);
        assert_eq!(merged[0].events.len(), 2);
    }

    #[test]
    fn toggles_drop_bystanders_assists_and_objectives() {
        let events = [
            ev(EventKind::ChampionKill, 50.0, 200.0, false),
            ev(EventKind::ChampionAssist, 80.0, 230.0, true),
            ev(EventKind::DragonKill, 90.0, 240.0, true),
            ev(EventKind::ChampionKill, 200.0, 360.0, true),
            ev(EventKind::Multikill, 200.5, 360.5, true),
        ];
        let clips = plan_clips(&events, &CoachSettings::default(), 1000.0);
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].events.len(), 2);
        assert!(clips[0]
            .events
            .iter()
            .all(|event| event.involves_local_player));
    }

    #[test]
    fn duplicate_game_times_get_a_numeric_suffix() {
        let clips = plan_clips(
            &[
                ev(EventKind::ChampionDeath, 30.0, 75.0, true),
                ev(EventKind::ChampionDeath, 80.0, 75.2, true),
            ],
            &CoachSettings::default(),
            1000.0,
        );
        assert_eq!(clips[0].clip_id, "death-0115");
        assert_eq!(clips[1].clip_id, "death-0115-2");
    }

    #[test]
    fn disabled_settings_plan_nothing() {
        let settings = CoachSettings {
            enabled: false,
            ..CoachSettings::default()
        };
        assert!(plan_clips(
            &[ev(EventKind::ChampionKill, 10.0, 10.0, true)],
            &settings,
            100.0
        )
        .is_empty());
    }
}
