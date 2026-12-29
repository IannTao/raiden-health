//! Canonical humanoid pose data and the [`PoseTrack`] seam.
//!
//! Every exercise animation is expressed in a *canonical humanoid space*:
//! the torso points up along `+Y`, both arms hang straight down along `-Y`,
//! and the legs point down along `-Y`. A canonical pose stores one local joint
//! rotation per [`BoneRole`] relative to that canonical rest pose. The
//! retargeting layer in [`super::rig`] turns those canonical rotations into
//! local rotations for whatever rest pose the active skeleton actually has
//! (vertical arms, MMD A-pose, Mixamo/Rigify T-pose and any bone roll).
//!
//! The procedural curves for the five V1 exercises live in
//! [`ProceduralPoseTrack`]. Future offline keyframe clips can implement
//! [`PoseTrack`] and be consumed by the exact same driver without touching
//! the rig or the screens.

use bevy::prelude::Quat;
use raiden_avatar::{BoneRole, CORE_BONES};
use raiden_exercise::ExerciseId;
use raiden_motion::clip::{MotionClip, MotionKeyframe};

use crate::avatar::demo::cycle_seconds;

/// Number of canonical humanoid roles the pose tracks can address, including
/// the optional shoulder, finger and toe bones.
pub const ROLE_COUNT: usize = BoneRole::ALL.len();

/// Largest shoulder/clavicle lift angle the procedural tracks request, in
/// radians (~11.5 degrees). Keeps overhead elevation subtle and safe.
pub const MAX_SHOULDER_LIFT: f32 = 0.20;

/// Relaxed finger curl per unit weight when grip is `0.0` (slight natural bend).
const FINGER_RELAXED_CURL: f32 = 0.14;
/// Full grip curl per unit weight when grip is `1.0` (holding a dumbbell).
const FINGER_GRIP_CURL: f32 = 1.00;
/// Relaxed thumb opposition at grip `0.0`; kept small so a resting hand keeps
/// its natural thumb-index spread almost intact.
const THUMB_RELAXED_OPPOSITION: f32 = 0.06;
/// Additional thumb opposition at full grip; `relaxed + grip` keeps the full
/// closed opposition at `0.50` rad.
const THUMB_GRIP_OPPOSITION: f32 = 0.44;
/// Per-joint curl weights: thumb, index, middle, ring, pinky; proximal,
/// intermediate, distal. Every weight is positive so fingers only flex toward
/// the palm and can never bend backwards.
const FINGER_WEIGHTS: [[f32; 3]; 5] = [
    [0.58, 0.68, 0.55],
    [0.90, 1.00, 0.78],
    [0.95, 1.05, 0.82],
    [0.92, 1.02, 0.80],
    [0.85, 0.95, 0.72],
];

/// Canonical direction a bone points along in the rest pose, in canonical
/// world coordinates (metres/unit axes).
pub(crate) const fn canonical_direction(role: BoneRole) -> CanonicalDirection {
    match role {
        BoneRole::Hips | BoneRole::Spine | BoneRole::Chest | BoneRole::Neck | BoneRole::Head => {
            CanonicalDirection::Up
        }
        BoneRole::LeftShoulder => CanonicalDirection::Left,
        BoneRole::RightShoulder => CanonicalDirection::Right,
        BoneRole::LeftFoot | BoneRole::LeftToe | BoneRole::RightFoot | BoneRole::RightToe => {
            CanonicalDirection::Forward
        }
        BoneRole::LeftUpperArm
        | BoneRole::LeftForeArm
        | BoneRole::LeftHand
        | BoneRole::LeftThumb1
        | BoneRole::LeftThumb2
        | BoneRole::LeftThumb3
        | BoneRole::LeftIndex1
        | BoneRole::LeftIndex2
        | BoneRole::LeftIndex3
        | BoneRole::LeftMiddle1
        | BoneRole::LeftMiddle2
        | BoneRole::LeftMiddle3
        | BoneRole::LeftRing1
        | BoneRole::LeftRing2
        | BoneRole::LeftRing3
        | BoneRole::LeftPinky1
        | BoneRole::LeftPinky2
        | BoneRole::LeftPinky3
        | BoneRole::RightUpperArm
        | BoneRole::RightForeArm
        | BoneRole::RightHand
        | BoneRole::RightThumb1
        | BoneRole::RightThumb2
        | BoneRole::RightThumb3
        | BoneRole::RightIndex1
        | BoneRole::RightIndex2
        | BoneRole::RightIndex3
        | BoneRole::RightMiddle1
        | BoneRole::RightMiddle2
        | BoneRole::RightMiddle3
        | BoneRole::RightRing1
        | BoneRole::RightRing2
        | BoneRole::RightRing3
        | BoneRole::RightPinky1
        | BoneRole::RightPinky2
        | BoneRole::RightPinky3
        | BoneRole::LeftThigh
        | BoneRole::LeftShin
        | BoneRole::RightThigh
        | BoneRole::RightShin => CanonicalDirection::Down,
    }
}

/// Which canonical axis a bone points along at rest.
///
/// The retargeting layer converts this to a world vector once per role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CanonicalDirection {
    Up,
    Down,
    Forward,
    Left,
    Right,
}

impl CanonicalDirection {
    /// Unit vector in canonical world space.
    pub(crate) const fn vector(self) -> bevy::prelude::Vec3 {
        match self {
            Self::Up => bevy::prelude::Vec3::Y,
            Self::Down => bevy::prelude::Vec3::NEG_Y,
            Self::Forward => bevy::prelude::Vec3::Z,
            Self::Left => bevy::prelude::Vec3::X,
            Self::Right => bevy::prelude::Vec3::NEG_X,
        }
    }
}

/// Slot of `role` in [`CanonicalPose`]'s fixed rotation array.
///
/// `BoneRole::ALL` is in the same declaration order as the enum.
pub(crate) const fn role_index(role: BoneRole) -> usize {
    role as usize
}

