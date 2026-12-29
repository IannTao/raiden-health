//! L1/L2 acceptance tests for the canonical humanoid retargeting layer.
//!
//! These tests run headlessly: they spawn synthetic skeletons into a raw Bevy
//! `World`, bind [`AvatarRig`] through the same query the app uses, sample the
//! real [`ProceduralPoseTrack`] driver path and assert world-space joint
//! positions and bone directions.

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use raiden_avatar::{BoneRole, SkeletonProfile};
use raiden_exercise::ExerciseId;
use raiden_motion::clip::{MotionClip, MotionKeyframe};

use crate::avatar::pose::{
    CanonicalPose, ClipPoseTrack, PoseTrack, ProceduralPoseTrack, canonical_parent,
};
use crate::avatar::rig::AvatarRig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkeletonStyle {
    VerticalDown,
    TPose,
    MmdAPose,
    RigifyParallel,
}

const STYLES: [SkeletonStyle; 4] = [
    SkeletonStyle::VerticalDown,
    SkeletonStyle::TPose,
    SkeletonStyle::MmdAPose,
    SkeletonStyle::RigifyParallel,
];

type RoleNames = BTreeMap<BoneRole, &'static str>;

fn role_names(style: SkeletonStyle) -> RoleNames {
    let entries: Vec<(BoneRole, &'static str)> = match style {
        SkeletonStyle::VerticalDown => vec![
            (BoneRole::Hips, "Hips"),
            (BoneRole::Spine, "Spine"),
            (BoneRole::Chest, "Chest"),
            (BoneRole::Neck, "Neck"),
            (BoneRole::Head, "Head"),
            (BoneRole::LeftUpperArm, "LeftArm"),
            (BoneRole::LeftForeArm, "LeftForeArm"),
            (BoneRole::LeftHand, "LeftHand"),
            (BoneRole::RightUpperArm, "RightArm"),
            (BoneRole::RightForeArm, "RightForeArm"),
            (BoneRole::RightHand, "RightHand"),
            (BoneRole::LeftThigh, "LeftUpLeg"),
            (BoneRole::LeftShin, "LeftLeg"),
            (BoneRole::LeftFoot, "LeftFoot"),
            (BoneRole::RightThigh, "RightUpLeg"),
            (BoneRole::RightShin, "RightLeg"),
            (BoneRole::RightFoot, "RightFoot"),
        ],
        SkeletonStyle::TPose => vec![
            (BoneRole::Hips, "mixamorig:Hips"),
            (BoneRole::Spine, "mixamorig:Spine"),
            (BoneRole::Chest, "mixamorig:Spine2"),
            (BoneRole::Neck, "mixamorig:Neck"),
            (BoneRole::Head, "mixamorig:Head"),
            (BoneRole::LeftUpperArm, "mixamorig:LeftArm"),
            (BoneRole::LeftForeArm, "mixamorig:LeftForeArm"),
            (BoneRole::LeftHand, "mixamorig:LeftHand"),
            (BoneRole::RightUpperArm, "mixamorig:RightArm"),
            (BoneRole::RightForeArm, "mixamorig:RightForeArm"),
            (BoneRole::RightHand, "mixamorig:RightHand"),
            (BoneRole::LeftThigh, "mixamorig:LeftUpLeg"),
            (BoneRole::LeftShin, "mixamorig:LeftLeg"),
            (BoneRole::LeftFoot, "mixamorig:LeftFoot"),
            (BoneRole::RightThigh, "mixamorig:RightUpLeg"),
            (BoneRole::RightShin, "mixamorig:RightLeg"),
            (BoneRole::RightFoot, "mixamorig:RightFoot"),
        ],
        SkeletonStyle::MmdAPose => vec![
            (BoneRole::Hips, "腰"),
            (BoneRole::Spine, "上半身"),
            (BoneRole::Chest, "上半身2"),
            (BoneRole::Neck, "首"),
            (BoneRole::Head, "頭"),
            (BoneRole::LeftUpperArm, "腕.L"),
            (BoneRole::LeftForeArm, "ひじ.L"),
            (BoneRole::LeftHand, "手首.L"),
            (BoneRole::RightUpperArm, "腕.R"),
            (BoneRole::RightForeArm, "ひじ.R"),
            (BoneRole::RightHand, "手首.R"),
            (BoneRole::LeftThigh, "足D.L"),
            (BoneRole::LeftShin, "ひざD.L"),
            (BoneRole::LeftFoot, "足首D.L"),
            (BoneRole::RightThigh, "足D.R"),
            (BoneRole::RightShin, "ひざD.R"),
            (BoneRole::RightFoot, "足首D.R"),
        ],
        SkeletonStyle::RigifyParallel => vec![
            (BoneRole::Hips, "DEF-spine"),
            (BoneRole::Spine, "DEF-spine.001"),
            (BoneRole::Chest, "DEF-spine.003"),
            (BoneRole::Neck, "DEF-spine.004"),
            (BoneRole::Head, "DEF-spine.005"),
            (BoneRole::LeftUpperArm, "DEF-upper_arm.L"),
            (BoneRole::LeftForeArm, "DEF-forearm.L"),
            (BoneRole::LeftHand, "DEF-hand.L"),
            (BoneRole::RightUpperArm, "DEF-upper_arm.R"),
            (BoneRole::RightForeArm, "DEF-forearm.R"),
            (BoneRole::RightHand, "DEF-hand.R"),
            (BoneRole::LeftThigh, "DEF-thigh.L"),
            (BoneRole::LeftShin, "DEF-shin.L"),
            (BoneRole::LeftFoot, "DEF-foot.L"),
            (BoneRole::RightThigh, "DEF-thigh.R"),
            (BoneRole::RightShin, "DEF-shin.R"),
            (BoneRole::RightFoot, "DEF-foot.R"),
        ],
    };
    entries.into_iter().collect()
}

