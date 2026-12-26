//! Runtime custom-exercise library loaded once at launch.
//!
//! `raiden-store` owns the on-disk `custom-exercises\<id>\` format; this Bevy
//! resource is the single lookup shared by the action list, 3D detail page,
//! opening demonstration, companion window, plans and history. Damaged
//! directories are skipped by the store with Chinese warnings which are logged
//! at launch and kept here for the action list.

use std::path::Path;

use bevy::prelude::Resource;
use raiden_exercise::{CustomExercise, ExerciseId, RepRange};
use raiden_motion::clip::{KinematicTemplate, MotionClip};
use raiden_store::{CustomExerciseError, CustomExerciseStore, LoadedCustomExercise};

use crate::avatar::pose::ClipPoseTrack;

/// Shared local custom-exercise library.
#[derive(Resource, Debug, Clone)]
pub struct CustomExercises {
    store: CustomExerciseStore,
    exercises: Vec<LoadedCustomExercise>,
    warnings: Vec<String>,
}

impl CustomExercises {
    /// Loads `%APPDATA%\raiden-health\custom-exercises`.
    pub fn load_default() -> Self {
        Self::load_store(CustomExerciseStore::open_default())
    }

    /// Loads from an explicit directory root; unit tests pass a temp dir.
    #[allow(
        dead_code,
        reason = "explicit-root loader used by custom-exercise tests and future import UI"
    )]
    pub fn load_at(root: impl AsRef<Path>) -> Self {
        Self::load_store(CustomExerciseStore::new(root.as_ref()))
    }

    /// Empty library at `root` (for pure unit tests that do not touch disk).
    pub fn empty_at(root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            store: CustomExerciseStore::new(root),
            exercises: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn load_store(store: CustomExerciseStore) -> Self {
        let outcome = store.load();
        Self {
            store,
            exercises: outcome.exercises,
            warnings: outcome.warnings,
        }
    }

    /// Reloads from disk and replaces the in-memory list.
    pub fn reload(&mut self) {
        let outcome = self.store.load();
        self.exercises = outcome.exercises;
        self.warnings = outcome.warnings;
    }

    /// All loaded custom exercises (oldest first, then by id).
    pub fn list(&self) -> &[LoadedCustomExercise] {
        &self.exercises
    }

    /// Warnings from the last scan (one per skipped damaged directory).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Looks up one loaded custom exercise.
    pub fn get(&self, id: ExerciseId) -> Option<&LoadedCustomExercise> {
        self.exercises
            .iter()
            .find(|loaded| loaded.metadata.id == id)
    }

    /// Whether `id` exists in the local custom library.
    pub fn contains(&self, id: ExerciseId) -> bool {
        self.get(id).is_some()
    }

    /// Whether `id` can be used for a new local custom exercise directory.
    pub fn id_available(&self, id: ExerciseId) -> bool {
        if self.contains(id) {
            return false;
        }
        self.store
            .dir_for(id)
            .map(|directory| !directory.exists())
            .unwrap_or(false)
    }

    /// User-visible name: built-in registry name, local custom name, or the
    /// generic fallback when a custom exercise was deleted after being
    /// referenced by a plan or history record.
    pub fn name_zh(&self, id: ExerciseId) -> String {
        if let Some(loaded) = self.get(id) {
            return loaded.metadata.name_zh.clone();
        }
        id.spec().name_zh.to_string()
    }

    /// Metadata of a loaded custom exercise.
    pub fn metadata(&self, id: ExerciseId) -> Option<&CustomExercise> {
        self.get(id).map(|loaded| &loaded.metadata)
    }

    /// Kinematic template embedded in a loaded custom exercise clip.
    pub fn kinematic_template(&self, id: ExerciseId) -> Option<&KinematicTemplate> {
        self.clip(id)?.kinematic_template.as_ref()
    }

    /// Whether the custom exercise has a valid, discriminative template that
    /// the generic camera counter can measure from 2D keypoints.
    pub fn supports_camera_counting(&self, id: ExerciseId) -> bool {
        self.kinematic_template(id)
            .is_some_and(KinematicTemplate::is_generic_usable)
    }

    /// Every loaded custom exercise whose template is usable for generic
    /// camera counting, keyed by its stable custom id.
    pub fn usable_templates(&self) -> Vec<(ExerciseId, KinematicTemplate)> {
        self.exercises
            .iter()
            .filter_map(|loaded| {
                let template = loaded.clip.kinematic_template.as_ref()?;
                template
                    .is_generic_usable()
                    .then(|| (loaded.metadata.id, template.clone()))
            })
            .collect()
    }

    /// Clip of a loaded custom exercise.
    pub fn clip(&self, id: ExerciseId) -> Option<&MotionClip> {
        self.get(id).map(|loaded| &loaded.clip)
    }

    /// Builds the playback track for a loaded custom exercise, honoring its
    /// default mirror flag. Returns `None` for built-in or missing exercises.
    pub fn clip_track(&self, id: ExerciseId) -> Option<ClipPoseTrack> {
        let loaded = self.get(id)?;
        Some(ClipPoseTrack::from_clip(loaded.clip.clone()).with_mirrored(loaded.metadata.mirrored))
    }

    /// Reference tempo in seconds per repetition.
    pub fn tempo_seconds(&self, id: ExerciseId) -> u8 {
        self.metadata(id)
            .map_or(id.spec().tempo_seconds, |metadata| metadata.tempo_seconds)
    }

    /// Default sets for a fresh quick-start selection of `id`.
    pub fn default_sets(&self, id: ExerciseId) -> u8 {
        self.metadata(id)
            .map_or(id.spec().default_sets, |metadata| metadata.default_sets)
    }

    /// Default target reps for a fresh quick-start selection of `id`.
    pub fn default_reps(&self, id: ExerciseId) -> u8 {
        self.metadata(id)
            .map_or(id.spec().rep_range.default, |metadata| {
                metadata.default_reps
            })
    }

    /// Target rep range used by steppers and plan slots.
    pub fn rep_range(&self, id: ExerciseId) -> RepRange {
        self.metadata(id)
            .map_or(id.spec().rep_range, CustomExercise::rep_range)
    }

    /// Saves a new or replacement custom exercise atomically and reloads.
    #[allow(
        dead_code,
        reason = "save entry point consumed by the video-import flow (#99) and tests"
    )]
    pub fn save(
        &mut self,
        metadata: &CustomExercise,
        clip: &MotionClip,
    ) -> Result<(), CustomExerciseError> {
        self.store.save(metadata, clip)?;
        self.reload();
        Ok(())
    }

    /// Deletes one local custom exercise directory and reloads.
    pub fn delete(&mut self, id: ExerciseId) -> Result<(), CustomExerciseError> {
        let result = self.store.delete(id);
        self.reload();
        result
    }

    /// Renames one custom exercise and reloads.
    #[allow(
        dead_code,
        reason = "rename entry point exposed for custom-exercise management/tests"
    )]
    pub fn rename(
        &mut self,
        id: ExerciseId,
        new_name: impl Into<String>,
    ) -> Result<CustomExercise, CustomExerciseError> {
        let updated = self.store.rename(id, new_name)?;
        self.reload();
        Ok(updated)
    }

    /// Changes default sets/reps of one custom exercise and reloads.
    #[allow(
        dead_code,
        reason = "defaults update entry point exposed for management/tests"
    )]
    pub fn update_defaults(
        &mut self,
        id: ExerciseId,
        default_sets: u8,
        default_reps: u8,
    ) -> Result<CustomExercise, CustomExerciseError> {
        let updated = self.store.update_defaults(id, default_sets, default_reps)?;
        self.reload();
        Ok(updated)
    }
}