/// Parent bone of `role` in the canonical humanoid hierarchy.
pub(crate) const fn canonical_parent(role: BoneRole) -> Option<BoneRole> {
    match role {
        BoneRole::Hips => None,
        BoneRole::Spine => Some(BoneRole::Hips),
        BoneRole::Chest => Some(BoneRole::Spine),
        BoneRole::Neck => Some(BoneRole::Chest),
        BoneRole::Head => Some(BoneRole::Neck),
        BoneRole::LeftShoulder | BoneRole::RightShoulder => Some(BoneRole::Chest),
        BoneRole::LeftUpperArm => Some(BoneRole::LeftShoulder),
        BoneRole::LeftForeArm => Some(BoneRole::LeftUpperArm),
        BoneRole::LeftHand => Some(BoneRole::LeftForeArm),
        BoneRole::LeftThumb1
        | BoneRole::LeftIndex1
        | BoneRole::LeftMiddle1
        | BoneRole::LeftRing1
        | BoneRole::LeftPinky1 => Some(BoneRole::LeftHand),
        BoneRole::LeftThumb2 => Some(BoneRole::LeftThumb1),
        BoneRole::LeftThumb3 => Some(BoneRole::LeftThumb2),
        BoneRole::LeftIndex2 => Some(BoneRole::LeftIndex1),
        BoneRole::LeftIndex3 => Some(BoneRole::LeftIndex2),
        BoneRole::LeftMiddle2 => Some(BoneRole::LeftMiddle1),
        BoneRole::LeftMiddle3 => Some(BoneRole::LeftMiddle2),
        BoneRole::LeftRing2 => Some(BoneRole::LeftRing1),
        BoneRole::LeftRing3 => Some(BoneRole::LeftRing2),
        BoneRole::LeftPinky2 => Some(BoneRole::LeftPinky1),
        BoneRole::LeftPinky3 => Some(BoneRole::LeftPinky2),
        BoneRole::RightUpperArm => Some(BoneRole::RightShoulder),
        BoneRole::RightForeArm => Some(BoneRole::RightUpperArm),
        BoneRole::RightHand => Some(BoneRole::RightForeArm),
        BoneRole::RightThumb1
        | BoneRole::RightIndex1
        | BoneRole::RightMiddle1
        | BoneRole::RightRing1
        | BoneRole::RightPinky1 => Some(BoneRole::RightHand),
        BoneRole::RightThumb2 => Some(BoneRole::RightThumb1),
        BoneRole::RightThumb3 => Some(BoneRole::RightThumb2),
        BoneRole::RightIndex2 => Some(BoneRole::RightIndex1),
        BoneRole::RightIndex3 => Some(BoneRole::RightIndex2),
        BoneRole::RightMiddle2 => Some(BoneRole::RightMiddle1),
        BoneRole::RightMiddle3 => Some(BoneRole::RightMiddle2),
        BoneRole::RightRing2 => Some(BoneRole::RightRing1),
        BoneRole::RightRing3 => Some(BoneRole::RightRing2),
        BoneRole::RightPinky2 => Some(BoneRole::RightPinky1),
        BoneRole::RightPinky3 => Some(BoneRole::RightPinky2),
        BoneRole::LeftThigh | BoneRole::RightThigh => Some(BoneRole::Hips),
        BoneRole::LeftShin => Some(BoneRole::LeftThigh),
        BoneRole::LeftFoot => Some(BoneRole::LeftShin),
        BoneRole::LeftToe => Some(BoneRole::LeftFoot),
        BoneRole::RightShin => Some(BoneRole::RightThigh),
        BoneRole::RightFoot => Some(BoneRole::RightShin),
        BoneRole::RightToe => Some(BoneRole::RightFoot),
    }
}

