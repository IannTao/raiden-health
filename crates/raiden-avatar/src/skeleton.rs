//! Canonical humanoid bone roles used by the demonstration rig.
//!
//! Third-party `.glb` files rarely share one naming convention. Instead of
//! requiring an exact skeleton, the loader maps Mixamo, Blender, Rigify
//! (`DEF-thigh.L`) and common DCC/MMD names (`腰`, `足D.L`, `ひざ.L`) onto a
//! small set of roles. The app only animates roles that were found, and the
//! loader rejects files that are missing the bones needed to perform a squat.

use std::collections::BTreeMap;

/// A joint the demonstration can drive directly.
///
/// Only the six roles in [`REQUIRED_BONES`] are mandatory. Optional roles are
/// used when present so external characters keep their arms and feet attached
/// to the same motion, and richer rigs can add shoulder/clavicle lift, simplified
/// finger grip curls and toe flexion.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoneRole {
    Hips,
    Spine,
    Chest,
    Neck,
    Head,
    LeftShoulder,
    LeftUpperArm,
    LeftForeArm,
    LeftHand,
    LeftThumb1,
    LeftThumb2,
    LeftThumb3,
    LeftIndex1,
    LeftIndex2,
    LeftIndex3,
    LeftMiddle1,
    LeftMiddle2,
    LeftMiddle3,
    LeftRing1,
    LeftRing2,
    LeftRing3,
    LeftPinky1,
    LeftPinky2,
    LeftPinky3,
    RightShoulder,
    RightUpperArm,
    RightForeArm,
    RightHand,
    RightThumb1,
    RightThumb2,
    RightThumb3,
    RightIndex1,
    RightIndex2,
    RightIndex3,
    RightMiddle1,
    RightMiddle2,
    RightMiddle3,
    RightRing1,
    RightRing2,
    RightRing3,
    RightPinky1,
    RightPinky2,
    RightPinky3,
    LeftThigh,
    LeftShin,
    LeftFoot,
    LeftToe,
    RightThigh,
    RightShin,
    RightFoot,
    RightToe,
}

/// The 17 canonical humanoid bones that every V1 rig drives.
pub const CORE_BONES: [BoneRole; 17] = [
    BoneRole::Hips,
    BoneRole::Spine,
    BoneRole::Chest,
    BoneRole::Neck,
    BoneRole::Head,
    BoneRole::LeftUpperArm,
    BoneRole::LeftForeArm,
    BoneRole::LeftHand,
    BoneRole::RightUpperArm,
    BoneRole::RightForeArm,
    BoneRole::RightHand,
    BoneRole::LeftThigh,
    BoneRole::LeftShin,
    BoneRole::LeftFoot,
    BoneRole::RightThigh,
    BoneRole::RightShin,
    BoneRole::RightFoot,
];

impl BoneRole {
    /// Every role the runtime knows how to animate, in topological
    /// parent-before-child order. The optional shoulder, finger and toe roles
    /// are silently skipped by rigs that do not contain them.
    pub const ALL: [Self; 51] = [
        Self::Hips,
        Self::Spine,
        Self::Chest,
        Self::Neck,
        Self::Head,
        Self::LeftShoulder,
        Self::LeftUpperArm,
        Self::LeftForeArm,
        Self::LeftHand,
        Self::LeftThumb1,
        Self::LeftThumb2,
        Self::LeftThumb3,
        Self::LeftIndex1,
        Self::LeftIndex2,
        Self::LeftIndex3,
        Self::LeftMiddle1,
        Self::LeftMiddle2,
        Self::LeftMiddle3,
        Self::LeftRing1,
        Self::LeftRing2,
        Self::LeftRing3,
        Self::LeftPinky1,
        Self::LeftPinky2,
        Self::LeftPinky3,
        Self::RightShoulder,
        Self::RightUpperArm,
        Self::RightForeArm,
        Self::RightHand,
        Self::RightThumb1,
        Self::RightThumb2,
        Self::RightThumb3,
        Self::RightIndex1,
        Self::RightIndex2,
        Self::RightIndex3,
        Self::RightMiddle1,
        Self::RightMiddle2,
        Self::RightMiddle3,
        Self::RightRing1,
        Self::RightRing2,
        Self::RightRing3,
        Self::RightPinky1,
        Self::RightPinky2,
        Self::RightPinky3,
        Self::LeftThigh,
        Self::LeftShin,
        Self::LeftFoot,
        Self::LeftToe,
        Self::RightThigh,
        Self::RightShin,
        Self::RightFoot,
        Self::RightToe,
    ];

    /// Whether this role is part of the 17-bone canonical core.
    pub const fn is_core(self) -> bool {
        matches!(
            self,
            Self::Hips
                | Self::Spine
                | Self::Chest
                | Self::Neck
                | Self::Head
                | Self::LeftUpperArm
                | Self::LeftForeArm
                | Self::LeftHand
                | Self::RightUpperArm
                | Self::RightForeArm
                | Self::RightHand
                | Self::LeftThigh
                | Self::LeftShin
                | Self::LeftFoot
                | Self::RightThigh
                | Self::RightShin
                | Self::RightFoot
        )
    }

    /// Whether this role is one of the optional shoulder/clavicle bones.
    pub const fn is_shoulder(self) -> bool {
        matches!(self, Self::LeftShoulder | Self::RightShoulder)
    }

    /// Whether this role is one of the optional toe bones.
    pub const fn is_toe(self) -> bool {
        matches!(self, Self::LeftToe | Self::RightToe)
    }