fn spawn_node(
    world: &mut World,
    parent: Entity,
    name: &'static str,
    translation: Vec3,
    rotation: Quat,
) -> Entity {
    world
        .spawn((
            Name::new(name),
            Transform {
                translation,
                rotation: rotation.normalize(),
                scale: Vec3::ONE,
            },
            ChildOf(parent),
        ))
        .id()
}

fn arm_rotation(
    style: SkeletonStyle,
    left: bool,
    twist_upper: f32,
    twist_fore: f32,
    twist_hand: f32,
) -> (Quat, Quat, Quat) {
    let angle = match style {
        SkeletonStyle::VerticalDown => 0.0,
        SkeletonStyle::TPose => FRAC_PI_2,
        SkeletonStyle::MmdAPose => FRAC_PI_4,
        SkeletonStyle::RigifyParallel => FRAC_PI_4,
    };
    let sign = if left { 1.0 } else { -1.0 };
    if style == SkeletonStyle::VerticalDown {
        return (Quat::IDENTITY, Quat::IDENTITY, Quat::IDENTITY);
    }
    (
        Quat::from_rotation_z(sign * angle) * Quat::from_rotation_y(twist_upper),
        Quat::from_rotation_y(twist_fore),
        Quat::from_rotation_y(twist_hand),
    )
}

/// Offsets of a synthetic human-sized skeleton, matching the proportions of
/// the built-in placeholder so the geometric expectations line up across all
/// four rest-pose styles.
struct Fixture {
    world: World,
    roles: BTreeMap<BoneRole, Entity>,
    rig: AvatarRig,
}

impl Fixture {
    fn new(style: SkeletonStyle) -> Self {
        let names = role_names(style);
        let mut skeleton = SkeletonProfile::default();
        for (role, name) in &names {
            skeleton.insert(*role, *name);
        }
        let mut roles = BTreeMap::new();
        let mut world = World::new();
        let root = world
            .spawn((Name::new("Armature"), Transform::default()))
            .id();

        let parallel = style == SkeletonStyle::RigifyParallel;
        let (torso_parent, limb_branch, org_spine) = if parallel {
            let torso_branch =
                spawn_node(&mut world, root, "torso_branch", Vec3::ZERO, Quat::IDENTITY);
            let limb_branch =
                spawn_node(&mut world, root, "limb_branch", Vec3::ZERO, Quat::IDENTITY);
            let org_spine = spawn_node(
                &mut world,
                limb_branch,
                "ORG-spine.003",
                Vec3::new(0.0, 1.45, 0.0),
                Quat::IDENTITY,
            );
            (torso_branch, Some(limb_branch), Some(org_spine))
        } else {
            (root, None, None)
        };

        // Torso chain. T/Pose and MMD fixtures carry a non-identity bone roll
        // on the spine and an opposite roll on the chest so chest world space
        // stays aligned while local frames are deliberately arbitrary.
        let twisted = style != SkeletonStyle::VerticalDown;
        let hips = spawn_node(
            &mut world,
            torso_parent,
            names[&BoneRole::Hips],
            Vec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
        );
        let spine = spawn_node(
            &mut world,
            hips,
            names[&BoneRole::Spine],
            Vec3::new(0.0, 0.11, 0.0),
            if twisted {
                Quat::from_rotation_y(0.3)
            } else {
                Quat::IDENTITY
            },
        );
        let chest = spawn_node(
            &mut world,
            spine,
            names[&BoneRole::Chest],
            Vec3::new(0.0, 0.34, 0.0),
            if twisted {
                Quat::from_rotation_y(-0.3)
            } else {
                Quat::IDENTITY
            },
        );
        let neck = spawn_node(
            &mut world,
            chest,
            names[&BoneRole::Neck],
            Vec3::new(0.0, 0.23, 0.0),
            Quat::IDENTITY,
        );
        let head = spawn_node(
            &mut world,
            neck,
            names[&BoneRole::Head],
            Vec3::new(0.0, 0.08, 0.0),
            if twisted {
                Quat::from_rotation_y(0.45)
            } else {
                Quat::IDENTITY
            },
        );
        roles.insert(BoneRole::Hips, hips);
        roles.insert(BoneRole::Spine, spine);
        roles.insert(BoneRole::Chest, chest);
        roles.insert(BoneRole::Neck, neck);
        roles.insert(BoneRole::Head, head);

        // Standard humanoids parent the limbs to Hips/Chest; the Rigify
        // parallel fixture keeps them on a separate branch that is not a
        // descendant of any torso deform bone.
        let limb_parent = limb_branch.unwrap_or(hips);
        let arm_parent = org_spine.unwrap_or(chest);

        for (left, x_sign) in [(true, 1.0), (false, -1.0)] {
            let (upper_name, fore_name, hand_name, upper_role, fore_role, hand_role) = if left {
                (
                    names[&BoneRole::LeftUpperArm],
                    names[&BoneRole::LeftForeArm],
                    names[&BoneRole::LeftHand],
                    BoneRole::LeftUpperArm,
                    BoneRole::LeftForeArm,
                    BoneRole::LeftHand,
                )
            } else {
                (
                    names[&BoneRole::RightUpperArm],
                    names[&BoneRole::RightForeArm],
                    names[&BoneRole::RightHand],
                    BoneRole::RightUpperArm,
                    BoneRole::RightForeArm,
                    BoneRole::RightHand,
                )
            };
            let (upper_rotation, fore_rotation, hand_rotation) = arm_rotation(
                style,
                left,
                if left { 1.1 } else { -2.1 },
                if left { -0.8 } else { 1.7 },
                if left { 0.5 } else { -0.6 },
            );
            let upper = spawn_node(
                &mut world,
                arm_parent,
                upper_name,
                Vec3::new(x_sign * 0.22, 0.17, 0.0),
                upper_rotation,
            );
            let fore = spawn_node(
                &mut world,
                upper,
                fore_name,
                Vec3::new(0.0, -0.28, 0.0),
                fore_rotation,
            );
            let hand = spawn_node(
                &mut world,
                fore,
                hand_name,
                Vec3::new(0.0, -0.26, 0.0),
                hand_rotation,
            );
            roles.insert(upper_role, upper);
            roles.insert(fore_role, fore);
            roles.insert(hand_role, hand);
        }

        for (left, x_sign) in [(true, 1.0), (false, -1.0)] {
            let (thigh_name, shin_name, foot_name, thigh_role, shin_role, foot_role) = if left {
                (
                    names[&BoneRole::LeftThigh],
                    names[&BoneRole::LeftShin],
                    names[&BoneRole::LeftFoot],
                    BoneRole::LeftThigh,
                    BoneRole::LeftShin,
                    BoneRole::LeftFoot,
                )
            } else {
                (
                    names[&BoneRole::RightThigh],
                    names[&BoneRole::RightShin],
                    names[&BoneRole::RightFoot],
                    BoneRole::RightThigh,
                    BoneRole::RightShin,
                    BoneRole::RightFoot,
                )
            };
            let thigh_translation = if parallel {
                Vec3::new(x_sign * 0.11, 0.94, 0.0)
            } else {
                Vec3::new(x_sign * 0.11, -0.06, 0.0)
            };
            let thigh = spawn_node(
                &mut world,
                limb_parent,
                thigh_name,
                thigh_translation,
                Quat::IDENTITY,
            );
            let shin = spawn_node(
                &mut world,
                thigh,
                shin_name,
                Vec3::new(0.0, -0.42, 0.0),
                Quat::IDENTITY,
            );
            let foot = spawn_node(
                &mut world,
                shin,
                foot_name,
                Vec3::new(0.0, -0.40, 0.0),
                Quat::IDENTITY,
            );
            roles.insert(thigh_role, thigh);
            roles.insert(shin_role, shin);
            roles.insert(foot_role, foot);
        }

        let mut rig = AvatarRig::default();
        {
            let mut bind_state = SystemState::<
                Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
            >::new(&mut world);
            let query = bind_state.get(&world).expect("bind query");
            let bound = rig.bind(&skeleton, &[], &query);
            assert_eq!(bound, 17, "{style:?} must bind all 17 core roles");
            assert!(rig.is_complete(), "{style:?} rig must be complete");
        }
        Self { world, roles, rig }
    }

