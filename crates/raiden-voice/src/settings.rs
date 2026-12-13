//! Voice-coach settings that are safe to apply while speaking.
//!
//! The settings centre (#37) edits four voice categories independently, plus a
//! global mute, a playback volume and a speaking-rate tier. All four live here
//! so the same rules are used by the arbiter, the settings UI and the tests:
//!
//! - [`CueCategory`] maps every spoken priority onto exactly one of the four
//!   user switches. The mapping never changes the #26 total order; it only
//!   decides whether a cue of that kind is allowed to speak at all.
//! - [`VoiceGates`] is the four-switch matrix. Turning one class off must never
//!   affect another class.
//! - [`SpeechProfile`] carries the rate and volume stamped on each cue so a
//!   backend (sherpa-onnx, Windows TTS or a recording stub) applies the same
//!   numbers and tests can assert them without an audio device.

use crate::coach::CuePriority;

/// The four independently switchable kinds of voice coach speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CueCategory {
    /// Opening-demonstration narration (`开场讲解`).
    DemoNarration,
    /// In-workout live cues: corrections, station guidance and the
    /// full-body-lost emergency (`跟练轻提示`).
    LiveCue,
    /// Milestone rep counts (`有效次数报数`).
    RepCount,
    /// Rest-countdown reminders (`休息倒计时提醒`).
    RestReminder,
}

impl CueCategory {
    /// All four categories, in settings-page order.
    pub const ALL: [Self; 4] = [
        Self::DemoNarration,
        Self::LiveCue,
        Self::RepCount,
        Self::RestReminder,
    ];

    /// The category a priority belongs to.
    ///
    /// This is a partition of the #26 total order, not a second ordering:
    /// every priority maps to exactly one switch, and the arbiter still drops
    /// or preempts purely by [`CuePriority`].
    pub const fn of(priority: CuePriority) -> Self {
        match priority {
            CuePriority::Narration => Self::DemoNarration,
            CuePriority::Correction | CuePriority::StationGuidance | CuePriority::Emergency => {
                Self::LiveCue
            }
            CuePriority::RepCount => Self::RepCount,
            CuePriority::RestReminder => Self::RestReminder,
        }
    }

    /// Chinese label used by logs and the settings page.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::DemoNarration => "开场讲解",
            Self::LiveCue => "跟练轻提示",
            Self::RepCount => "有效次数报数",
            Self::RestReminder => "休息倒计时提醒",
        }
    }
}

/// The four independent voice switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoiceGates {
    /// Speak the opening demonstration.
    pub demo_narration: bool,
    /// Speak live corrections, station guidance and framing emergencies.
    pub live_cue: bool,
    /// Speak milestone rep counts.
    pub rep_count: bool,
    /// Speak rest-countdown reminders.
    pub rest_reminder: bool,
}

impl VoiceGates {
    /// Everything on: the default for a fresh install.
    pub const ALL_ON: Self = Self {
        demo_narration: true,
        live_cue: true,
        rep_count: true,
        rest_reminder: true,
    };

    /// Whether cues of `category` may speak.
    pub const fn allows(self, category: CueCategory) -> bool {
        match category {
            CueCategory::DemoNarration => self.demo_narration,
            CueCategory::LiveCue => self.live_cue,
            CueCategory::RepCount => self.rep_count,
            CueCategory::RestReminder => self.rest_reminder,
        }
    }

    /// The switch for `category`.
    pub const fn value(self, category: CueCategory) -> bool {
        self.allows(category)
    }

    /// Replaces the switch for `category` and leaves the other three alone.
    pub const fn with(self, category: CueCategory, enabled: bool) -> Self {
        match category {
            CueCategory::DemoNarration => Self {
                demo_narration: enabled,
                ..self
            },
            CueCategory::LiveCue => Self {
                live_cue: enabled,
                ..self
            },
            CueCategory::RepCount => Self {
                rep_count: enabled,
                ..self
            },
            CueCategory::RestReminder => Self {
                rest_reminder: enabled,
                ..self
            },
        }
    }
}

impl Default for VoiceGates {
    fn default() -> Self {
        Self::ALL_ON
    }
}