    /// Whether this role is one of the simplified finger phalanges.
    pub const fn is_finger(self) -> bool {
        matches!(
            self,
            Self::LeftThumb1
                | Self::LeftThumb2
                | Self::LeftThumb3
                | Self::LeftIndex1
                | Self::LeftIndex2
                | Self::LeftIndex3
                | Self::LeftMiddle1
                | Self::LeftMiddle2
                | Self::LeftMiddle3
                | Self::LeftRing1
                | Self::LeftRing2
                | Self::LeftRing3
                | Self::LeftPinky1
                | Self::LeftPinky2
                | Self::LeftPinky3
                | Self::RightThumb1
                | Self::RightThumb2
                | Self::RightThumb3
                | Self::RightIndex1
                | Self::RightIndex2
                | Self::RightIndex3
                | Self::RightMiddle1
                | Self::RightMiddle2
                | Self::RightMiddle3
                | Self::RightRing1
                | Self::RightRing2
                | Self::RightRing3
                | Self::RightPinky1
                | Self::RightPinky2
                | Self::RightPinky3
        )
    }

    /// Whether this finger role belongs to the left hand.
    pub const fn is_left_finger(self) -> bool {
        matches!(
            self,
            Self::LeftThumb1
                | Self::LeftThumb2
                | Self::LeftThumb3
                | Self::LeftIndex1
                | Self::LeftIndex2
                | Self::LeftIndex3
                | Self::LeftMiddle1
                | Self::LeftMiddle2
                | Self::LeftMiddle3
                | Self::LeftRing1
                | Self::LeftRing2
                | Self::LeftRing3
                | Self::LeftPinky1
                | Self::LeftPinky2
                | Self::LeftPinky3
        )
    }

    /// Chinese label used in validation messages.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hips => "髋部",
            Self::Spine => "脊柱",
            Self::Chest => "胸部",
            Self::Neck => "颈部",
            Self::Head => "头部",
            Self::LeftShoulder => "左肩",
            Self::LeftUpperArm => "左上臂",
            Self::LeftForeArm => "左前臂",
            Self::LeftHand => "左手",
            Self::LeftThumb1 | Self::LeftThumb2 | Self::LeftThumb3 => "左拇指",
            Self::LeftIndex1 | Self::LeftIndex2 | Self::LeftIndex3 => "左食指",
            Self::LeftMiddle1 | Self::LeftMiddle2 | Self::LeftMiddle3 => "左中指",
            Self::LeftRing1 | Self::LeftRing2 | Self::LeftRing3 => "左无名指",
            Self::LeftPinky1 | Self::LeftPinky2 | Self::LeftPinky3 => "左小指",
            Self::RightShoulder => "右肩",
            Self::RightUpperArm => "右上臂",
            Self::RightForeArm => "右前臂",
            Self::RightHand => "右手",
            Self::RightThumb1 | Self::RightThumb2 | Self::RightThumb3 => "右拇指",
            Self::RightIndex1 | Self::RightIndex2 | Self::RightIndex3 => "右食指",
            Self::RightMiddle1 | Self::RightMiddle2 | Self::RightMiddle3 => "右中指",
            Self::RightRing1 | Self::RightRing2 | Self::RightRing3 => "右无名指",
            Self::RightPinky1 | Self::RightPinky2 | Self::RightPinky3 => "右小指",
            Self::LeftThigh => "左大腿",
            Self::LeftShin => "左小腿",
            Self::LeftFoot => "左脚",
            Self::LeftToe => "左脚趾",
            Self::RightThigh => "右大腿",
            Self::RightShin => "右小腿",
            Self::RightFoot => "右脚",
            Self::RightToe => "右脚趾",
        }
    }
}

/// Bones that must exist for the demo squat to be plausible.
pub const REQUIRED_BONES: [BoneRole; 6] = [
    BoneRole::Hips,
    BoneRole::Spine,
    BoneRole::LeftThigh,
    BoneRole::LeftShin,
    BoneRole::RightThigh,
    BoneRole::RightShin,
];

/// Role-to-node-name mapping recovered from a glTF file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkeletonProfile {
    names: BTreeMap<BoneRole, String>,
}

impl SkeletonProfile {
    /// Records the first node that maps to `role`.
    pub fn insert(&mut self, role: BoneRole, node_name: impl Into<String>) {
        self.names.entry(role).or_insert_with(|| node_name.into());
    }

    /// The glTF node name for a role, when the file contains it.
    pub fn node_name(&self, role: BoneRole) -> Option<&str> {
        self.names.get(&role).map(String::as_str)
    }

    /// Whether the profile contains a node for `role`.
    pub fn contains(&self, role: BoneRole) -> bool {
        self.names.contains_key(&role)
    }

    /// Required roles that this file does not provide.
    pub fn missing_required(&self) -> Vec<BoneRole> {
        REQUIRED_BONES
            .into_iter()
            .filter(|role| !self.contains(*role))
            .collect()
    }

    /// All mappings, useful for diagnostics and tests.
    pub fn iter(&self) -> impl Iterator<Item = (BoneRole, &str)> {
        self.names.iter().map(|(role, name)| (*role, name.as_str()))
    }

    /// Number of recognised roles.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether no role was recognised.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// A matched role plus the priority tier used when one file contains several
/// candidates for the same role (for example MMD `D` deform bones next to
/// zero-weight FK control bones, or Rigify `DEF-` bones next to helpers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BoneMatch {
    pub(crate) role: BoneRole,
    pub(crate) priority: u8,
}