fn sanitize_grip(grip: f32) -> f32 {
    if grip.is_finite() {
        grip.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Anatomical finger drive angles in radians for one phalanx.
///
/// Returns `(bend, opposition)`:
/// - `bend` is a non-negative palm-ward flexion angle (the canonical rotation
///   is `-bend` around `+X`, sweeping the fingertip toward canonical `+Z`);
///   weights are strictly positive, so a joint can never hyperextend.
/// - `opposition` is the signed yaw around the palm normal at the thumb base
///   (zero for every other phalanx), moving the thumb toward the palm centre.
///
/// The retargeting layer maps these two scalar angles onto the active
/// skeleton's rest-pose palm normal and per-finger flexion axis so each finger
/// keeps its own natural fan and roll instead of being aligned to one vector.
pub(crate) fn finger_flexion_angles(role: BoneRole, left_grip: f32, right_grip: f32) -> (f32, f32) {
    if !role.is_finger() {
        return (0.0, 0.0);
    }
    let left = role.is_left_finger();
    let grip = sanitize_grip(if left { left_grip } else { right_grip });
    let curl = FINGER_RELAXED_CURL + (FINGER_GRIP_CURL - FINGER_RELAXED_CURL) * grip;
    let base = if left {
        BoneRole::LeftThumb1 as u8
    } else {
        BoneRole::RightThumb1 as u8
    };
    let offset = usize::from(role as u8 - base);
    let finger = offset / 3;
    let segment = offset % 3;
    let bend = FINGER_WEIGHTS[finger][segment] * curl;
    let opposition = if finger == 0 && segment == 0 {
        let sign = if left { -1.0 } else { 1.0 };
        sign * (THUMB_RELAXED_OPPOSITION + THUMB_GRIP_OPPOSITION * grip)
    } else {
        0.0
    };
    (bend, opposition)
}

/// Canonical local rotation for one finger phalanx derived from hand grip.
///
/// All phalanges flex around canonical `+X` with a negative angle so the
/// fingertip sweeps toward the canonical palm normal (`+Z`); weights are
/// strictly positive, so a joint can never hyperextend backwards. The thumb
/// adds an opposition yaw at its base while keeping the same palm-ward flexion.
fn finger_rotation(role: BoneRole, left_grip: f32, right_grip: f32) -> Quat {
    let (bend, opposition) = finger_flexion_angles(role, left_grip, right_grip);
    let flex = Quat::from_rotation_x(-bend);
    if opposition != 0.0 {
        Quat::from_rotation_z(opposition) * flex
    } else {
        flex
    }
}

/// One frame of animation in canonical humanoid space.
///
/// `rotations` are local joint rotations relative to the canonical rest pose
/// (arms down, torso up, legs down). They are applied hierarchically by the
/// retargeting layer; the stored quaternions are always finite and unit length.
/// Finger rotations are derived from `left_grip` / `right_grip` (`0.0` relaxed
/// slight curl, `1.0` closed grip around a dumbbell).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanonicalPose {
    rotations: [Quat; ROLE_COUNT],
    /// Downward root (hip) translation in metres; `0.0` means no drop.
    pub hip_drop: f32,
    /// Left-hand grip amount in `0.0..=1.0`.
    pub left_grip: f32,
    /// Right-hand grip amount in `0.0..=1.0`.
    pub right_grip: f32,
}

impl Default for CanonicalPose {
    fn default() -> Self {
        Self::rest()
    }
}

impl CanonicalPose {
    /// Identity joint rotations, relaxed hands and no hip drop.
    pub fn rest() -> Self {
        Self {
            rotations: [Quat::IDENTITY; ROLE_COUNT],
            hip_drop: 0.0,
            left_grip: 0.0,
            right_grip: 0.0,
        }
    }

    /// Canonical local rotation for `role`.
    pub fn rotation(&self, role: BoneRole) -> Quat {
        if role.is_finger() {
            finger_rotation(role, self.left_grip, self.right_grip)
        } else {
            self.rotations[role_index(role)]
        }
    }

    /// Overwrites the canonical local rotation for `role`.
    ///
    /// Finger phalanges are driven by the grip parameters instead.
    pub fn set_rotation(&mut self, role: BoneRole, rotation: Quat) {
        if !role.is_finger() {
            self.rotations[role_index(role)] = normalize_or_identity(rotation);
        }
    }

    /// Sets both hand grip amounts, clamping to `0.0..=1.0`.
    pub fn set_grips(&mut self, left: f32, right: f32) {
        self.set_left_grip(left);
        self.set_right_grip(right);
    }

    /// Sets the left hand grip amount, clamping to `0.0..=1.0`.
    pub fn set_left_grip(&mut self, grip: f32) {
        self.left_grip = sanitize_grip(grip);
    }

    /// Sets the right hand grip amount, clamping to `0.0..=1.0`.
    pub fn set_right_grip(&mut self, grip: f32) {
        self.right_grip = sanitize_grip(grip);
    }

    /// Whether every rotation is finite and unit length.
    pub fn is_numerically_valid(&self) -> bool {
        self.hip_drop.is_finite()
            && self.left_grip.is_finite()
            && self.right_grip.is_finite()
            && self
                .rotations
                .iter()
                .all(|rotation| is_valid_rotation(*rotation))
    }
}

/// Whether `rotation` is finite and normalized within a tight tolerance.
pub(crate) fn is_valid_rotation(rotation: Quat) -> bool {
    rotation.is_finite() && (rotation.length_squared() - 1.0).abs() < 1e-4
}

/// Returns a finite unit quaternion, falling back to identity for invalid input.
pub(crate) fn normalize_or_identity(rotation: Quat) -> Quat {
    if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// A source of canonical pose frames for one exercise or clip.
///
/// The animation driver ([`super::rig::AvatarRig`]) only consumes this trait;
/// it never knows whether the frames come from procedural curves or from an
/// offline keyframe clip.
pub trait PoseTrack {
    /// Samples the pose at `elapsed` seconds from the start of the track.
    fn sample(&self, elapsed: f32) -> CanonicalPose;
}

/// Procedural curves for the five V1 exercises.
///
/// This is the extracted form of the original per-role local-angle curves:
/// every curve is now expressed in canonical humanoid space and handed to the
/// retargeting layer, which adapts it to the active skeleton's rest pose.
#[derive(Debug, Clone, Copy)]
pub struct ProceduralPoseTrack {
    exercise: ExerciseId,
    cycle_seconds: f32,
}

impl ProceduralPoseTrack {
    /// Track for `exercise` using that exercise's own demo/tempo cycle.
    pub fn new(exercise: ExerciseId) -> Self {
        Self {
            exercise,
            cycle_seconds: cycle_seconds(exercise),
        }
    }

    /// Track for `exercise` with an explicit repetition length in seconds.
    pub fn with_cycle_seconds(exercise: ExerciseId, cycle_seconds: f32) -> Self {
        Self {
            exercise,
            cycle_seconds: cycle_seconds.max(0.1),
        }
    }

    /// Length of one repetition in seconds.
    #[cfg(test)]
    pub fn cycle_seconds(&self) -> f32 {
        self.cycle_seconds
    }

    /// Samples the canonical pose for a normalized `progress` in `0.0..=1.0`.
    #[cfg(test)]
    pub fn pose_at_progress(&self, progress: f32) -> CanonicalPose {
        pose_at_progress(self.exercise, progress.clamp(0.0, 1.0))
    }
}

impl PoseTrack for ProceduralPoseTrack {
    fn sample(&self, elapsed: f32) -> CanonicalPose {
        let cycle = self.cycle_seconds.max(0.1);
        let phase = (elapsed.max(0.0) % cycle) / cycle;
        let raw = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
        let progress = raw * raw * (3.0 - 2.0 * raw);
        pose_at_progress(self.exercise, progress)
    }
}

/// Converts one sampled `.rmotion` keyframe into canonical humanoid pose.
///
/// The clip stores the 17 core bones plus root `hip_drop`; optional clavicles,
/// fingers and toes keep their identity/relaxed defaults so the existing
/// retargeting pipeline and #87 spring-bone system work without changes.
fn pose_from_motion_keyframe(keyframe: &MotionKeyframe) -> CanonicalPose {
    let mut pose = CanonicalPose::rest();
    pose.hip_drop = if keyframe.hip_drop.is_finite() {
        keyframe.hip_drop
    } else {
        0.0
    };
    for role in CORE_BONES {
        pose.rotations[role_index(role)] = normalize_or_identity(keyframe.rotation(role));
    }
    pose
}

/// Keyframe-clip pose track for local custom exercises (`.rmotion`).
///
/// Sampling is continuous: elapsed time is scaled by the playback rate, wrapped
/// seamlessly around `cycle_seconds`, interpolated with shortest-arc quaternion
/// `slerp`, and optionally mirrored left/right across the sagittal plane. The
/// same [`PoseTrack`] trait drives the 3D detail page, full-screen opening
/// demonstration, live companion window and spring-bone overlays, so no screen
/// or rig needs a separate animation path.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipPoseTrack {
    clip: MotionClip,
    playback_rate: f32,
    mirrored: bool,
}

impl ClipPoseTrack {
    /// Builds a 1x, unmirrored track from a validated clip.
    pub fn new(clip: MotionClip) -> Self {
        Self {
            clip,
            playback_rate: 1.0,
            mirrored: false,
        }
    }

    /// Alias matching the other track constructors.
    pub fn from_clip(clip: MotionClip) -> Self {
        Self::new(clip)
    }

    /// Sets the playback speed (`1.0` normal, `0.75` slow motion, any finite
    /// positive rate works). Invalid or non-positive values fall back to 1x.
    pub fn with_playback_rate(mut self, rate: f32) -> Self {
        self.set_playback_rate(rate);
        self
    }

    /// Chooses left/right mirroring. Mirrored samples map every left role to
    /// its right counterpart with the sagittal reflection applied.
    pub fn with_mirrored(mut self, mirrored: bool) -> Self {
        self.mirrored = mirrored;
        self
    }

    /// Updates the playback speed. Invalid or non-positive values fall back to
    /// 1x so sampling can never freeze or produce NaN.
    pub fn set_playback_rate(&mut self, rate: f32) {
        self.playback_rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
    }

    /// Current playback speed.
    #[allow(
        dead_code,
        reason = "preview controls read playback rate through the ClipPoseTrack API"
    )]
    pub fn playback_rate(&self) -> f32 {
        self.playback_rate
    }

    /// Toggles left/right mirroring at runtime (preview switch).
    #[allow(
        dead_code,
        reason = "preview mirror switch toggles the track before the import UI lands"
    )]
    pub fn set_mirrored(&mut self, mirrored: bool) {
        self.mirrored = mirrored;
    }

    /// Whether left/right mirroring is currently on.
    #[allow(
        dead_code,
        reason = "preview mirror switch reads the current track state"
    )]
    pub fn is_mirrored(&self) -> bool {
        self.mirrored
    }

    /// Length of one loop cycle in seconds.
    pub fn cycle_seconds(&self) -> f32 {
        self.clip.cycle_seconds
    }

    /// The underlying validated clip.
    #[allow(dead_code, reason = "clip accessor for preview and motion tests")]
    pub fn clip(&self) -> &MotionClip {
        &self.clip
    }

    /// Samples the raw (pre-canonical) keyframe at `elapsed` wall-clock
    /// seconds, applying playback speed, looping and mirroring.
    pub fn sample_keyframe(&self, elapsed: f32) -> MotionKeyframe {
        let scaled = if elapsed.is_finite() {
            elapsed * self.playback_rate
        } else {
            0.0
        };
        let keyframe = self.clip.sample(scaled);
        if self.mirrored {
            keyframe.mirrored()
        } else {
            keyframe
        }
    }
}