    fn poses(&mut self, exercise: ExerciseId, phase: f32) -> Poses {
        let track = ProceduralPoseTrack::new(exercise);
        let elapsed = track.cycle_seconds() * phase;
        {
            let mut transforms_state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
            let mut transforms = transforms_state.get_mut(&mut self.world).expect("query");
            self.rig
                .animate_track(&track, elapsed, 1.0 / 60.0, true, &mut transforms);
        }
        read_world_poses(&mut self.world, &self.roles)
    }

    fn local_rotations(&mut self) -> Vec<Quat> {
        let mut state = SystemState::<Query<(Entity, &Transform)>>::new(&mut self.world);
        let mut rotations = Vec::new();
        {
            let query = state.get(&self.world).expect("query");
            for (_, transform) in query.iter() {
                rotations.push(transform.rotation);
            }
        }
        rotations
    }
}

struct Poses(BTreeMap<BoneRole, (Vec3, Quat)>);

fn read_world_poses(world: &mut World, roles: &BTreeMap<BoneRole, Entity>) -> Poses {
    let mut state = SystemState::<Query<(Entity, &Transform, Option<&ChildOf>)>>::new(world);
    let locals: HashMap<Entity, (Vec3, Quat, Option<Entity>)> = {
        let query = state.get(world).expect("world query");
        query
            .iter()
            .map(|(entity, transform, parent)| {
                (
                    entity,
                    (
                        transform.translation,
                        transform.rotation,
                        parent.map(|parent| parent.parent()),
                    ),
                )
            })
            .collect()
    };
    let mut cache = HashMap::new();
    Poses(
        roles
            .iter()
            .map(|(&role, &entity)| (role, world_of(entity, &locals, &mut cache)))
            .collect(),
    )
}

fn world_of(
    entity: Entity,
    locals: &HashMap<Entity, (Vec3, Quat, Option<Entity>)>,
    cache: &mut HashMap<Entity, (Vec3, Quat)>,
) -> (Vec3, Quat) {
    if let Some(&cached) = cache.get(&entity) {
        return cached;
    }
    let Some(&(translation, rotation, parent)) = locals.get(&entity) else {
        return (Vec3::ZERO, Quat::IDENTITY);
    };
    let (parent_pos, parent_rot) = match parent {
        Some(parent) => world_of(parent, locals, cache),
        None => (Vec3::ZERO, Quat::IDENTITY),
    };
    let pos = parent_pos + parent_rot * translation;
    let rot = (parent_rot * rotation).normalize();
    cache.insert(entity, (pos, rot));
    (pos, rot)
}

impl Poses {
    fn point(&self, role: BoneRole) -> Vec3 {
        self.0[&role].0
    }

    fn direction(&self, from: BoneRole, to: BoneRole) -> Vec3 {
        (self.point(to) - self.point(from)).normalize()
    }

    fn wrist(&self, left: bool) -> Vec3 {
        self.point(if left {
            BoneRole::LeftHand
        } else {
            BoneRole::RightHand
        })
    }

    fn elbow(&self, left: bool) -> Vec3 {
        self.point(if left {
            BoneRole::LeftForeArm
        } else {
            BoneRole::RightForeArm
        })
    }

    fn shoulder(&self, left: bool) -> Vec3 {
        self.point(if left {
            BoneRole::LeftUpperArm
        } else {
            BoneRole::RightUpperArm
        })
    }

    fn upper_direction(&self, left: bool) -> Vec3 {
        if left {
            self.direction(BoneRole::LeftUpperArm, BoneRole::LeftForeArm)
        } else {
            self.direction(BoneRole::RightUpperArm, BoneRole::RightForeArm)
        }
    }

    fn fore_direction(&self, left: bool) -> Vec3 {
        if left {
            self.direction(BoneRole::LeftForeArm, BoneRole::LeftHand)
        } else {
            self.direction(BoneRole::RightForeArm, BoneRole::RightHand)
        }
    }
}