/// Speaking-rate tier exposed in the settings page (`慢 / 标准 / 略快`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SpeechRate {
    /// Slower, for following along.
    Slow,
    /// The engine's normal rate.
    #[default]
    Normal,
    /// Slightly faster.
    Fast,
}

impl SpeechRate {
    /// Every tier, in settings-page order.
    pub const ALL: [Self; 3] = [Self::Slow, Self::Normal, Self::Fast];

    /// Multiplier applied to the engine's normal rate.
    pub const fn speed_factor(self) -> f32 {
        match self {
            Self::Slow => 0.85,
            Self::Normal => 1.0,
            Self::Fast => 1.15,
        }
    }

    /// Short Chinese label.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Slow => "慢",
            Self::Normal => "标准",
            Self::Fast => "略快",
        }
    }
}

/// Rate and volume applied to one spoken cue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeechProfile {
    /// Speaking-rate tier.
    pub rate: SpeechRate,
    /// Playback volume in `0.0..=1.0`.
    pub volume: f32,
}

impl SpeechProfile {
    /// Builds a profile, clamping the volume into the supported range.
    pub fn new(rate: SpeechRate, volume: f32) -> Self {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            Self::DEFAULT_VOLUME
        };
        Self { rate, volume }
    }

    /// Volume used when the stored value is unusable.
    pub const DEFAULT_VOLUME: f32 = 0.8;

    /// Whether the cue would be inaudible.
    pub fn is_silent(self) -> bool {
        self.volume <= 0.0
    }
}

impl Default for SpeechProfile {
    fn default() -> Self {
        Self {
            rate: SpeechRate::default(),
            volume: Self::DEFAULT_VOLUME,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_priority_belongs_to_exactly_one_switch() {
        // The four switches partition the #26 total order: no priority is
        // unmapped and no priority is counted twice.
        let mut seen = Vec::new();
        for priority in CuePriority::ALL {
            let category = CueCategory::of(priority);
            if !seen.contains(&category) {
                seen.push(category);
            }
        }
        assert_eq!(seen.len(), CueCategory::ALL.len());
        assert_eq!(
            CueCategory::of(CuePriority::Narration),
            CueCategory::DemoNarration
        );
        for priority in [
            CuePriority::Emergency,
            CuePriority::Correction,
            CuePriority::StationGuidance,
        ] {
            assert_eq!(CueCategory::of(priority), CueCategory::LiveCue);
        }
        assert_eq!(
            CueCategory::of(CuePriority::RepCount),
            CueCategory::RepCount
        );
        assert_eq!(
            CueCategory::of(CuePriority::RestReminder),
            CueCategory::RestReminder
        );
    }

    #[test]
    fn each_switch_only_touches_its_own_category() {
        for category in CueCategory::ALL {
            let mut gates = VoiceGates::ALL_ON;
            assert!(gates.allows(category));
            gates = gates.with(category, false);
            assert!(!gates.allows(category));
            for other in CueCategory::ALL {
                assert_eq!(
                    gates.allows(other),
                    other != category,
                    "turning {category:?} off changed {other:?}"
                );
            }
            gates = gates.with(category, true);
            assert_eq!(gates, VoiceGates::ALL_ON);
        }
    }

    #[test]
    fn the_rate_tiers_have_the_documented_relative_speed() {
        assert!(SpeechRate::Slow.speed_factor() < SpeechRate::Normal.speed_factor());
        assert!(SpeechRate::Fast.speed_factor() > SpeechRate::Normal.speed_factor());
        assert_eq!(SpeechRate::Normal.speed_factor(), 1.0);
        assert_eq!(
            SpeechRate::ALL.map(SpeechRate::label_zh),
            ["慢", "标准", "略快"]
        );
    }

    #[test]
    fn the_volume_is_clamped_and_never_nan() {
        assert_eq!(SpeechProfile::new(SpeechRate::Normal, 0.35).volume, 0.35);
        assert_eq!(SpeechProfile::new(SpeechRate::Normal, -1.0).volume, 0.0);
        assert_eq!(SpeechProfile::new(SpeechRate::Normal, 3.0).volume, 1.0);
        assert_eq!(
            SpeechProfile::new(SpeechRate::Normal, f32::NAN).volume,
            SpeechProfile::DEFAULT_VOLUME
        );
        assert!(SpeechProfile::new(SpeechRate::Normal, 0.0).is_silent());
    }
}