impl PoseTrack for ClipPoseTrack {
    fn sample(&self, elapsed: f32) -> CanonicalPose {
        pose_from_motion_keyframe(&self.sample_keyframe(elapsed))
    }
}

/// How far the hips drop at the bottom of one repetition, in metres.
///
/// The squat drops 0.36 m. The reverse lunge only drops 0.22 m: the front leg
/// bends less than a full squat, and this value keeps the front ankle at its
/// standing height while the rear leg trails behind. The curl and the press
/// keep the hips at the bind pose.
pub(crate) fn hip_drop(exercise: ExerciseId) -> f32 {
    match exercise {
        ExerciseId::BicepsCurl | ExerciseId::StandingPress | ExerciseId::LateralRaise => 0.0,
        ExerciseId::ReverseLunge => 0.22,
        _ => 0.36,
    }
}

/// Canonical local pitch (around canonical world `+X`) for an upward-pointing
/// torso bone. Positive tilts the top forward (`+Z`), negative leans back.
fn torso_pitch(angle: f32) -> Quat {
    Quat::from_rotation_x(angle)
}

/// Shoulder/clavicle lift requested during overhead/lateral elevation.
///
/// Clamped to [`MAX_SHOULDER_LIFT`] so no pose track can push the clavicle
/// past a safe range.
fn shoulder_lift(progress: f32) -> f32 {
    MAX_SHOULDER_LIFT * progress.clamp(0.0, 1.0)
}

fn set_shoulder_lift(pose: &mut CanonicalPose, lift: f32) {
    let lift = lift.clamp(-MAX_SHOULDER_LIFT, MAX_SHOULDER_LIFT);
    pose.set_rotation(BoneRole::LeftShoulder, Quat::from_rotation_z(lift));
    pose.set_rotation(BoneRole::RightShoulder, Quat::from_rotation_z(-lift));
}

/// Canonical local elevation/abduction rotations for the lateral raise.
///
/// `progress` runs from arms hanging at the sides (`0.0`) to upper arms at
/// shoulder height (`1.0`). In canonical space the arms hang along `-Y`; a
/// positive roll around `+Z` swings the left arm outward along `+X` and a
/// negative roll swings the right arm along `-X`. The shoulders share a small
/// upward rotation during the high phase.
fn lateral_raise_pose(progress: f32) -> CanonicalPose {
    let lift = std::f32::consts::FRAC_PI_2 * progress;
    let mut pose = CanonicalPose::rest();
    pose.set_grips(0.9, 0.9);
    pose.set_rotation(BoneRole::LeftUpperArm, Quat::from_rotation_z(lift));
    pose.set_rotation(BoneRole::RightUpperArm, Quat::from_rotation_z(-lift));
    pose.set_rotation(
        BoneRole::LeftForeArm,
        Quat::from_rotation_z(0.08 * progress),
    );
    pose.set_rotation(
        BoneRole::RightForeArm,
        Quat::from_rotation_z(-0.08 * progress),
    );
    set_shoulder_lift(&mut pose, shoulder_lift(progress));
    pose
}

/// Start upper-arm pitch for the standing press: slightly forward and down
/// from vertical so the folded forearms put the hands right by the shoulders.
const PRESS_START_UPPER_PITCH: f32 = -0.9;
/// Overhead upper-arm pitch: arms straight up.
const PRESS_OVERHEAD_UPPER_PITCH: f32 = -std::f32::consts::PI;

