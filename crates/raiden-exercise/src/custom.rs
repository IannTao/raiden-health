//! Local custom-exercise metadata (`custom-exercises\<id>\exercise.json`).
//!
//! The pure domain model lives here so `raiden-store` only translates to and
//! from JSON and `raiden-app` can show custom actions without depending on
//! file I/O. A custom exercise always belongs to one local clip
//! (`motion.rmotion`) and runs in no-recognition companion mode until Phase 2
//! generic counting is enabled.

use crate::{ExerciseId, RepRange};

/// Current `exercise.json` schema version.
pub const CUSTOM_EXERCISE_SCHEMA_VERSION: u32 = 1;
/// Smallest configurable default set count.
pub const CUSTOM_SETS_MIN: u8 = 1;
/// Largest configurable default set count (matches the quick-start range).
pub const CUSTOM_SETS_MAX: u8 = 5;
/// Smallest configurable default rep target.
pub const CUSTOM_REPS_MIN: u8 = 1;
/// Largest configurable default rep target.
pub const CUSTOM_REPS_MAX: u8 = 99;
/// Smallest reference tempo in seconds per repetition.
pub const CUSTOM_TEMPO_MIN: u8 = 1;
/// Largest reference tempo in seconds per repetition.
pub const CUSTOM_TEMPO_MAX: u8 = 30;
/// Maximum number of short Chinese tip lines kept.
pub const CUSTOM_TIPS_MAX: usize = 6;
/// Maximum characters of one tip line.
pub const CUSTOM_TIP_CHARS_MAX: usize = 80;
/// Maximum characters of the exercise display name.
pub const CUSTOM_NAME_CHARS_MAX: usize = 40;

/// Metadata of one locally stored custom exercise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomExercise {
    /// Stable custom exercise id (`custom:<slug>`).
    pub id: ExerciseId,
    /// Chinese display name shown in lists, plans and history.
    pub name_zh: String,
    /// Default sets per session, clamped to `1..=5`.
    pub default_sets: u8,
    /// Default target reps per set, clamped to `1..=99`.
    pub default_reps: u8,
    /// Reference seconds per repetition, clamped to `1..=30`.
    pub tempo_seconds: u8,
    /// Short Chinese key-point lines shown on the detail page and in the
    /// opening demonstration subtitles.
    pub tips_zh: Vec<String>,
    /// Whether playback is mirrored left/right by default.
    pub mirrored: bool,
    /// Creation timestamp supplied by the caller in Unix seconds.
    pub created_at_unix_seconds: i64,
}