#[test]
fn all_rest_pose_styles_start_arms_hanging_at_the_sides() {
    for style in STYLES {
        for exercise in [ExerciseId::BicepsCurl, ExerciseId::LateralRaise] {
            let mut fixture = Fixture::new(style);
            let poses = fixture.poses(exercise, 0.0);
            for left in [true, false] {
                let upper = poses.upper_direction(left);
                let fore = poses.fore_direction(left);
                assert!(
                    upper.dot(Vec3::NEG_Y) > 0.999,
                    "{style:?} {exercise:?} rest upper arm hangs down: {upper}"
                );
                assert!(
                    fore.dot(Vec3::NEG_Y) > 0.999,
                    "{style:?} {exercise:?} rest forearm hangs down: {fore}"
                );
                let shoulder = poses.shoulder(left);
                let wrist = poses.wrist(left);
                assert!(
                    (wrist.x - shoulder.x).abs() < 0.02,
                    "{style:?} {exercise:?} wrist stays by the body side: {wrist} vs {shoulder}"
                );
                assert!(
                    wrist.y < shoulder.y - 0.45,
                    "{style:?} {exercise:?} wrist hangs below the shoulder"
                );
            }
        }
    }
}

#[test]
fn goblet_squat_keeps_both_hands_in_front_of_the_chest() {
    for style in STYLES {
        let mut fixture = Fixture::new(style);
        for phase in [0.0, 0.125, 0.25, 0.375, 0.5] {
            let poses = fixture.poses(ExerciseId::GobletSquat, phase);
            let chest = poses.point(BoneRole::Chest);
            let hips = poses.point(BoneRole::Hips);
            let head = poses.point(BoneRole::Head);
            for left in [true, false] {
                let wrist = poses.wrist(left);
                let shoulder = poses.shoulder(left);
                let upper = poses.upper_direction(left);
                let fore = poses.fore_direction(left);
                assert!(
                    wrist.z > chest.z + 0.20,
                    "{style:?} squat phase {phase}: hand must be in front of chest: wrist {wrist}, chest {chest}"
                );
                assert!(
                    wrist.y > hips.y,
                    "{style:?} squat phase {phase}: hand above hips: wrist {wrist}, hips {hips}"
                );
                assert!(
                    wrist.y < head.y,
                    "{style:?} squat phase {phase}: hand below chin/head: wrist {wrist}, head {head}"
                );
                assert!(
                    wrist.z < shoulder.z + 0.6,
                    "{style:?} squat phase {phase}: hand not thrown far in front"
                );
                assert!(
                    upper.z > 0.2 && fore.z > 0.2,
                    "{style:?} squat phase {phase}: arms fold forward, not behind the back: upper {upper}, fore {fore}"
                );
                assert!(
                    (wrist.x.abs() - shoulder.x.abs()).abs() < 0.02,
                    "{style:?} squat phase {phase}: hands stay in the chest plane, not crossing"
                );
            }
        }
    }
}

#[test]
fn biceps_curl_lifts_the_forearm_without_moving_the_elbow_or_reversing_it() {
    for style in STYLES {
        let mut fixture = Fixture::new(style);
        let rest = fixture.poses(ExerciseId::BicepsCurl, 0.0);
        let peak = fixture.poses(ExerciseId::BicepsCurl, 0.5);
        for left in [true, false] {
            let rest_wrist = rest.wrist(left);
            let peak_wrist = peak.wrist(left);
            let rest_elbow = rest.elbow(left);
            let peak_elbow = peak.elbow(left);
            let shoulder = peak.shoulder(left);
            assert!(
                (peak_elbow - rest_elbow).length() < 0.05,
                "{style:?} curl elbow must stay pinned: moved {}",
                (peak_elbow - rest_elbow).length()
            );
            assert!(
                peak_wrist.y > rest_wrist.y + 0.25,
                "{style:?} curl wrist rises clearly: {} -> {}",
                rest_wrist.y,
                peak_wrist.y
            );
            assert!(
                peak_wrist.y > shoulder.y - 0.25,
                "{style:?} curl wrist approaches shoulder height: wrist {}, shoulder {}",
                peak_wrist.y,
                shoulder.y
            );
            assert!(
                (peak_wrist.x - peak_elbow.x).abs() < 0.02,
                "{style:?} curl folds in the sagittal plane"
            );
            let upper = peak.upper_direction(left);
            let fore = peak.fore_direction(left);
            assert!(
                upper.dot(Vec3::NEG_Y) > 0.999,
                "{style:?} curl upper arm stays at the side: {upper}"
            );
            assert!(
                fore.y > 0.4 && fore.z > 0.5,
                "{style:?} curl forearm folds up and forward (no reverse elbow): {fore}"
            );
        }
    }
}

#[test]
fn standing_press_starts_near_the_shoulders_and_finishes_overhead() {
    for style in STYLES {
        let mut fixture = Fixture::new(style);
        let start = fixture.poses(ExerciseId::StandingPress, 0.0);
        let peak = fixture.poses(ExerciseId::StandingPress, 0.5);
        for left in [true, false] {
            let shoulder = start.shoulder(left);
            let start_wrist = start.wrist(left);
            let start_distance = (start_wrist - shoulder).length();
            assert!(
                start_distance < 0.35,
                "{style:?} press start hands near shoulders: distance {start_distance}"
            );
            assert!(
                (start_wrist.y - shoulder.y).abs() < 0.20,
                "{style:?} press start wrist at shoulder height: wrist {}, shoulder {}",
                start_wrist.y,
                shoulder.y
            );
            let head = peak.point(BoneRole::Head);
            let peak_wrist = peak.wrist(left);
            assert!(
                peak_wrist.y > head.y + 0.05,
                "{style:?} press peak wrist above head: wrist {}, head {}",
                peak_wrist.y,
                head.y
            );
            let upper = peak.upper_direction(left);
            let fore = peak.fore_direction(left);
            assert!(
                upper.y > 0.98 && fore.y > 0.98,
                "{style:?} press peak arms vertical overhead: upper {upper}, fore {fore}"
            );
            assert!(
                (peak_wrist.x - shoulder.x).abs() < 0.02,
                "{style:?} press stays in the shoulder plane"
            );
        }
    }
}