/// Canonical pose for one progress value in `0.0..=1.0`.
pub(crate) fn pose_at_progress(exercise: ExerciseId, progress: f32) -> CanonicalPose {
    let p = progress;
    if exercise == ExerciseId::LateralRaise {
        return lateral_raise_pose(p);
    }

    let mut pose = CanonicalPose::rest();
    pose.hip_drop = hip_drop(exercise) * p;

    match exercise {
        ExerciseId::BicepsCurl => {
            pose.set_grips(1.0, 1.0);
            // Upper arms stay pinned at the torso sides; only the elbows
            // flex, folding the forearms up towards the shoulders.
            let fold = Quat::from_rotation_x(-2.25 * p);
            pose.set_rotation(BoneRole::LeftForeArm, fold);
            pose.set_rotation(BoneRole::RightForeArm, fold);
        }
        ExerciseId::StandingPress => {
            pose.set_grips(1.0, 1.0);
            // At the overhead phase the clavicles elevate slightly so the
            // shoulder line does not stay rigid while the arms pass overhead.
            set_shoulder_lift(&mut pose, shoulder_lift(p));
            // Upper arms sweep from slightly down-forward to overhead while
            // the forearms stay vertical (folded up over the shoulders at
            // progress 0, in line with the upper arms overhead at 1.0).
            let upper = PRESS_START_UPPER_PITCH
                + (PRESS_OVERHEAD_UPPER_PITCH - PRESS_START_UPPER_PITCH) * p;
            let fore = (PRESS_OVERHEAD_UPPER_PITCH - PRESS_START_UPPER_PITCH) * (1.0 - p);
            let upper_rotation = Quat::from_rotation_x(upper);
            let fore_rotation = Quat::from_rotation_x(fore);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper_rotation);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore_rotation);
            }
        }
        ExerciseId::ReverseLunge => {
            pose.set_grips(0.2, 0.2);
            // Upward torso bones: +X pitches forward (+Z); the head
            // counter-rotates back so the gaze stays roughly level.
            pose.set_rotation(BoneRole::Hips, torso_pitch(0.08 * p));
            pose.set_rotation(BoneRole::Spine, torso_pitch(0.06 * p));
            pose.set_rotation(BoneRole::Chest, torso_pitch(0.02 * p));
            pose.set_rotation(BoneRole::Head, torso_pitch(-0.10 * p));
            // Front (left) leg: thigh forward, shin back under the shoulder.
            pose.set_rotation(BoneRole::LeftThigh, Quat::from_rotation_x(-0.90 * p));
            pose.set_rotation(BoneRole::LeftShin, Quat::from_rotation_x(1.00 * p));
            pose.set_rotation(BoneRole::LeftFoot, Quat::from_rotation_x(-0.15 * p));
            // Rear (right) leg: the thigh trails back and the knee folds.
            pose.set_rotation(BoneRole::RightThigh, Quat::from_rotation_x(0.45 * p));
            pose.set_rotation(BoneRole::RightShin, Quat::from_rotation_x(0.34 * p));
            pose.set_rotation(BoneRole::RightFoot, Quat::from_rotation_x(-0.50 * p));
            // The rear heel lifts (absolute foot tilt is +0.29p); the toe
            // counter-bends dorsally (-0.29p) so the forefoot stays level on
            // the floor instead of pointing down.
            pose.set_rotation(BoneRole::RightToe, Quat::from_rotation_x(-0.29 * p));
            // Arms hang at the sides and counter-balance the stride slightly.
            let upper = Quat::from_rotation_x(-0.12 - 0.05 * p);
            let fore = Quat::from_rotation_x(-0.25 * p);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore);
            }
        }
        _ => {
            pose.set_grips(1.0, 1.0);
            // Goblet squat and the default fallback: torso hinges forward and
            // counter-tilts the head; thighs swing forward, knees fold; both
            // arms hold the weight in front of the chest.
            pose.set_rotation(BoneRole::Hips, torso_pitch(0.10 * p));
            pose.set_rotation(BoneRole::Spine, torso_pitch(0.12 * p));
            pose.set_rotation(BoneRole::Chest, torso_pitch(0.04 * p));
            pose.set_rotation(BoneRole::Head, torso_pitch(-0.16 * p));
            for role in [BoneRole::LeftThigh, BoneRole::RightThigh] {
                pose.set_rotation(role, Quat::from_rotation_x(-1.32 * p));
            }
            for role in [BoneRole::LeftShin, BoneRole::RightShin] {
                pose.set_rotation(role, Quat::from_rotation_x(1.83 * p));
            }
            for role in [BoneRole::LeftFoot, BoneRole::RightFoot] {
                pose.set_rotation(role, Quat::from_rotation_x(-0.47 * p));
            }
            let upper = Quat::from_rotation_x(-0.95 - 0.09 * p);
            let fore = Quat::from_rotation_x(-1.52 - 0.08 * p);
            for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
                pose.set_rotation(role, upper);
            }
            for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
                pose.set_rotation(role, fore);
            }
        }
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_pose_is_identity_and_valid() {
        let pose = CanonicalPose::rest();
        assert!(pose.is_numerically_valid());
        assert_eq!(pose.hip_drop, 0.0);
        assert_eq!(pose.left_grip, 0.0);
        assert_eq!(pose.right_grip, 0.0);
        for role in BoneRole::ALL {
            if role.is_finger() {
                // Grip 0.0 is a relaxed slight curl, never NaN and never
                // hyperextended backwards.
                let rotation = pose.rotation(role);
                assert!(is_valid_rotation(rotation));
                let direction = rotation * bevy::prelude::Vec3::NEG_Y;
                assert!(direction.z > 0.0, "{role:?} relaxed finger curls palm-ward");
            } else {
                assert_eq!(pose.rotation(role), Quat::IDENTITY);
            }
        }
    }

    #[test]
    fn role_slots_match_topological_enum_order() {
        for (index, role) in BoneRole::ALL.into_iter().enumerate() {
            assert_eq!(role_index(role), index);
            if let Some(parent) = canonical_parent(role) {
                assert!(
                    role_index(parent) < index,
                    "{role:?} must come after its parent {parent:?}"
                );
            }
        }
    }

    #[test]
    fn every_procedural_pose_is_finite_and_unit_length() {
        for exercise in ExerciseId::ALL {
            for step in 0..=20 {
                let progress = step as f32 / 20.0;
                let pose = pose_at_progress(exercise, progress);
                assert!(
                    pose.is_numerically_valid(),
                    "{exercise:?} at {progress} must stay finite and unit length"
                );
                assert!(pose.hip_drop.is_finite());
            }
        }
    }

    #[test]
    fn procedural_track_cycles_reach_exact_endpoints() {
        for exercise in ExerciseId::ALL {
            let track = ProceduralPoseTrack::new(exercise);
            let cycle = track.cycle_seconds();
            assert!((cycle - cycle_seconds(exercise)).abs() < f32::EPSILON);
            let start = track.sample(0.0);
            let peak = track.sample(cycle * 0.5);
            let end = track.sample(cycle);
            assert_eq!(start, pose_at_progress(exercise, 0.0));
            assert_eq!(end, start);
            assert_eq!(peak, pose_at_progress(exercise, 1.0));
        }
    }

    #[test]
    fn explicit_cycle_overrides_the_demo_cycle() {
        let track = ProceduralPoseTrack::with_cycle_seconds(ExerciseId::BicepsCurl, 2.0);
        assert_eq!(track.cycle_seconds(), 2.0);
        assert_eq!(track.sample(1.0), track.pose_at_progress(1.0));
    }

    #[test]
    fn limb_and_torso_curves_keep_their_baseline_directions() {
        let squat = pose_at_progress(ExerciseId::GobletSquat, 1.0);
        for role in [BoneRole::LeftThigh, BoneRole::RightThigh] {
            assert!(squat.rotation(role).to_scaled_axis().x < 0.0);
        }
        for role in [BoneRole::LeftShin, BoneRole::RightShin] {
            assert!(squat.rotation(role).to_scaled_axis().x > 0.0);
        }
        for role in [BoneRole::Hips, BoneRole::Spine, BoneRole::Chest] {
            assert!(squat.rotation(role).to_scaled_axis().x > 0.0);
        }
        assert!(squat.rotation(BoneRole::Head).to_scaled_axis().x < 0.0);
        assert!((squat.hip_drop - 0.36).abs() < 1e-6);

        let lunge = pose_at_progress(ExerciseId::ReverseLunge, 1.0);
        assert!(lunge.rotation(BoneRole::LeftThigh).to_scaled_axis().x < 0.0);
        assert!(lunge.rotation(BoneRole::LeftShin).to_scaled_axis().x > 0.0);
        assert!(lunge.rotation(BoneRole::RightThigh).to_scaled_axis().x > 0.0);
        assert!(lunge.rotation(BoneRole::RightShin).to_scaled_axis().x > 0.0);
        assert!((lunge.hip_drop - 0.22).abs() < 1e-6);

        assert_eq!(hip_drop(ExerciseId::BicepsCurl), 0.0);
        assert_eq!(hip_drop(ExerciseId::StandingPress), 0.0);
        assert_eq!(hip_drop(ExerciseId::LateralRaise), 0.0);
    }

    #[test]
    fn standing_press_starts_near_the_shoulders_and_ends_overhead() {
        let start = pose_at_progress(ExerciseId::StandingPress, 0.0);
        let peak = pose_at_progress(ExerciseId::StandingPress, 1.0);
        for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
            let start_upper = start.rotation(role);
            let peak_upper = peak.rotation(role);
            // Start: upper arm leans forward but still slightly down.
            let start_axis = start_upper.to_scaled_axis().x;
            assert!(
                (-2.0..-0.5).contains(&start_axis),
                "start upper arm should be slightly forward/down"
            );
            // Peak: upper arm is straight up (-pi around +X from hanging down).
            let peak_axis = peak_upper.to_scaled_axis().x;
            assert!(
                (peak_axis.abs() - std::f32::consts::PI).abs() < 1e-4,
                "peak upper arm should point straight up, got {peak_axis}"
            );
        }
        for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
            // Start: forearms are folded up (absolute orientation straight up).
            let forearm_start = start.rotation(BoneRole::LeftUpperArm) * start.rotation(role);
            assert!((forearm_start.to_scaled_axis().x.abs() - std::f32::consts::PI).abs() < 1e-4);
            // Peak: forearm local bend is straight.
            assert!(peak.rotation(role).to_scaled_axis().x.abs() < 1e-5);
        }
    }

    #[test]
    fn lateral_raise_abducts_to_the_coronal_plane() {
        let start = pose_at_progress(ExerciseId::LateralRaise, 0.0);
        let peak = pose_at_progress(ExerciseId::LateralRaise, 1.0);
        for role in BoneRole::ALL {
            if role.is_finger() {
                continue;
            }
            assert_eq!(start.rotation(role), Quat::IDENTITY);
        }
        let left = peak.rotation(BoneRole::LeftUpperArm).to_scaled_axis().z;
        let right = peak.rotation(BoneRole::RightUpperArm).to_scaled_axis().z;
        assert!((left - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((right + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(peak.rotation(BoneRole::LeftThigh).to_scaled_axis().x.abs() < 1e-6);
    }

    #[test]
    fn curl_keeps_upper_arms_still_and_folds_only_the_forearms() {
        let peak = pose_at_progress(ExerciseId::BicepsCurl, 1.0);
        for role in [BoneRole::LeftUpperArm, BoneRole::RightUpperArm] {
            assert_eq!(peak.rotation(role), Quat::IDENTITY);
        }
        for role in [BoneRole::LeftForeArm, BoneRole::RightForeArm] {
            assert!(peak.rotation(role).to_scaled_axis().x < -2.0);
        }
        for role in [BoneRole::LeftThigh, BoneRole::RightThigh, BoneRole::Hips] {
            assert_eq!(peak.rotation(role), Quat::IDENTITY);
        }
    }

    #[test]
    fn press_and_lateral_raise_lift_shoulders_within_the_safe_limit() {
        for exercise in [ExerciseId::StandingPress, ExerciseId::LateralRaise] {
            let start = pose_at_progress(exercise, 0.0);
            assert_eq!(start.rotation(BoneRole::LeftShoulder), Quat::IDENTITY);
            assert_eq!(start.rotation(BoneRole::RightShoulder), Quat::IDENTITY);
            let mut previous = 0.0_f32;
            for step in 0..=20 {
                let progress = step as f32 / 20.0;
                let pose = pose_at_progress(exercise, progress);
                let left = pose.rotation(BoneRole::LeftShoulder).to_scaled_axis().z;
                let right = pose.rotation(BoneRole::RightShoulder).to_scaled_axis().z;
                assert!(
                    (0.0..=MAX_SHOULDER_LIFT + 1e-5).contains(&left),
                    "{exercise:?} left {left}"
                );
                assert!(
                    (-MAX_SHOULDER_LIFT - 1e-5..=0.0).contains(&right),
                    "{exercise:?} right {right}"
                );
                assert!((left + right).abs() < 1e-5, "{exercise:?} shoulders mirror");
                assert!(left + 1e-5 >= previous);
                previous = left;
            }
            let peak = pose_at_progress(exercise, 1.0);
            let left = peak.rotation(BoneRole::LeftShoulder).to_scaled_axis().z;
            assert!(
                left > MAX_SHOULDER_LIFT * 0.9,
                "{exercise:?} peak shoulder lift {left} should share the load"
            );
            assert!(left <= MAX_SHOULDER_LIFT + 1e-5);
        }
        for exercise in [
            ExerciseId::BicepsCurl,
            ExerciseId::GobletSquat,
            ExerciseId::ReverseLunge,
        ] {
            for step in 0..=20 {
                let pose = pose_at_progress(exercise, step as f32 / 20.0);
                assert_eq!(pose.rotation(BoneRole::LeftShoulder), Quat::IDENTITY);
                assert_eq!(pose.rotation(BoneRole::RightShoulder), Quat::IDENTITY);
            }
        }
        assert_eq!(shoulder_lift(5.0), MAX_SHOULDER_LIFT);
        assert_eq!(shoulder_lift(-1.0), 0.0);
    }

    #[test]
    fn grip_one_curls_all_five_fingers_toward_the_palm_without_reverse_bend_or_nan() {
        let relaxed = CanonicalPose::rest();
        let mut closed = CanonicalPose::rest();
        closed.set_grips(1.0, 1.0);
        assert!(closed.is_numerically_valid());
        let mut count = 0;
        for role in BoneRole::ALL {
            if !role.is_finger() {
                continue;
            }
            count += 1;
            let rotation = closed.rotation(role);
            assert!(is_valid_rotation(rotation), "{role:?} finite unit");
            let direction = rotation * bevy::prelude::Vec3::NEG_Y;
            assert!(
                direction.z > 0.0,
                "{role:?} curls toward palm +Z: {direction}"
            );
            assert!(
                direction.y < 0.0,
                "{role:?} does not flip backwards: {direction}"
            );
            assert!(
                rotation.to_scaled_axis().length() <= 1.65,
                "{role:?} joint angle stays within a plausible bend"
            );
            let relaxed_direction = relaxed.rotation(role) * bevy::prelude::Vec3::NEG_Y;
            assert!(
                direction.z > relaxed_direction.z + 0.1,
                "{role:?} closed grip curls further than relaxed"
            );
            if !matches!(role, BoneRole::LeftThumb1 | BoneRole::RightThumb1) {
                assert!(
                    rotation.to_scaled_axis().x < 0.0,
                    "{role:?} flexes in the palm-ward direction"
                );
            }
        }
        assert_eq!(count, 30);
        // Thumb opposition moves each thumb toward the palm centre, never
        // hyperextending away from the palm.
        let left_thumb = closed.rotation(BoneRole::LeftThumb1) * bevy::prelude::Vec3::NEG_Y;
        let right_thumb = closed.rotation(BoneRole::RightThumb1) * bevy::prelude::Vec3::NEG_Y;
        assert!(left_thumb.x < 0.0 && left_thumb.z > 0.0, "{left_thumb}");
        assert!(right_thumb.x > 0.0 && right_thumb.z > 0.0, "{right_thumb}");

        // Invalid grip input is sanitised rather than producing NaN.
        let mut broken = CanonicalPose::rest();
        broken.left_grip = f32::NAN;
        broken.right_grip = f32::INFINITY;
        assert!(!broken.is_numerically_valid());
        for role in BoneRole::ALL {
            let rotation = broken.rotation(role);
            assert!(rotation.is_finite());
            assert!((rotation.length_squared() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn procedural_actions_pick_sensible_hand_grips() {
        for exercise in [
            ExerciseId::GobletSquat,
            ExerciseId::BicepsCurl,
            ExerciseId::StandingPress,
        ] {
            let pose = pose_at_progress(exercise, 0.5);
            assert!(pose.left_grip >= 0.8, "{exercise:?} holds a weight");
            assert!(pose.right_grip >= 0.8, "{exercise:?} holds a weight");
        }
        let raise = pose_at_progress(ExerciseId::LateralRaise, 0.5);
        assert!(raise.left_grip >= 0.8 && raise.right_grip >= 0.8);
        let lunge = pose_at_progress(ExerciseId::ReverseLunge, 0.5);
        assert!(lunge.left_grip > 0.0 && lunge.left_grip <= 0.4);
        assert!(lunge.right_grip > 0.0 && lunge.right_grip <= 0.4);
    }

    #[test]
    fn reverse_lunge_bends_rear_toe_flat_while_standing_actions_keep_toes_neutral() {
        for exercise in [
            ExerciseId::GobletSquat,
            ExerciseId::BicepsCurl,
            ExerciseId::StandingPress,
            ExerciseId::LateralRaise,
        ] {
            for step in 0..=20 {
                let pose = pose_at_progress(exercise, step as f32 / 20.0);
                assert_eq!(pose.rotation(BoneRole::LeftToe), Quat::IDENTITY);
                assert_eq!(pose.rotation(BoneRole::RightToe), Quat::IDENTITY);
            }
        }
        let rest = pose_at_progress(ExerciseId::ReverseLunge, 0.0);
        assert_eq!(rest.rotation(BoneRole::LeftToe), Quat::IDENTITY);
        assert_eq!(rest.rotation(BoneRole::RightToe), Quat::IDENTITY);
        for step in 1..=20 {
            let progress = step as f32 / 20.0;
            let pose = pose_at_progress(ExerciseId::ReverseLunge, progress);
            assert_eq!(pose.rotation(BoneRole::LeftToe), Quat::IDENTITY);
            let toe_angle = pose.rotation(BoneRole::RightToe).to_scaled_axis().x;
            assert!(toe_angle < 0.0, "rear toe dorsiflexes: {toe_angle}");
        }
        let peak = pose_at_progress(ExerciseId::ReverseLunge, 1.0);
        let thigh = peak.rotation(BoneRole::RightThigh);
        let shin = peak.rotation(BoneRole::RightShin);
        let foot = peak.rotation(BoneRole::RightFoot);
        let toe = peak.rotation(BoneRole::RightToe);
        let foot_only = (thigh * shin * foot).to_scaled_axis().x;
        let with_toe = (thigh * shin * foot * toe).to_scaled_axis().x;
        assert!(
            foot_only > 0.2,
            "rear heel lifts (toe-down tilt {foot_only})"
        );
        assert!(
            with_toe.abs() < 1e-3,
            "rear toe counter-bends back to flat on the floor: {with_toe}"
        );
        assert!(
            toe.to_scaled_axis().x < -0.25,
            "rear toe is visibly folded, not stiff: {}",
            toe.to_scaled_axis().x
        );
    }

    fn test_clip() -> MotionClip {
        use raiden_motion::geometry::core_index;

        let mut left_arm = MotionKeyframe::rest();
        left_arm.rotations[core_index(BoneRole::LeftForeArm)] = Quat::from_rotation_x(0.8);
        left_arm.hip_drop = 0.12;
        let mut right_leg = MotionKeyframe::rest();
        right_leg.rotations[core_index(BoneRole::RightThigh)] = Quat::from_rotation_z(-0.4);
        right_leg.rotations[core_index(BoneRole::RightShin)] = Quat::from_rotation_x(0.9);
        let mut end = MotionKeyframe::rest();
        end.rotations[core_index(BoneRole::LeftForeArm)] = Quat::from_rotation_x(0.2);
        end.hip_drop = 0.04;
        MotionClip::new(
            10.0,
            0.4,
            std::collections::BTreeMap::new(),
            vec![
                MotionKeyframe::rest(),
                left_arm,
                right_leg,
                end,
                MotionKeyframe::rest(),
            ],
        )
        .expect("valid 4-interval clip")
    }

    #[test]
    fn clip_track_interpolates_continuously_with_slerp() {
        use raiden_motion::geometry::{core_index, rotation_angle_between};

        let clip = MotionClip::new(
            10.0,
            0.2,
            std::collections::BTreeMap::new(),
            vec![
                MotionKeyframe::rest(),
                {
                    let mut frame = MotionKeyframe::rest();
                    frame.rotations[core_index(BoneRole::LeftForeArm)] =
                        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                    frame
                },
                MotionKeyframe::rest(),
            ],
        )
        .expect("valid clip");
        let track = ClipPoseTrack::from_clip(clip);
        let start = track.sample(0.0);
        let mid = track.sample(0.05);
        let peak = track.sample(0.1);
        assert_eq!(start.rotation(BoneRole::LeftForeArm), Quat::IDENTITY);
        assert!(
            (rotation_angle_between(
                peak.rotation(BoneRole::LeftForeArm),
                Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
            )) < 1e-4
        );
        let quarter = rotation_angle_between(mid.rotation(BoneRole::LeftForeArm), Quat::IDENTITY);
        assert!(
            (quarter - std::f32::consts::FRAC_PI_4).abs() < 1e-3,
            "halfway slerp must be 45 degrees, got {quarter}"
        );
        assert!(mid.is_numerically_valid());
        // Second half returns continuously to identity.
        let later = track.sample(0.15);
        let late_angle =
            rotation_angle_between(later.rotation(BoneRole::LeftForeArm), Quat::IDENTITY);
        assert!((late_angle - std::f32::consts::FRAC_PI_4).abs() < 1e-3);
    }

    #[test]
    fn clip_track_loops_seamlessly_and_wraps_negative_time() {
        fn assert_close(left: CanonicalPose, right: CanonicalPose) {
            assert!((left.hip_drop - right.hip_drop).abs() < 1e-5);
            for role in CORE_BONES {
                let a = left.rotation(role);
                let b = right.rotation(role);
                assert!(
                    a.dot(b).abs() > 0.99999,
                    "role {role:?} differs across the loop: {a:?} vs {b:?}"
                );
            }
        }

        let track = ClipPoseTrack::from_clip(test_clip());
        let cycle = track.cycle_seconds();
        assert!((cycle - 0.4).abs() < 1e-5);
        let start = track.sample(0.0);
        let end = track.sample(cycle);
        assert_close(start, end);
        for phase in [0.03_f32, 0.11, 0.25] {
            let base = track.sample(phase);
            assert_close(base, track.sample(phase + cycle));
            assert_close(base, track.sample(phase + cycle * 4.0));
            assert_close(base, track.sample(phase - cycle));
        }
        assert_close(track.sample(cycle - 0.02), track.sample(-0.02));
        assert!(track.sample(f32::NAN).is_numerically_valid());
        assert!(track.sample(f32::INFINITY).is_numerically_valid());
    }

    #[test]
    fn clip_track_supports_slow_motion_and_arbitrary_playback_rates() {
        let clip = test_clip();
        let base = ClipPoseTrack::from_clip(clip.clone());
        let slow = ClipPoseTrack::from_clip(clip.clone()).with_playback_rate(0.75);
        assert!((slow.playback_rate() - 0.75).abs() < f32::EPSILON);
        for elapsed in [0.02_f32, 0.1, 0.27] {
            assert_eq!(slow.sample(elapsed), base.sample(elapsed * 0.75));
        }
        let fast = ClipPoseTrack::from_clip(clip.clone()).with_playback_rate(2.0);
        assert_eq!(fast.sample(0.05), base.sample(0.1));
        let mut track = ClipPoseTrack::from_clip(clip);
        track.set_playback_rate(-1.0);
        assert_eq!(track.playback_rate(), 1.0);
        track.set_playback_rate(f32::NAN);
        assert_eq!(track.playback_rate(), 1.0);
        track.set_playback_rate(1.25);
        assert_eq!(track.playback_rate(), 1.25);
    }

    #[test]
    fn clip_track_mirroring_maps_every_left_role_to_its_right_counterpart() {
        use raiden_motion::geometry::{mirror_role, mirror_rotation};

        let clip = test_clip();
        let base = ClipPoseTrack::from_clip(clip.clone());
        let mirrored = ClipPoseTrack::from_clip(clip.clone()).with_mirrored(true);
        for elapsed in [0.0_f32, 0.05, 0.12, 0.21, 0.37] {
            let normal = base.sample(elapsed);
            let reflected = mirrored.sample(elapsed);
            assert!(reflected.is_numerically_valid());
            for role in CORE_BONES {
                let source = mirror_role(role);
                let expected = mirror_rotation(normal.rotation(source));
                let actual = reflected.rotation(role);
                let dot = expected.dot(actual).abs();
                assert!(
                    dot > 0.9999,
                    "at {elapsed}s role {role:?} expected mirror of {source:?}, dot={dot}"
                );
            }
            assert_eq!(reflected.hip_drop, normal.hip_drop);
            assert_eq!(reflected.rotation(BoneRole::LeftShoulder), Quat::IDENTITY);
            assert_eq!(reflected.rotation(BoneRole::RightToe), Quat::IDENTITY);
        }
        // Runtime toggle matches a freshly mirrored track.
        let mut toggled = ClipPoseTrack::from_clip(clip);
        toggled.set_mirrored(true);
        assert!(toggled.is_mirrored());
        assert_eq!(toggled.sample(0.12), mirrored.sample(0.12));
        toggled.set_mirrored(false);
        assert_eq!(toggled.sample(0.12), base.sample(0.12));
    }

    #[test]
    fn clip_track_keeps_core_rotations_and_root_drop_from_keyframes() {
        let clip = test_clip();
        let track = ClipPoseTrack::from_clip(clip.clone());
        let sampled = track.sample(0.1);
        let keyframe = clip.sample(0.1);
        assert!(sampled.is_numerically_valid());
        assert!((sampled.hip_drop - keyframe.hip_drop).abs() < 1e-6);
        for role in CORE_BONES {
            let expected = keyframe.rotation(role);
            let actual = sampled.rotation(role);
            assert!(expected.dot(actual).abs() > 0.9999, "{role:?}");
        }
        assert_eq!(sampled.left_grip, 0.0);
        assert_eq!(sampled.right_grip, 0.0);
        assert_eq!(sampled.rotation(BoneRole::LeftShoulder), Quat::IDENTITY);
    }
}
