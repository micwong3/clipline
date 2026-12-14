//! Which League moments to cut, and how wide each clip is.

use serde::{Deserialize, Serialize};

fn enabled() -> bool {
    true
}

fn on() -> bool {
    true
}

fn pre_roll_s() -> f64 {
    15.0
}

fn post_roll_s() -> f64 {
    8.0
}

/// Seconds of quiet between two windows that still count as one clip.
fn merge_gap_s() -> f64 {
    0.0
}

/// Settings for automatic post-game coach clips.
///
/// Defaults keep kills, deaths, and multikills. Assists and objectives stay
/// off until the user turns them on. Windows are 15 seconds before the event
/// and 8 seconds after. Overlapping windows merge; `merge_gap_s` adds extra
/// slack so a short gap still becomes one clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoachSettings {
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default = "on")]
    pub clip_kills: bool,
    #[serde(default = "on")]
    pub clip_deaths: bool,
    #[serde(default)]
    pub clip_assists: bool,
    #[serde(default = "on")]
    pub clip_multikills: bool,
    #[serde(default)]
    pub clip_objectives: bool,
    #[serde(default = "pre_roll_s")]
    pub pre_roll_s: f64,
    #[serde(default = "post_roll_s")]
    pub post_roll_s: f64,
    #[serde(default = "merge_gap_s")]
    pub merge_gap_s: f64,
}

impl Default for CoachSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            clip_kills: true,
            clip_deaths: true,
            clip_assists: false,
            clip_multikills: true,
            clip_objectives: false,
            pre_roll_s: pre_roll_s(),
            post_roll_s: post_roll_s(),
            merge_gap_s: merge_gap_s(),
        }
    }
}

impl CoachSettings {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value, max) in [
            ("pre-roll", self.pre_roll_s, 120.0),
            ("post-roll", self.post_roll_s, 120.0),
            ("merge gap", self.merge_gap_s, 60.0),
        ] {
            if !value.is_finite() || !(0.0..=max).contains(&value) {
                return Err(format!("coach {name} must be between 0 and {max} seconds"));
            }
        }
        if self.pre_roll_s + self.post_roll_s < 0.5 {
            return Err("coach clip window must be at least 0.5 seconds".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_kills_deaths_and_multikills() {
        let settings = CoachSettings::default();
        assert!(settings.enabled);
        assert!(settings.clip_kills && settings.clip_deaths && settings.clip_multikills);
        assert!(!settings.clip_assists && !settings.clip_objectives);
        assert_eq!(settings.pre_roll_s, 15.0);
        assert_eq!(settings.post_roll_s, 8.0);
        assert_eq!(settings.merge_gap_s, 0.0);
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn empty_json_uses_the_same_defaults() {
        let settings: CoachSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, CoachSettings::default());
    }

    #[test]
    fn rejects_a_window_that_cannot_be_cut() {
        let zero = CoachSettings {
            pre_roll_s: 0.0,
            post_roll_s: 0.0,
            ..CoachSettings::default()
        };
        assert!(zero.validate().is_err());
        let negative = CoachSettings {
            pre_roll_s: -1.0,
            ..CoachSettings::default()
        };
        assert!(negative.validate().is_err());
        let nan = CoachSettings {
            merge_gap_s: f64::NAN,
            ..CoachSettings::default()
        };
        assert!(nan.validate().is_err());
    }
}