#[test]
fn lateral_raise_abducts_to_shoulder_height_in_the_coronal_plane() {
    for style in STYLES {
        let mut fixture = Fixture::new(style);
        let rest = fixture.poses(ExerciseId::LateralRaise, 0.0);
        let peak = fixture.poses(ExerciseId::LateralRaise, 0.5);
        for left in [true, false] {
            let rest_wrist = rest.wrist(left);
            let peak_wrist = peak.wrist(left);
            let shoulder = peak.shoulder(left);
            let sign = if left { 1.0 } else { -1.0 };
            assert!(
                sign * (peak_wrist.x - rest_wrist.x) > 0.4,
                "{style:?} lateral raise swings the wrist outward: {} -> {}",
                rest_wrist.x,
                peak_wrist.x
            );
            assert!(
                (peak_wrist.y - shoulder.y).abs() < 0.15,
                "{style:?} lateral raise wrist approaches shoulder height: wrist {}, shoulder {}",
                peak_wrist.y,
                shoulder.y
            );
            assert!(
                (peak_wrist.z - shoulder.z).abs() < 0.15,
                "{style:?} lateral raise stays in the coronal plane: wrist {}, shoulder {}",
                peak_wrist.z,
                shoulder.z
            );
            let upper = peak.upper_direction(left);
            assert!(
                upper.x * sign > 0.98,
                "{style:?} lateral raise upper arm points sideways: {upper}"
            );
        }
    }
}

#[test]
fn reverse_lunge_keeps_the_lower_body_baseline_and_light_arm_balance() {
    for style in STYLES {
        let mut fixture = Fixture::new(style);
        let rest = fixture.poses(ExerciseId::ReverseLunge, 0.0);
        let peak = fixture.poses(ExerciseId::ReverseLunge, 0.5);

        // Leg baseline: left leg strides forward, right leg trails behind, both
        // feet stay near the standing floor height.
        let left_foot_rest = rest.point(BoneRole::LeftFoot);
        let right_foot_rest = rest.point(BoneRole::RightFoot);
        let left_foot = peak.point(BoneRole::LeftFoot);
        let right_foot = peak.point(BoneRole::RightFoot);
        assert!(
            left_foot.z > right_foot.z + 0.45,
            "{style:?} lunge strides front/back: left {:?}, right {:?}",
            left_foot,
            right_foot
        );
        assert!(
            left_foot.z > left_foot_rest.z + 0.20,
            "{style:?} lunge front foot moves forward"
        );
        assert!(
            right_foot.z < right_foot_rest.z - 0.15,
            "{style:?} lunge rear foot trails back"
        );
        assert!(
            (left_foot.y - left_foot_rest.y).abs() < 0.10,
            "{style:?} lunge front foot stays near the floor: {} -> {}",
            left_foot_rest.y,
            left_foot.y
        );
        assert!(
            (right_foot.y - right_foot_rest.y).abs() < 0.05,
            "{style:?} lunge rear foot stays near the floor: {} -> {}",
            right_foot_rest.y,
            right_foot.y
        );
        // Torso baseline: slight forward hinge, head counter-tilts.
        let chest = peak.point(BoneRole::Chest);
        let spine = peak.point(BoneRole::Spine);
        let hips = peak.point(BoneRole::Hips);
        assert!(
            chest.z > spine.z && spine.z > hips.z,
            "{style:?} lunge torso hinges forward: hips {hips:?}, spine {spine:?}, chest {chest:?}"
        );
        assert!(
            peak.point(BoneRole::Head).z > spine.z,
            "{style:?} lunge head counter-tilts back above the chest"
        );

        // Arms hang at the sides with a small forward balance swing.
        for left in [true, false] {
            let rest_hand = rest.wrist(left);
            let peak_hand = peak.wrist(left);
            let shoulder = peak.shoulder(left);
            assert!(
                peak.upper_direction(left).dot(Vec3::NEG_Y) > 0.95,
                "{style:?} lunge arm stays mostly down"
            );
            assert!(
                peak_hand.y < shoulder.y - 0.4,
                "{style:?} lunge hand hangs down: hand {peak_hand:?}, shoulder {shoulder:?}"
            );
            assert!(
                peak_hand.z >= rest_hand.z - 1e-4,
                "{style:?} lunge hand sweeps forward, not behind: {} -> {}",
                rest_hand.z,
                peak_hand.z
            );
            assert!(
                peak.fore_direction(left).z > rest.fore_direction(left).z + 0.05,
                "{style:?} lunge forearm counter-balances slightly"
            );
            assert!(
                (peak_hand.x - shoulder.x).abs() < 0.02,
                "{style:?} lunge arm stays by the side"
            );
        }
    }
}

#[test]
fn symmetric_actions_mirror_left_and_right_and_stay_numeric() {
    for style in STYLES {
        for exercise in [
            ExerciseId::GobletSquat,
            ExerciseId::BicepsCurl,
            ExerciseId::StandingPress,
            ExerciseId::LateralRaise,
            ExerciseId::ReverseLunge,
        ] {
            let mut fixture = Fixture::new(style);
            for phase in [0.0, 0.125, 0.25, 0.375, 0.5] {
                let poses = fixture.poses(exercise, phase);
                for (left_role, right_role) in [
                    (BoneRole::LeftUpperArm, BoneRole::RightUpperArm),
                    (BoneRole::LeftForeArm, BoneRole::RightForeArm),
                    (BoneRole::LeftHand, BoneRole::RightHand),
                ] {
                    let left = poses.point(left_role);
                    let right = poses.point(right_role);
                    assert!(
                        (left.x + right.x).abs() < 1e-3,
                        "{style:?} {exercise:?} phase {phase}: X mirror {left_role:?} {left:?} vs {right_role:?} {right:?}"
                    );
                    assert!(
                        (left.y - right.y).abs() < 1e-3,
                        "{style:?} {exercise:?} phase {phase}: Y mirror {left:?} vs {right:?}"
                    );
                    assert!(
                        (left.z - right.z).abs() < 1e-3,
                        "{style:?} {exercise:?} phase {phase}: Z mirror {left:?} vs {right:?}"
                    );
                }
                for (role, (position, rotation)) in &poses.0 {
                    assert!(
                        position.is_finite() && rotation.is_finite(),
                        "{style:?} {exercise:?} phase {phase}: {role:?} finite"
                    );
                    assert!(
                        (rotation.length_squared() - 1.0).abs() < 1e-4,
                        "{style:?} {exercise:?} phase {phase}: {role:?} unit quaternion"
                    );
                }
            }
            for rotation in fixture.local_rotations() {
                assert!(rotation.is_finite(), "{style:?} {exercise:?} finite local");
                assert!(
                    (rotation.length_squared() - 1.0).abs() < 1e-4,
                    "{style:?} {exercise:?} unit local quaternion"
                );
            }
        }
    }
}