impl Default for CustomExercises {
    fn default() -> Self {
        Self::empty_at(std::path::PathBuf::from("custom-exercises"))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use raiden_motion::clip::{
        KinematicDriver, KinematicTemplate, MotionClip, MotionKeyframe, PHASE_SAMPLE_COUNT,
    };

    use super::*;

    fn clip(slug: &str) -> MotionClip {
        let mut metadata = BTreeMap::new();
        metadata.insert("exercise_id".to_string(), format!("custom:{slug}"));
        MotionClip::new(
            10.0,
            0.2,
            metadata,
            vec![
                MotionKeyframe::rest(),
                MotionKeyframe::rest(),
                MotionKeyframe::rest(),
            ],
        )
        .expect("valid clip")
    }

    #[test]
    fn saving_and_restarting_loads_custom_exercises_and_clip_tracks() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        assert!(library.list().is_empty());

        let metadata = CustomExercise::new(
            ExerciseId::custom("demo_move").unwrap(),
            "我的示范动作",
            4,
            15,
            3,
            ["先站稳", "慢慢完成动作"],
            true,
            1_700_000_000,
        )
        .unwrap();
        library.save(&metadata, &clip("demo_move")).unwrap();
        assert!(library.contains(metadata.id));
        assert_eq!(library.name_zh(metadata.id), "我的示范动作");
        assert_eq!(library.default_sets(metadata.id), 4);
        assert_eq!(library.default_reps(metadata.id), 15);
        assert_eq!(library.tempo_seconds(metadata.id), 3);
        assert_eq!(library.rep_range(metadata.id).max, 99);
        let track = library.clip_track(metadata.id).expect("custom track");
        assert!(track.is_mirrored());
        assert_eq!(track.cycle_seconds(), 0.2);

        // A fresh resource simulates the next app launch.
        let restarted = CustomExercises::load_at(&root);
        assert_eq!(restarted.list().len(), 1);
        assert_eq!(restarted.list()[0].metadata, metadata);
        assert_eq!(restarted.list()[0].clip, clip("demo_move"));

        // Built-in names/ranges remain untouched.
        assert_eq!(restarted.name_zh(ExerciseId::GobletSquat), "哑铃高脚杯深蹲");
        assert_eq!(restarted.rep_range(ExerciseId::GobletSquat).max, 12);
        assert!(restarted.clip_track(ExerciseId::GobletSquat).is_none());

        library.delete(metadata.id).unwrap();
        assert!(library.list().is_empty());
        assert!(CustomExercises::load_at(&root).list().is_empty());
    }