impl CustomExercise {
    /// Builds sanitized metadata for a custom id. Returns a clear Chinese
    /// reason when the id or name cannot be used.
    #[allow(
        clippy::too_many_arguments,
        reason = "positional metadata fields mirror the persisted exercise.json schema"
    )]
    pub fn new(
        id: ExerciseId,
        name_zh: impl Into<String>,
        default_sets: u8,
        default_reps: u8,
        tempo_seconds: u8,
        tips_zh: impl IntoIterator<Item = impl Into<String>>,
        mirrored: bool,
        created_at_unix_seconds: i64,
    ) -> Result<Self, String> {
        if !id.is_custom() {
            return Err("自定义动作需要一个本地动作编号（custom:...）".to_string());
        }
        let name_zh = name_zh.into().trim().to_string();
        if name_zh.is_empty() {
            return Err("动作名称不能为空".to_string());
        }
        if name_zh.chars().count() > CUSTOM_NAME_CHARS_MAX {
            return Err(format!("动作名称不能超过 {CUSTOM_NAME_CHARS_MAX} 个字"));
        }
        let mut tips = Vec::new();
        for tip in tips_zh {
            let tip = tip.into().trim().to_string();
            if tip.is_empty() {
                continue;
            }
            let tip = if tip.chars().count() > CUSTOM_TIP_CHARS_MAX {
                tip.chars().take(CUSTOM_TIP_CHARS_MAX).collect()
            } else {
                tip
            };
            tips.push(tip);
            if tips.len() >= CUSTOM_TIPS_MAX {
                break;
            }
        }
        Ok(Self {
            id,
            name_zh,
            default_sets: default_sets.clamp(CUSTOM_SETS_MIN, CUSTOM_SETS_MAX),
            default_reps: default_reps.clamp(CUSTOM_REPS_MIN, CUSTOM_REPS_MAX),
            tempo_seconds: tempo_seconds.clamp(CUSTOM_TEMPO_MIN, CUSTOM_TEMPO_MAX),
            tips_zh: tips,
            mirrored,
            created_at_unix_seconds,
        })
    }

    /// Re-applies the same field clamps and trims after a metadata edit.
    pub fn sanitized(self) -> Result<Self, String> {
        Self::new(
            self.id,
            self.name_zh,
            self.default_sets,
            self.default_reps,
            self.tempo_seconds,
            self.tips_zh,
            self.mirrored,
            self.created_at_unix_seconds,
        )
    }

    /// Target rep range used by quick-start, plan slots and rest steppers.
    pub fn rep_range(&self) -> RepRange {
        RepRange {
            min: CUSTOM_REPS_MIN,
            max: CUSTOM_REPS_MAX,
            default: self.default_reps,
        }
    }

    /// Copy with a new display name, keeping every other field.
    pub fn with_name(&self, name_zh: impl Into<String>) -> Result<Self, String> {
        let mut next = self.clone();
        next.name_zh = name_zh.into();
        next.sanitized()
    }

    /// Copy with new default sets/reps, keeping every other field.
    pub fn with_defaults(&self, default_sets: u8, default_reps: u8) -> Result<Self, String> {
        let mut next = self.clone();
        next.default_sets = default_sets;
        next.default_reps = default_reps;
        next.sanitized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> CustomExercise {
        CustomExercise::new(
            ExerciseId::custom("demo_move").expect("valid slug"),
            " 我的示范动作 ",
            3,
            12,
            4,
            [" 先站稳 ", "", "再慢慢完成动作"],
            false,
            1_767_225_600,
        )
        .expect("valid metadata")
    }

    #[test]
    fn custom_exercise_sanitizes_name_tips_and_ranges() {
        let exercise = base();
        assert_eq!(exercise.id.as_str(), "custom:demo_move");
        assert_eq!(exercise.id.custom_slug(), Some("demo_move"));
        assert_eq!(exercise.name_zh, "我的示范动作");
        assert_eq!(exercise.tips_zh, vec!["先站稳", "再慢慢完成动作"]);

        let clamped = CustomExercise::new(
            exercise.id,
            "范围钳制",
            99,
            250,
            0,
            Vec::<String>::new(),
            true,
            0,
        )
        .expect("clamped metadata");
        assert_eq!(clamped.default_sets, CUSTOM_SETS_MAX);
        assert_eq!(clamped.default_reps, CUSTOM_REPS_MAX);
        assert_eq!(clamped.tempo_seconds, CUSTOM_TEMPO_MIN);
        assert_eq!(clamped.rep_range().default, CUSTOM_REPS_MAX);
    }

    #[test]
    fn custom_exercise_rejects_builtin_ids_and_blank_names() {
        assert!(
            CustomExercise::new(
                ExerciseId::GobletSquat,
                "名字",
                3,
                10,
                4,
                Vec::<String>::new(),
                false,
                0,
            )
            .is_err()
        );
        assert!(
            CustomExercise::new(
                ExerciseId::custom("demo_move").unwrap(),
                "   ",
                3,
                10,
                4,
                Vec::<String>::new(),
                false,
                0,
            )
            .is_err()
        );
    }

    #[test]
    fn rename_and_defaults_keep_other_fields() {
        let exercise = base();
        let renamed = exercise.with_name("新的名字").unwrap();
        assert_eq!(renamed.name_zh, "新的名字");
        assert_eq!(renamed.default_reps, exercise.default_reps);
        let updated = renamed.with_defaults(5, 20).unwrap();
        assert_eq!(updated.default_sets, 5);
        assert_eq!(updated.default_reps, 20);
        assert_eq!(updated.tips_zh, exercise.tips_zh);
    }

    #[test]
    fn custom_ids_round_trip_and_reject_unsafe_slugs() {
        let id = ExerciseId::custom("my_move-01").unwrap();
        assert!(id.is_custom());
        assert_eq!(ExerciseId::parse("custom:my_move-01"), Some(id));
        assert_eq!(id.as_str(), "custom:my_move-01");
        assert_eq!(
            ExerciseId::parse("goblet_squat"),
            Some(ExerciseId::GobletSquat)
        );
        assert!(ExerciseId::parse("custom:").is_none());
        assert!(ExerciseId::parse("custom:../escape").is_none());
        assert!(ExerciseId::parse("custom:UPPER").is_none());
        assert!(ExerciseId::parse("custom:with space").is_none());
        assert!(id.spec().name_zh == "自定义动作");
        assert!(!id.spec().has_analyzer);
    }
}