const FANNED_THUMB_SPREAD_DEG: f32 = 42.8;
const FANNED_INDEX_MIDDLE_DEG: f32 = 11.8;
const FANNED_MIDDLE_PINKY_DEG: f32 = 25.9;

fn finger_child_role(role: BoneRole) -> BoneRole {
    let index = BoneRole::ALL
        .iter()
        .position(|candidate| *candidate == role)
        .expect("finger role exists");
    BoneRole::ALL[index + 1]
}

fn finger_segment_index(role: BoneRole) -> usize {
    let base = if role.is_left_finger() {
        BoneRole::LeftThumb1 as usize
    } else {
        BoneRole::RightThumb1 as usize
    };
    (role as usize - base) % 3
}

fn finger_bone_direction(poses: &Poses, role: BoneRole) -> Vec3 {
    match finger_segment_index(role) {
        0 | 1 => fanned_finger_direction(poses, role),
        _ => {
            let index = BoneRole::ALL
                .iter()
                .position(|candidate| *candidate == role)
                .expect("finger role exists");
            let parent = BoneRole::ALL[index - 1];
            poses.direction(parent, role).normalize()
        }
    }
}

fn quat_angle(rotation: Quat) -> f32 {
    let w = rotation.normalize().w.abs().min(1.0);
    2.0 * w.acos()
}