/// Maps a raw glTF node name onto a canonical role.
///
/// Recognised families include Mixamo (`mixamorig:LeftUpLeg`), Blender
/// (`thigh.L`, `shin.L`), common exports (`LeftUpperArm`, `RightCalf`), Rigify
/// deform bones (`DEF-thigh.L`, `DEF-spine.003`, never `ORG-`/`MCH-` controls)
/// and MMD Japanese names (`腰`, `上半身`, `上半身2`, `足D.L`, `ひざ.L`).
/// Unrelated mesh, prop and helper nodes (`_shadow_*`, `_dummy_*`, `補助`,
/// `捩`, `IK`, `ダミー`, skirt/sleeve chains) return `None`.
pub fn classify_bone(raw: &str) -> Option<BoneRole> {
    classify_bone_match(raw).map(|matched| matched.role)
}

pub(crate) fn classify_bone_match(raw: &str) -> Option<BoneMatch> {
    let (is_def, name) = normalized_name(raw);
    if name.is_empty() {
        return None;
    }

    // Optional finger phalanges carry a 1-3 segment index and side marker, so
    // handle them before generic trailing-digit trimming strips that index.
    if let Some(matched) = finger_match(&name, is_def) {
        return Some(matched);
    }

    // Rigify's deform spine chain has one hips root and separate torso/head
    // segments. Handle the full segment name before any trailing-digit trim.
    if is_def && let Some(role) = rigify_spine_role(&name) {
        return Some(BoneMatch { role, priority: 3 });
    }

    // MMD centre bones are exact names: `上半身1` / `上半身2` are distinct
    // chest segments and must not be collapsed by trailing-digit stripping.
    if let Some(role) = mmd_centre_role(&name) {
        return Some(BoneMatch { role, priority: 2 });
    }

    // Mixamo/Unreal style numbered spine segments: `Spine1` is still the
    // mid-spine while `Spine2`/`Spine3` are the chest.
    if let Some(role) = match name.as_str() {
        "spine1" => Some(BoneRole::Spine),
        "spine2" | "spine3" => Some(BoneRole::Chest),
        _ => None,
    } {
        return Some(BoneMatch { role, priority: 1 });
    }

    let stem = name.trim_end_matches(|character: char| character.is_ascii_digit());
    if let Some(role) = centre_role(stem) {
        return Some(BoneMatch {
            role,
            priority: if is_def { 3 } else { 1 },
        });
    }

    // Try every prefix/suffix spelling before accepting a side, so names like
    // Blender's "leg.L" are not mistaken for an "l" prefix.
    let stripped_digits = stem.len() != name.len();
    for (side, rest) in side_candidates(stem) {
        if let Some((role, priority)) = mmd_side_role(side, rest) {
            return Some(BoneMatch { role, priority });
        }
        let rest = rest.trim_end_matches(|character: char| character.is_ascii_digit());
        if let Some(role) = role_for_side(side, rest) {
            let priority = match (is_def, stripped_digits) {
                (true, false) => 3,
                (true, true) => 2,
                (false, false) => 1,
                (false, true) => 0,
            };
            return Some(BoneMatch { role, priority });
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

fn side_candidates(stem: &str) -> impl Iterator<Item = (Side, &str)> {
    let prefixes = [
        ("left", Side::Left),
        ("right", Side::Right),
        ("l", Side::Left),
        ("r", Side::Right),
    ];
    let suffixes = [
        ("left", Side::Left),
        ("right", Side::Right),
        ("l", Side::Left),
        ("r", Side::Right),
    ];
    let mut candidates = Vec::with_capacity(8);
    for (marker, side) in prefixes {
        if let Some(rest) = stem.strip_prefix(marker)
            && !rest.is_empty()
        {
            candidates.push((side, rest));
        }
    }
    for (marker, side) in suffixes {
        if let Some(rest) = stem.strip_suffix(marker)
            && !rest.is_empty()
        {
            candidates.push((side, rest));
        }
    }
    candidates.into_iter()
}

const LEFT_FINGERS: [[BoneRole; 3]; 5] = [
    [
        BoneRole::LeftThumb1,
        BoneRole::LeftThumb2,
        BoneRole::LeftThumb3,
    ],
    [
        BoneRole::LeftIndex1,
        BoneRole::LeftIndex2,
        BoneRole::LeftIndex3,
    ],
    [
        BoneRole::LeftMiddle1,
        BoneRole::LeftMiddle2,
        BoneRole::LeftMiddle3,
    ],
    [
        BoneRole::LeftRing1,
        BoneRole::LeftRing2,
        BoneRole::LeftRing3,
    ],
    [
        BoneRole::LeftPinky1,
        BoneRole::LeftPinky2,
        BoneRole::LeftPinky3,
    ],
];
const RIGHT_FINGERS: [[BoneRole; 3]; 5] = [
    [
        BoneRole::RightThumb1,
        BoneRole::RightThumb2,
        BoneRole::RightThumb3,
    ],
    [
        BoneRole::RightIndex1,
        BoneRole::RightIndex2,
        BoneRole::RightIndex3,
    ],
    [
        BoneRole::RightMiddle1,
        BoneRole::RightMiddle2,
        BoneRole::RightMiddle3,
    ],
    [
        BoneRole::RightRing1,
        BoneRole::RightRing2,
        BoneRole::RightRing3,
    ],
    [
        BoneRole::RightPinky1,
        BoneRole::RightPinky2,
        BoneRole::RightPinky3,
    ],
];

const FINGER_TOKENS: [(&str, usize); 11] = [
    ("thumb", 0),
    ("index", 1),
    ("middle", 2),
    ("ring", 3),
    ("pinky", 4),
    ("little", 4),
    ("親指", 0),
    ("人指", 1),
    ("中指", 2),
    ("薬指", 3),
    ("小指", 4),
];

/// Matches finger phalanges across Mixamo (`LeftHandThumb1`), Blender/Rigify
/// (`thumb.01.L`, `DEF-f_index.02.R`) and MMD (`親指１.L`, `左人指2`) names.
///
/// `name` is already lower-cased, prefix-stripped and alphanumeric-only, so
/// dots/underscores are gone (`DEF-f_index.01.L` -> `findex01l`).
fn finger_match(name: &str, is_def: bool) -> Option<BoneMatch> {
    let (token, finger) = FINGER_TOKENS
        .iter()
        .find_map(|(token, finger)| name.contains(token).then_some((*token, *finger)))?;
    let remainder = name.replacen(token, "", 1);
    let mmd_side = remainder.contains('左') || remainder.contains('右');
    let mmd_deform = !mmd_side
        && remainder
            .replace("hand", "")
            .replace("finger", "")
            .contains('d');
    let mut parsed_segment = None;
    let mut digits = String::new();
    for character in remainder.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
        } else if !digits.is_empty() {
            if parsed_segment.is_none() {
                parsed_segment = digits.parse::<u8>().ok();
            }
            digits.clear();
        }
    }
    if !digits.is_empty() && parsed_segment.is_none() {
        parsed_segment = digits.parse::<u8>().ok();
    }
    let parsed_segment = parsed_segment?;
    // MMD numbers the three thumb joints 0, 1, 2 (proximal to distal); some
    // exporters relabel them 1-3, so accept both spellings for `親指`.
    let segment = if token == "親指" {
        match parsed_segment {
            0 => 1,
            1 => 2,
            2 | 3 => 3,
            _ => return None,
        }
    } else if (1..=3).contains(&parsed_segment) {
        parsed_segment
    } else {
        return None;
    };
    let cleaned = remainder
        .replace("hand", "")
        .replace("finger", "")
        .replace("left", "")
        .replace("right", "")
        .replace(['左', '右', 'd', 'f'], "")
        .chars()
        .filter(|character| !character.is_ascii_digit())
        .collect::<String>();
    let left_marker = remainder.contains("left") || remainder.contains('左');
    let right_marker = remainder.contains("right") || remainder.contains('右');
    let side = match (left_marker, right_marker) {
        (true, false) => Some(Side::Left),
        (false, true) => Some(Side::Right),
        _ => match cleaned.as_str() {
            "l" => Some(Side::Left),
            "r" => Some(Side::Right),
            _ => None,
        },
    };
    let side = side?;
    if !mmd_side && !mmd_deform && !matches!(cleaned.as_str(), "" | "l" | "r") {
        return None;
    }
    if (mmd_side || mmd_deform) && !cleaned.is_empty() && !matches!(cleaned.as_str(), "l" | "r") {
        return None;
    }
    let index = usize::from(segment - 1);
    let role = match side {
        Side::Left => LEFT_FINGERS[finger][index],
        Side::Right => RIGHT_FINGERS[finger][index],
    };
    let priority = if is_def || mmd_deform {
        3
    } else if mmd_side || !token.is_ascii() {
        2
    } else {
        1
    };
    Some(BoneMatch { role, priority })
}

fn centre_role(stem: &str) -> Option<BoneRole> {
    match stem {
        "hips" | "hip" | "pelvis" => Some(BoneRole::Hips),
        "spine" | "spine1" => Some(BoneRole::Spine),
        "chest" | "upperchest" | "spine2" | "spine3" => Some(BoneRole::Chest),
        "neck" => Some(BoneRole::Neck),
        "head" => Some(BoneRole::Head),
        _ => None,
    }
}

/// MMD Japanese centre bone names mapped onto canonical roles.
fn mmd_centre_role(name: &str) -> Option<BoneRole> {
    match name {
        "腰" => Some(BoneRole::Hips),
        "上半身" => Some(BoneRole::Spine),
        "上半身2" => Some(BoneRole::Chest),
        "首" => Some(BoneRole::Neck),
        "頭" => Some(BoneRole::Head),
        _ => None,
    }
}

fn role_for_side(side: Side, rest: &str) -> Option<BoneRole> {
    let left = side == Side::Left;
    let arm =
        |left_role: BoneRole, right_role: BoneRole| Some(if left { left_role } else { right_role });
    match rest {
        // Match "forearm"/"lowerarm" before the generic arm pattern.
        "shoulder" | "clavicle" | "collar" => arm(BoneRole::LeftShoulder, BoneRole::RightShoulder),
        "forearm" | "lowerarm" | "loarm" => arm(BoneRole::LeftForeArm, BoneRole::RightForeArm),
        "upperarm" | "arm" | "uparm" => arm(BoneRole::LeftUpperArm, BoneRole::RightUpperArm),
        "hand" | "wrist" => arm(BoneRole::LeftHand, BoneRole::RightHand),
        // Mixamo calls the thigh "UpLeg" and the shin "Leg".
        "upleg" | "upperleg" | "thigh" => arm(BoneRole::LeftThigh, BoneRole::RightThigh),
        "leg" | "shin" | "calf" | "lowerleg" | "lowleg" => {
            arm(BoneRole::LeftShin, BoneRole::RightShin)
        }
        "foot" | "ankle" => arm(BoneRole::LeftFoot, BoneRole::RightFoot),
        "toe" | "toebase" => arm(BoneRole::LeftToe, BoneRole::RightToe),
        _ => None,
    }
}

/// MMD Japanese limb names. `D` variants are the deform bones that actually
/// carry skin weights in MMD exports, so they outrank the FK control bones.
fn mmd_side_role(side: Side, rest: &str) -> Option<(BoneRole, u8)> {
    let left = side == Side::Left;
    let (left_role, right_role, priority) = match rest {
        "腕" => (BoneRole::LeftUpperArm, BoneRole::RightUpperArm, 2),
        "肩" => (BoneRole::LeftShoulder, BoneRole::RightShoulder, 2),
        "肩d" => (BoneRole::LeftShoulder, BoneRole::RightShoulder, 3),
        "ひじ" => (BoneRole::LeftForeArm, BoneRole::RightForeArm, 2),
        "手首" => (BoneRole::LeftHand, BoneRole::RightHand, 2),
        "足" => (BoneRole::LeftThigh, BoneRole::RightThigh, 2),
        "足d" => (BoneRole::LeftThigh, BoneRole::RightThigh, 3),
        "ひざ" => (BoneRole::LeftShin, BoneRole::RightShin, 2),
        "ひざd" => (BoneRole::LeftShin, BoneRole::RightShin, 3),
        "足首" => (BoneRole::LeftFoot, BoneRole::RightFoot, 2),
        "足首d" => (BoneRole::LeftFoot, BoneRole::RightFoot, 3),
        "つま先" => (BoneRole::LeftToe, BoneRole::RightToe, 2),
        "つま先d" => (BoneRole::LeftToe, BoneRole::RightToe, 3),
        // Some MMD conversions expose the weighted shoe-tip/foot-tip deform
        // bone as `足先EX` (or `足先`) instead of `つま先`. `EX` is the deform
        // bone that carries toe skin weights, so it outranks the zero-weight
        // `つま先` FK control bone.
        "足先" => (BoneRole::LeftToe, BoneRole::RightToe, 2),
        "足先d" => (BoneRole::LeftToe, BoneRole::RightToe, 3),
        "足先ex" => (BoneRole::LeftToe, BoneRole::RightToe, 3),
        _ => return None,
    };
    Some((if left { left_role } else { right_role }, priority))
}

/// Rigify deform spine segment index (`DEF-spine` -> 0, `DEF-spine.001` -> 1,
/// ..., `DEF-spine.006` -> 6). Returns `None` for non-`DEF-` names or names
/// outside the `DEF-spine[.NNN]` pattern.
///
/// Used as a structural tie-breaker when several spine segments map to the
/// same canonical role: the upper (smaller-index) segment carries the
/// rotation and its descendants follow for free, which keeps bending and the
/// head pivot at the natural body joint instead of skipping a segment by
/// direct weight.
pub(crate) fn rigify_spine_segment(raw: &str) -> Option<u32> {
    let (is_def, name) = normalized_name(raw);
    if !is_def {
        return None;
    }
    let rest = name.strip_prefix("spine")?;
    if rest.is_empty() {
        return Some(0);
    }
    if !rest.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u32>().ok()
}

/// Rigify deform spine segments:
/// `DEF-spine` (hips), `.001`/`.002` (spine), `.003` (chest),
/// `.004` (neck), `.005`/`.006` (head).
fn rigify_spine_role(name: &str) -> Option<BoneRole> {
    let rest = name.strip_prefix("spine")?;
    if rest.is_empty() {
        return Some(BoneRole::Hips);
    }
    if !rest.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    match rest.parse::<u32>().ok()? {
        1 | 2 => Some(BoneRole::Spine),
        3 => Some(BoneRole::Chest),
        4 => Some(BoneRole::Neck),
        5 | 6 => Some(BoneRole::Head),
        _ => None,
    }
}

/// Lower-cases, folds full-width ASCII, keeps Unicode alphanumerics and
/// removes exporter prefixes.
///
/// Returns whether the node carried a Rigify `DEF-` / `DEF_` prefix. `ORG-`
/// and `MCH-` prefixes are intentionally left in place so those controls never
/// match deform roles. Only `DEF-`/`DEF_` on the original name counts, so a
/// word like "default" cannot lose its prefix accidentally.
fn normalized_name(raw: &str) -> (bool, String) {
    let lower = raw.to_lowercase();
    let tail = lower.rsplit([':', '|']).next().unwrap_or(&lower);
    let mut folded = String::with_capacity(tail.len());
    for character in tail.chars() {
        let mapped = match character {
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32(character as u32 - 0xFEE0).unwrap_or(character)
            }
            '\u{3000}' => ' ',
            _ => character,
        };
        for lowered in mapped.to_lowercase() {
            folded.push(lowered);
        }
    }
    let trimmed = folded.trim();
    let (is_def, rest) = if let Some(rest) = trimmed
        .strip_prefix("def-")
        .or_else(|| trimmed.strip_prefix("def_"))
    {
        (true, rest)
    } else {
        (false, trimmed)
    };
    let mut name: String = rest
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect();
    loop {
        let trimmed = ["mixamorig", "armature", "character"]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix).map(ToOwned::to_owned));
        match trimmed {
            Some(rest) if !rest.is_empty() => name = rest,
            _ => break,
        }
    }
    (is_def, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_mixamo_names() {
        assert_eq!(classify_bone("mixamorig:Hips"), Some(BoneRole::Hips));
        assert_eq!(
            classify_bone("mixamorig:LeftUpLeg"),
            Some(BoneRole::LeftThigh)
        );
        assert_eq!(
            classify_bone("mixamorig:RightLeg"),
            Some(BoneRole::RightShin)
        );
        assert_eq!(
            classify_bone("mixamorig:LeftForeArm"),
            Some(BoneRole::LeftForeArm)
        );
        assert_eq!(classify_bone("mixamorig:Spine2"), Some(BoneRole::Chest));
        assert_eq!(classify_bone("mixamorig:Spine1"), Some(BoneRole::Spine));
        assert_eq!(classify_bone("mixamorig:Head"), Some(BoneRole::Head));
    }

    #[test]
    fn recognises_blender_names() {
        assert_eq!(classify_bone("thigh.L"), Some(BoneRole::LeftThigh));
        assert_eq!(classify_bone("shin.R"), Some(BoneRole::RightShin));
        assert_eq!(classify_bone("upper_arm.L"), Some(BoneRole::LeftUpperArm));
        assert_eq!(classify_bone("forearm.R"), Some(BoneRole::RightForeArm));
        assert_eq!(classify_bone("foot.L"), Some(BoneRole::LeftFoot));
    }

    #[test]
    fn ignores_props_and_unrelated_nodes() {
        assert_eq!(classify_bone("Dumbbell"), None);
        assert_eq!(classify_bone("Cube"), None);
        assert_eq!(classify_bone("LeftShoulder"), Some(BoneRole::LeftShoulder));
        assert_eq!(
            classify_bone("mixamorig:LeftToeBase"),
            Some(BoneRole::LeftToe)
        );
        assert_eq!(classify_bone("LeftToe_End"), None);
        assert_eq!(classify_bone("LeftHandFinger1"), None);
        assert_eq!(classify_bone("shoulder_twist.L"), None);
    }

    #[test]
    fn missing_required_bones_are_reported() {
        let mut profile = SkeletonProfile::default();
        profile.insert(BoneRole::Hips, "Hips");
        profile.insert(BoneRole::Spine, "Spine");
        assert_eq!(
            profile.missing_required(),
            vec![
                BoneRole::LeftThigh,
                BoneRole::LeftShin,
                BoneRole::RightThigh,
                BoneRole::RightShin
            ]
        );
    }

    #[test]
    fn recognises_mmd_japanese_names_and_prefers_d_bones() {
        assert_eq!(classify_bone("腰"), Some(BoneRole::Hips));
        assert_eq!(classify_bone("上半身"), Some(BoneRole::Spine));
        assert_eq!(classify_bone("上半身2"), Some(BoneRole::Chest));
        assert_eq!(classify_bone("首"), Some(BoneRole::Neck));
        assert_eq!(classify_bone("頭"), Some(BoneRole::Head));
        assert_eq!(classify_bone("腕.L"), Some(BoneRole::LeftUpperArm));
        assert_eq!(classify_bone("腕.R"), Some(BoneRole::RightUpperArm));
        assert_eq!(classify_bone("ひじ.L"), Some(BoneRole::LeftForeArm));
        assert_eq!(classify_bone("ひじ.R"), Some(BoneRole::RightForeArm));
        assert_eq!(classify_bone("手首.L"), Some(BoneRole::LeftHand));
        assert_eq!(classify_bone("手首.R"), Some(BoneRole::RightHand));
        assert_eq!(classify_bone("足.L"), Some(BoneRole::LeftThigh));
        assert_eq!(classify_bone("足.R"), Some(BoneRole::RightThigh));
        assert_eq!(classify_bone("ひざ.L"), Some(BoneRole::LeftShin));
        assert_eq!(classify_bone("ひざ.R"), Some(BoneRole::RightShin));
        assert_eq!(classify_bone("足首.L"), Some(BoneRole::LeftFoot));
        assert_eq!(classify_bone("足首.R"), Some(BoneRole::RightFoot));

        assert_eq!(classify_bone("足D.L"), Some(BoneRole::LeftThigh));
        assert_eq!(classify_bone("足D.R"), Some(BoneRole::RightThigh));
        assert_eq!(classify_bone("ひざD.L"), Some(BoneRole::LeftShin));
        assert_eq!(classify_bone("ひざD.R"), Some(BoneRole::RightShin));
        assert_eq!(classify_bone("足首D.L"), Some(BoneRole::LeftFoot));
        assert_eq!(classify_bone("足首D.R"), Some(BoneRole::RightFoot));

        for (control, deform) in [
            ("足.L", "足D.L"),
            ("ひざ.R", "ひざD.R"),
            ("足首.L", "足首D.L"),
        ] {
            let control = classify_bone_match(control).expect("control bone");
            let deform = classify_bone_match(deform).expect("deform bone");
            assert_eq!(control.role, deform.role);
            assert!(deform.priority > control.priority);
        }
    }

    #[test]
    fn mmd_segments_and_helpers_are_not_collapsed() {
        assert_eq!(classify_bone("上半身1"), None);
        assert_eq!(classify_bone("上半身2"), Some(BoneRole::Chest));
        assert_eq!(classify_bone("上半身"), Some(BoneRole::Spine));
        assert_eq!(classify_bone("上半身２"), Some(BoneRole::Chest));
        assert_eq!(classify_bone("足２.L"), None);

        for helper in [
            "_shadow_足D.L",
            "_dummy_足D.L",
            "_shadow_ひざD.L",
            "_dummy_ひざD.L",
            "足2.L",
            "ひざ2.L",
            "ひざ補助.L",
            "足首補助.L",
            "足IK親.L",
            "足ＩＫ.L",
            "つま先ＩＫ.L",
            "腕捩.L",
            "腕捩3.L",
            "手捩.L",
            "腕補助.L",
            "ひじ補助.L",
            "ひじ補助2.L",
            "手首補助.L",
            "腰キャンセル.L",
            "ダミー.L",
            "袖_12_1.L",
            "裙_3_0.L",
            "操作中心",
            "全ての親",
        ] {
            assert_eq!(classify_bone(helper), None, "{helper} must be ignored");
        }
    }

    #[test]
    fn recognises_rigify_def_names_and_ignores_controls() {
        assert_eq!(classify_bone("DEF-spine"), Some(BoneRole::Hips));
        assert_eq!(classify_bone("DEF-spine.001"), Some(BoneRole::Spine));
        assert_eq!(classify_bone("DEF-spine.002"), Some(BoneRole::Spine));
        assert_eq!(classify_bone("DEF-spine.003"), Some(BoneRole::Chest));
        assert_eq!(classify_bone("DEF-spine.004"), Some(BoneRole::Neck));
        assert_eq!(classify_bone("DEF-spine.005"), Some(BoneRole::Head));
        assert_eq!(classify_bone("DEF-spine.006"), Some(BoneRole::Head));
        assert_eq!(
            classify_bone("DEF_upper_arm.L"),
            Some(BoneRole::LeftUpperArm)
        );
        assert_eq!(
            classify_bone("DEF-upper_arm.R"),
            Some(BoneRole::RightUpperArm)
        );
        assert_eq!(classify_bone("DEF-forearm.L"), Some(BoneRole::LeftForeArm));
        assert_eq!(classify_bone("DEF-forearm.R"), Some(BoneRole::RightForeArm));
        assert_eq!(classify_bone("DEF-hand.L"), Some(BoneRole::LeftHand));
        assert_eq!(classify_bone("DEF-hand.R"), Some(BoneRole::RightHand));
        assert_eq!(classify_bone("DEF-thigh.L"), Some(BoneRole::LeftThigh));
        assert_eq!(classify_bone("DEF-thigh.R"), Some(BoneRole::RightThigh));
        assert_eq!(classify_bone("DEF-shin.L"), Some(BoneRole::LeftShin));
        assert_eq!(classify_bone("DEF-shin.R"), Some(BoneRole::RightShin));
        assert_eq!(classify_bone("DEF-foot.L"), Some(BoneRole::LeftFoot));
        assert_eq!(classify_bone("DEF-foot.R"), Some(BoneRole::RightFoot));
        assert_eq!(classify_bone("DEF-toe.L"), Some(BoneRole::LeftToe));
        assert_eq!(classify_bone("DEF-toe.R"), Some(BoneRole::RightToe));
        assert_eq!(
            classify_bone("DEF-shoulder.L"),
            Some(BoneRole::LeftShoulder)
        );
        assert_eq!(
            classify_bone("DEF-shoulder.R"),
            Some(BoneRole::RightShoulder)
        );
        assert_eq!(
            classify_bone("ＤＥＦ－ｔｈｉｇｈ．Ｌ"),
            Some(BoneRole::LeftThigh)
        );

        // Control bones and helpers must not match deform roles.
        for control in [
            "ORG-thigh.L",
            "ORG-spine",
            "ORG-spine.003",
            "ORG-shoulder.L",
            "MCH-foot_fk.L",
            "MCH-thigh_ik.L",
            "MCH-spine.003",
            "MCH-torso.parent",
            "spine_fk",
            "tweak_spine",
        ] {
            assert_eq!(classify_bone(control), None, "{control} must be ignored");
        }
    }

    #[test]
    fn recognises_mixamo_shoulders_fingers_and_toes() {
        assert_eq!(classify_bone("LeftShoulder"), Some(BoneRole::LeftShoulder));
        assert_eq!(
            classify_bone("mixamorig:RightShoulder"),
            Some(BoneRole::RightShoulder)
        );
        assert_eq!(
            classify_bone("mixamorig:LeftToeBase"),
            Some(BoneRole::LeftToe)
        );
        assert_eq!(
            classify_bone("mixamorig:RightToeBase"),
            Some(BoneRole::RightToe)
        );
        let expected = [
            ("LeftHandThumb1", BoneRole::LeftThumb1),
            ("LeftHandThumb2", BoneRole::LeftThumb2),
            ("LeftHandThumb3", BoneRole::LeftThumb3),
            ("mixamorig:LeftHandIndex1", BoneRole::LeftIndex1),
            ("mixamorig:LeftHandIndex2", BoneRole::LeftIndex2),
            ("mixamorig:LeftHandIndex3", BoneRole::LeftIndex3),
            ("RightHandMiddle1", BoneRole::RightMiddle1),
            ("RightHandMiddle2", BoneRole::RightMiddle2),
            ("RightHandMiddle3", BoneRole::RightMiddle3),
            ("RightHandRing1", BoneRole::RightRing1),
            ("RightHandRing2", BoneRole::RightRing2),
            ("RightHandRing3", BoneRole::RightRing3),
            ("LeftHandPinky1", BoneRole::LeftPinky1),
            ("LeftHandPinky2", BoneRole::LeftPinky2),
            ("LeftHandPinky3", BoneRole::LeftPinky3),
        ];
        for (name, role) in expected {
            assert_eq!(classify_bone(name), Some(role), "{name}");
        }
    }

    #[test]
    fn recognises_rigify_def_shoulders_fingers_and_toes() {
        let expected = [
            ("DEF-shoulder.L", BoneRole::LeftShoulder),
            ("DEF-shoulder.R", BoneRole::RightShoulder),
            ("DEF-toe.L", BoneRole::LeftToe),
            ("DEF-toe.R", BoneRole::RightToe),
            ("DEF-thumb.01.L", BoneRole::LeftThumb1),
            ("DEF-thumb.02.L", BoneRole::LeftThumb2),
            ("DEF-thumb.03.L", BoneRole::LeftThumb3),
            ("DEF-f_index.01.L", BoneRole::LeftIndex1),
            ("DEF-f_index.02.L", BoneRole::LeftIndex2),
            ("DEF-f_index.03.L", BoneRole::LeftIndex3),
            ("DEF-f_middle.01.R", BoneRole::RightMiddle1),
            ("DEF-f_middle.02.R", BoneRole::RightMiddle2),
            ("DEF-f_middle.03.R", BoneRole::RightMiddle3),
            ("DEF-f_ring.01.L", BoneRole::LeftRing1),
            ("DEF-f_ring.02.L", BoneRole::LeftRing2),
            ("DEF-f_ring.03.L", BoneRole::LeftRing3),
            ("DEF-f_pinky.01.R", BoneRole::RightPinky1),
            ("DEF-f_pinky.02.R", BoneRole::RightPinky2),
            ("DEF-f_pinky.03.R", BoneRole::RightPinky3),
        ];
        for (name, role) in expected {
            assert_eq!(classify_bone(name), Some(role), "{name}");
        }
        assert_eq!(classify_bone("ORG-f_index.01.L"), None);
        assert_eq!(classify_bone("MCH-f_index.01.L"), None);
        // Non-DEF Blender names work too.
        assert_eq!(classify_bone("shoulder.L"), Some(BoneRole::LeftShoulder));
        assert_eq!(classify_bone("toe.R"), Some(BoneRole::RightToe));
        assert_eq!(classify_bone("thumb.01.R"), Some(BoneRole::RightThumb1));
        assert_eq!(classify_bone("f_index.03.L"), Some(BoneRole::LeftIndex3));
    }

    #[test]
    fn recognises_mmd_shoulders_fingers_and_toes() {
        let expected = [
            ("肩.L", BoneRole::LeftShoulder),
            ("肩.R", BoneRole::RightShoulder),
            ("つま先.L", BoneRole::LeftToe),
            ("つま先.R", BoneRole::RightToe),
            ("親指０.L", BoneRole::LeftThumb1),
            ("親指１.L", BoneRole::LeftThumb2),
            ("親指２.L", BoneRole::LeftThumb3),
            ("親指3.L", BoneRole::LeftThumb3),
            ("人指1.R", BoneRole::RightIndex1),
            ("人指2.R", BoneRole::RightIndex2),
            ("人指3.R", BoneRole::RightIndex3),
            ("中指1.L", BoneRole::LeftMiddle1),
            ("中指2.L", BoneRole::LeftMiddle2),
            ("中指3.L", BoneRole::LeftMiddle3),
            ("薬指1.R", BoneRole::RightRing1),
            ("薬指2.R", BoneRole::RightRing2),
            ("薬指3.R", BoneRole::RightRing3),
            ("小指1.L", BoneRole::LeftPinky1),
            ("小指2.L", BoneRole::LeftPinky2),
            ("小指3.L", BoneRole::LeftPinky3),
            ("左親指0", BoneRole::LeftThumb1),
            ("右人指2", BoneRole::RightIndex2),
        ];
        for (name, role) in expected {
            assert_eq!(classify_bone(name), Some(role), "{name}");
        }
        // Deform D variants outrank FK controls, IK helpers stay ignored.
        let control = classify_bone_match("肩.L").expect("control shoulder");
        let deform = classify_bone_match("肩D.L").expect("deform shoulder");
        assert_eq!(deform.role, BoneRole::LeftShoulder);
        assert!(deform.priority > control.priority);
        let control_toe = classify_bone_match("つま先.L").expect("control toe");
        let deform_toe = classify_bone_match("つま先D.L").expect("deform toe");
        assert_eq!(deform_toe.role, BoneRole::LeftToe);
        assert!(deform_toe.priority > control_toe.priority);
        assert_eq!(classify_bone("つま先ＩＫ.L"), None);
        assert_eq!(classify_bone("親指1補助.L"), None);
    }

    #[test]
    fn recognises_mmd_foot_tip_ex_aliases_and_ignores_helpers() {
        assert_eq!(classify_bone("足先EX.L"), Some(BoneRole::LeftToe));
        assert_eq!(classify_bone("足先EX.R"), Some(BoneRole::RightToe));
        assert_eq!(classify_bone("足先.L"), Some(BoneRole::LeftToe));
        assert_eq!(classify_bone("足先.R"), Some(BoneRole::RightToe));
        assert_eq!(classify_bone("足先D.L"), Some(BoneRole::LeftToe));
        assert_eq!(classify_bone("足先Ｄ.Ｒ"), Some(BoneRole::RightToe));

        for helper in [
            "_shadow_足先EX.L",
            "_dummy_足先EX.R",
            "_shadow_足先.L",
            "足先EX補助.L",
            "足先EX補助.R",
            "つま先ＩＫ.L",
        ] {
            assert_eq!(classify_bone(helper), None, "{helper} must be ignored");
        }

        let control_fk = classify_bone_match("つま先.L").expect("control toe");
        let foot_tip = classify_bone_match("足先EX.L").expect("weighted foot tip");
        assert_eq!(control_fk.role, BoneRole::LeftToe);
        assert_eq!(foot_tip.role, BoneRole::LeftToe);
        assert!(foot_tip.priority > control_fk.priority);
    }

    #[test]
    fn missing_optional_detail_bones_still_satisfy_validation() {
        let mut profile = SkeletonProfile::default();
        for role in REQUIRED_BONES {
            profile.insert(role, "placeholder");
        }
        assert!(profile.missing_required().is_empty());
        for role in [
            BoneRole::LeftShoulder,
            BoneRole::RightShoulder,
            BoneRole::LeftThumb1,
            BoneRole::RightPinky3,
            BoneRole::LeftToe,
            BoneRole::RightToe,
        ] {
            assert!(!profile.contains(role));
        }
        assert_eq!(REQUIRED_BONES.len(), 6);
        for role in BoneRole::ALL {
            assert_eq!(role.is_core(), CORE_BONES.contains(&role));
        }
        assert_eq!(CORE_BONES.len(), 17);
        assert_eq!(BoneRole::ALL.len(), 51);
    }
}