    #[test]
    fn a_usable_template_enables_camera_counting_without_changing_demo_only_library_data() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("custom-exercises");
        let mut library = CustomExercises::load_at(&root);
        let id = ExerciseId::custom("camera_move").unwrap();
        let metadata = CustomExercise::new(
            id,
            "摄像头动作",
            2,
            10,
            2,
            ["慢慢完成动作"],
            false,
            1_700_000_000,
        )
        .unwrap();
        let mut usable_clip = clip("camera_move");
        let curve = (0..PHASE_SAMPLE_COUNT)
            .map(|index| {
                let phase = index as f32 / (PHASE_SAMPLE_COUNT - 1) as f32;
                0.2 + 0.65 * 0.5 * (1.0 - (std::f32::consts::TAU * phase).cos())
            })
            .collect::<Vec<_>>();
        usable_clip.kinematic_template = Some(KinematicTemplate {
            cycle_seconds: 2.0,
            phase_sample_count: PHASE_SAMPLE_COUNT,
            drivers: vec![KinematicDriver {
                role: raiden_motion::BoneRole::LeftUpperArm,
                amplitude_rad: 1.3,
                peak_angle_rad: 1.5,
                valley_angle_rad: 0.2,
                peak_threshold_rad: 0.2 + 0.75 * 1.3,
                valley_threshold_rad: 0.2 + 0.25 * 1.3,
                reference_curve: curve,
            }],
        });
        library.save(&metadata, &usable_clip).unwrap();
        assert!(library.supports_camera_counting(id));
        assert_eq!(library.usable_templates().len(), 1);
        assert_eq!(library.usable_templates()[0].0, id);

        let weak_id = ExerciseId::custom("weak_move").unwrap();
        let weak_metadata = CustomExercise::new(
            weak_id,
            "曲线较弱动作",
            2,
            10,
            2,
            Vec::<String>::new(),
            false,
            1_700_000_001,
        )
        .unwrap();
        let mut weak_clip = clip("weak_move");
        weak_clip.kinematic_template = Some(KinematicTemplate {
            cycle_seconds: 2.0,
            phase_sample_count: PHASE_SAMPLE_COUNT,
            drivers: Vec::new(),
        });
        library.save(&weak_metadata, &weak_clip).unwrap();
        assert!(!library.supports_camera_counting(weak_id));
        assert_eq!(library.usable_templates().len(), 1);
        // Built-ins still never have custom templates.
        assert!(!library.supports_camera_counting(ExerciseId::GobletSquat));
    }

    #[test]
    fn deleted_custom_exercise_keeps_a_readable_fallback_name() {
        let library = CustomExercises::empty_at("unused");
        let id = ExerciseId::custom("gone").unwrap();
        assert_eq!(library.name_zh(id), "自定义动作");
        assert!(!library.contains(id));
    }
}