fn vec_angle_degrees(a: Vec3, b: Vec3) -> f32 {
    a.normalize()
        .dot(b.normalize())
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

fn rotate_about_z(vector: Vec3, degrees: f32) -> Vec3 {
    Quat::from_rotation_z(degrees.to_radians()) * vector
}

/// MMD-style A-pose skeleton with all 30 finger phalanges fanned in the palm
/// plane: index-middle 11.8°, middle-pinky 25.9° and thumb-index 42.8°.
struct FannedHandFixture {
    world: World,
    roles: BTreeMap<BoneRole, Entity>,
    rig: AvatarRig,
}

impl FannedHandFixture {
    fn new() -> Self {
        let mut skeleton = SkeletonProfile::default();
        let mut role_names = BTreeMap::new();
        for role in BoneRole::ALL {
            if role.is_core() || role.is_finger() {
                let name = format!("{role:?}");
                skeleton.insert(role, name.clone());
                role_names.insert(role, name);
            }
        }

        let inv_sqrt_two = std::f32::consts::FRAC_1_SQRT_2;
        let left_arm_dir = Vec3::new(inv_sqrt_two, -inv_sqrt_two, 0.0);
        let right_arm_dir = Vec3::new(-inv_sqrt_two, -inv_sqrt_two, 0.0);

        let mut positions: BTreeMap<BoneRole, Vec3> = BTreeMap::new();
        positions.insert(BoneRole::Hips, Vec3::new(0.0, 1.0, 0.0));
        positions.insert(BoneRole::Spine, Vec3::new(0.0, 1.11, 0.0));
        positions.insert(BoneRole::Chest, Vec3::new(0.0, 1.45, 0.0));
        positions.insert(BoneRole::Neck, Vec3::new(0.0, 1.68, 0.0));
        positions.insert(BoneRole::Head, Vec3::new(0.0, 1.76, 0.0));

        for (left, arm_dir, x_sign) in [(true, left_arm_dir, 1.0), (false, right_arm_dir, -1.0)] {
            let upper_role = if left {
                BoneRole::LeftUpperArm
            } else {
                BoneRole::RightUpperArm
            };
            let fore_role = if left {
                BoneRole::LeftForeArm
            } else {
                BoneRole::RightForeArm
            };
            let hand_role = if left {
                BoneRole::LeftHand
            } else {
                BoneRole::RightHand
            };
            let shoulder = Vec3::new(x_sign * 0.22, 1.62, 0.0);
            let elbow = shoulder + arm_dir * 0.28;
            let wrist = elbow + arm_dir * 0.26;
            positions.insert(upper_role, shoulder);
            positions.insert(fore_role, elbow);
            positions.insert(hand_role, wrist);

            let radial = Vec3::Z.cross(arm_dir);
            let fan_sign = if left { 1.0 } else { -1.0 };
            let fingers: [(u8, f32, f32, f32, f32); 5] = [
                // (thumb start offset, root lateral, fan deg from middle, seg1, seg2)
                (
                    0,
                    0.036,
                    FANNED_INDEX_MIDDLE_DEG + FANNED_THUMB_SPREAD_DEG,
                    0.018,
                    0.018,
                ),
                (1, 0.018, FANNED_INDEX_MIDDLE_DEG, 0.030, 0.030),
                (2, 0.0, 0.0, 0.034, 0.034),
                (3, -0.010, -13.0, 0.030, 0.030),
                (4, -0.024, -FANNED_MIDDLE_PINKY_DEG, 0.022, 0.022),
            ];
            let base = if left {
                BoneRole::LeftThumb1 as u8
            } else {
                BoneRole::RightThumb1 as u8
            };
            for (finger, lateral, fan_deg, seg1, seg2) in fingers {
                let direction = rotate_about_z(arm_dir, fan_sign * fan_deg);
                let root = wrist + arm_dir * 0.02 + radial * lateral;
                let first = BoneRole::ALL[(base + finger * 3) as usize];
                let second = BoneRole::ALL[(base + finger * 3 + 1) as usize];
                let third = BoneRole::ALL[(base + finger * 3 + 2) as usize];
                positions.insert(first, root);
                positions.insert(second, root + direction * seg1);
                positions.insert(third, root + direction * (seg1 + seg2));
            }
        }

        for (left, x_sign) in [(true, 1.0), (false, -1.0)] {
            let (thigh, shin, foot) = if left {
                (BoneRole::LeftThigh, BoneRole::LeftShin, BoneRole::LeftFoot)
            } else {
                (
                    BoneRole::RightThigh,
                    BoneRole::RightShin,
                    BoneRole::RightFoot,
                )
            };
            positions.insert(thigh, Vec3::new(x_sign * 0.11, 0.94, 0.0));
            positions.insert(shin, Vec3::new(x_sign * 0.11, 0.52, 0.0));
            positions.insert(foot, Vec3::new(x_sign * 0.11, 0.12, 0.0));
        }

        let mut world = World::new();
        let root = world
            .spawn((Name::new("Armature"), Transform::default()))
            .id();
        let mut roles = BTreeMap::new();
        for role in BoneRole::ALL {
            let Some(position) = positions.get(&role).copied() else {
                continue;
            };
            let mut parent_role = canonical_parent(role);
            while let Some(candidate) = parent_role {
                if positions.contains_key(&candidate) {
                    break;
                }
                parent_role = canonical_parent(candidate);
            }
            let parent_entity = parent_role
                .and_then(|parent_role| roles.get(&parent_role).copied())
                .unwrap_or(root);
            let parent_position = parent_role
                .and_then(|parent_role| positions.get(&parent_role).copied())
                .unwrap_or(Vec3::ZERO);
            let name = role_names[&role].clone();
            let entity = world
                .spawn((
                    Name::new(name),
                    Transform {
                        translation: position - parent_position,
                        rotation: Quat::IDENTITY,
                        scale: Vec3::ONE,
                    },
                    ChildOf(parent_entity),
                ))
                .id();
            roles.insert(role, entity);
        }

        let mut rig = AvatarRig::default();
        {
            let mut bind_state = SystemState::<
                Query<(Entity, Option<&Name>, &Transform, Option<&ChildOf>)>,
            >::new(&mut world);
            let query = bind_state.get(&world).expect("bind query");
            assert_eq!(rig.bind(&skeleton, &[], &query), 47);
            assert!(rig.is_complete());
        }
        Self { world, roles, rig }
    }

    fn animate(&mut self, track: &dyn PoseTrack) {
        let mut state = SystemState::<Query<&mut Transform>>::new(&mut self.world);
        let mut transforms = state.get_mut(&mut self.world).expect("transform query");
        self.rig
            .animate_track(track, 0.0, 1.0 / 60.0, false, &mut transforms);
    }

    fn poses(&mut self) -> Poses {
        read_world_poses(&mut self.world, &self.roles)
    }

    fn local_rotations(&mut self) -> BTreeMap<BoneRole, Quat> {
        let mut state = SystemState::<Query<&Transform>>::new(&mut self.world);
        let query = state.get(&self.world).expect("transform query");
        self.roles
            .iter()
            .filter_map(|(&role, &entity)| {
                query
                    .get(entity)
                    .ok()
                    .map(|transform| (role, transform.rotation))
            })
            .collect()
    }
}

struct GripPoseTrack {
    left: f32,
    right: f32,
}

impl PoseTrack for GripPoseTrack {
    fn sample(&self, _elapsed: f32) -> CanonicalPose {
        let mut pose = CanonicalPose::rest();
        pose.set_grips(self.left, self.right);
        pose
    }
}

fn fanned_finger_direction(poses: &Poses, finger_role: BoneRole) -> Vec3 {
    poses
        .direction(finger_role, finger_child_role(finger_role))
        .normalize()
}

fn fanned_palm_normal(poses: &Poses, left: bool) -> Vec3 {
    let (hand, index, middle, pinky) = if left {
        (
            BoneRole::LeftHand,
            BoneRole::LeftIndex1,
            BoneRole::LeftMiddle1,
            BoneRole::LeftPinky1,
        )
    } else {
        (
            BoneRole::RightHand,
            BoneRole::RightIndex1,
            BoneRole::RightMiddle1,
            BoneRole::RightPinky1,
        )
    };
    let distal = poses.point(middle) - poses.point(hand);
    let radial = poses.point(index) - poses.point(pinky);
    let normal = distal.cross(radial).normalize();
    if left { normal } else { -normal }
}

#[test]
fn mmd_fanned_hands_preserve_rest_spread_and_avoid_wrist_twist() {
    let mut fixture = FannedHandFixture::new();
    let rest_poses = fixture.poses();

    for left in [true, false] {
        let (index_role, middle_role, pinky_role, thumb_role, fore_role, hand_role) = if left {
            (
                BoneRole::LeftIndex1,
                BoneRole::LeftMiddle1,
                BoneRole::LeftPinky1,
                BoneRole::LeftThumb1,
                BoneRole::LeftForeArm,
                BoneRole::LeftHand,
            )
        } else {
            (
                BoneRole::RightIndex1,
                BoneRole::RightMiddle1,
                BoneRole::RightPinky1,
                BoneRole::RightThumb1,
                BoneRole::RightForeArm,
                BoneRole::RightHand,
            )
        };
        let rest_index = fanned_finger_direction(&rest_poses, index_role);
        let rest_middle = fanned_finger_direction(&rest_poses, middle_role);
        let rest_pinky = fanned_finger_direction(&rest_poses, pinky_role);
        let rest_thumb = fanned_finger_direction(&rest_poses, thumb_role);
        assert!((vec_angle_degrees(rest_index, rest_middle) - FANNED_INDEX_MIDDLE_DEG).abs() < 1.0);
        assert!((vec_angle_degrees(rest_middle, rest_pinky) - FANNED_MIDDLE_PINKY_DEG).abs() < 1.0);
        assert!((vec_angle_degrees(rest_thumb, rest_index) - FANNED_THUMB_SPREAD_DEG).abs() < 1.0);

        let rest_angle = |a: Vec3, b: Vec3| vec_angle_degrees(a, b);
        let rest_index_middle = rest_angle(rest_index, rest_middle);
        let rest_middle_pinky = rest_angle(rest_middle, rest_pinky);
        let rest_thumb_index = rest_angle(rest_thumb, rest_index);

        // Relaxed grip 0, matching `ClipPoseTrack` default playback.
        fixture.animate(&GripPoseTrack {
            left: 0.0,
            right: 0.0,
        });
        let relaxed = fixture.poses();
        let relative = relaxed.0[&fore_role].1.conjugate() * relaxed.0[&hand_role].1;
        let wrist_twist = quat_angle(relative).to_degrees();
        assert!(
            wrist_twist < 15.0,
            "{left} relaxed wrist twist {wrist_twist}° must stay below 15°"
        );
        let relaxed_index = fanned_finger_direction(&relaxed, index_role);
        let relaxed_middle = fanned_finger_direction(&relaxed, middle_role);
        let relaxed_pinky = fanned_finger_direction(&relaxed, pinky_role);
        let relaxed_thumb = fanned_finger_direction(&relaxed, thumb_role);
        for (label, expected, actual) in [
            (
                "index-middle",
                rest_index_middle,
                rest_angle(relaxed_index, relaxed_middle),
            ),
            (
                "middle-pinky",
                rest_middle_pinky,
                rest_angle(relaxed_middle, relaxed_pinky),
            ),
            (
                "thumb-index",
                rest_thumb_index,
                rest_angle(relaxed_thumb, relaxed_index),
            ),
        ] {
            assert!(
                (actual - expected).abs() < 10.0,
                "{left} {label} spread changed {expected}° -> {actual}° at relaxed grip"
            );
            assert!(
                actual > 5.0,
                "{left} {label} spread collapsed to {actual}° at relaxed grip"
            );
        }

        // A `.rmotion` clip defaults to the same relaxed grip path.
        let clip = MotionClip::new(
            10.0,
            0.2,
            BTreeMap::new(),
            vec![
                MotionKeyframe::rest(),
                MotionKeyframe::rest(),
                MotionKeyframe::rest(),
            ],
        )
        .expect("valid rest clip");
        fixture.animate(&ClipPoseTrack::from_clip(clip));
        let clip_relaxed = fixture.poses();
        let clip_relative = clip_relaxed.0[&fore_role].1.conjugate() * clip_relaxed.0[&hand_role].1;
        assert!(
            quat_angle(clip_relative).to_degrees() < 15.0,
            "{left} clip playback wrist twist stays below 15°"
        );
        let clip_index = fanned_finger_direction(&clip_relaxed, index_role);
        let clip_middle = fanned_finger_direction(&clip_relaxed, middle_role);
        let clip_pinky = fanned_finger_direction(&clip_relaxed, pinky_role);
        let clip_thumb = fanned_finger_direction(&clip_relaxed, thumb_role);
        assert!((rest_angle(clip_index, clip_middle) - rest_index_middle).abs() < 10.0);
        assert!((rest_angle(clip_middle, clip_pinky) - rest_middle_pinky).abs() < 10.0);
        assert!((rest_angle(clip_thumb, clip_index) - rest_thumb_index).abs() < 10.0);
    }
}

#[test]
fn mmd_fanned_hands_grip_curls_toward_palm_without_reverse_bend_or_nan() {
    let mut fixture = FannedHandFixture::new();
    let rest_poses = fixture.poses();
    let mut rest_data = BTreeMap::new();
    for role in BoneRole::ALL {
        if role.is_finger() {
            let direction = finger_bone_direction(&rest_poses, role);
            let left = role.is_left_finger();
            rest_data.insert(role, (direction, fanned_palm_normal(&rest_poses, left)));
        }
    }
    assert_eq!(rest_data.len(), 30);

    fixture.animate(&GripPoseTrack {
        left: 0.0,
        right: 0.0,
    });
    let relaxed_locals = fixture.local_rotations();
    fixture.animate(&GripPoseTrack {
        left: 1.0,
        right: 1.0,
    });
    let closed = fixture.poses();
    let closed_locals = fixture.local_rotations();

    for role in BoneRole::ALL {
        if !role.is_finger() {
            continue;
        }
        let (position, rotation) = closed.0[&role];
        assert!(position.is_finite(), "{role:?} closed position finite");
        assert!(rotation.is_finite(), "{role:?} closed rotation finite");
        let local = closed_locals[&role];
        assert!(
            local.is_finite() && (local.length_squared() - 1.0).abs() < 1e-4,
            "{role:?} closed local unit quaternion"
        );
        let bend = quat_angle(local);
        assert!(
            bend <= 1.65,
            "{role:?} joint bend {bend} rad stays plausible without hyperextension"
        );
        assert!(
            quat_angle(local) > quat_angle(relaxed_locals[&role]) + 0.05,
            "{role:?} visibly closes from relaxed to grip"
        );
    }

    for (role, (rest_direction, rest_palm)) in &rest_data {
        let local = closed_locals[role];
        let joint_direction = (local * *rest_direction).normalize();
        assert!(
            joint_direction.dot(*rest_palm) > 0.2,
            "{role:?} curls toward the palm, got {joint_direction} vs palm {rest_palm}"
        );
        assert!(
            joint_direction.dot(*rest_direction) > 0.0,
            "{role:?} never bends backwards across the joint"
        );
    }

    for left in [true, false] {
        let palm = fanned_palm_normal(&closed, left);
        assert!(palm.is_finite() && palm.length() > 0.9);
    }
}
