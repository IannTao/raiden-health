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
/// Only the five roles in [`REQUIRED_BONES`] are mandatory. Optional roles are
/// used when present so external characters keep their arms and feet attached
/// to the same motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoneRole {
    Hips,
    Spine,
    Chest,
    Neck,
    Head,
    LeftUpperArm,
    LeftForeArm,
    LeftHand,
    RightUpperArm,
    RightForeArm,
    RightHand,
    LeftThigh,
    LeftShin,
    LeftFoot,
    RightThigh,
    RightShin,
    RightFoot,
}

impl BoneRole {
    /// Every role the runtime knows how to animate.
    pub const ALL: [Self; 17] = [
        Self::Hips,
        Self::Spine,
        Self::Chest,
        Self::Neck,
        Self::Head,
        Self::LeftUpperArm,
        Self::LeftForeArm,
        Self::LeftHand,
        Self::RightUpperArm,
        Self::RightForeArm,
        Self::RightHand,
        Self::LeftThigh,
        Self::LeftShin,
        Self::LeftFoot,
        Self::RightThigh,
        Self::RightShin,
        Self::RightFoot,
    ];

    /// Chinese label used in validation messages.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hips => "髋部",
            Self::Spine => "脊柱",
            Self::Chest => "胸部",
            Self::Neck => "颈部",
            Self::Head => "头部",
            Self::LeftUpperArm => "左上臂",
            Self::LeftForeArm => "左前臂",
            Self::LeftHand => "左手",
            Self::RightUpperArm => "右上臂",
            Self::RightForeArm => "右前臂",
            Self::RightHand => "右手",
            Self::LeftThigh => "左大腿",
            Self::LeftShin => "左小腿",
            Self::LeftFoot => "左脚",
            Self::RightThigh => "右大腿",
            Self::RightShin => "右小腿",
            Self::RightFoot => "右脚",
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
        "forearm" | "lowerarm" | "loarm" => arm(BoneRole::LeftForeArm, BoneRole::RightForeArm),
        "upperarm" | "arm" | "uparm" => arm(BoneRole::LeftUpperArm, BoneRole::RightUpperArm),
        "hand" | "wrist" => arm(BoneRole::LeftHand, BoneRole::RightHand),
        // Mixamo calls the thigh "UpLeg" and the shin "Leg".
        "upleg" | "upperleg" | "thigh" => arm(BoneRole::LeftThigh, BoneRole::RightThigh),
        "leg" | "shin" | "calf" | "lowerleg" | "lowleg" => {
            arm(BoneRole::LeftShin, BoneRole::RightShin)
        }
        "foot" | "ankle" => arm(BoneRole::LeftFoot, BoneRole::RightFoot),
        _ => None,
    }
}

/// MMD Japanese limb names. `D` variants are the deform bones that actually
/// carry skin weights in MMD exports, so they outrank the FK control bones.
fn mmd_side_role(side: Side, rest: &str) -> Option<(BoneRole, u8)> {
    let left = side == Side::Left;
    let (left_role, right_role, priority) = match rest {
        "腕" => (BoneRole::LeftUpperArm, BoneRole::RightUpperArm, 2),
        "ひじ" => (BoneRole::LeftForeArm, BoneRole::RightForeArm, 2),
        "手首" => (BoneRole::LeftHand, BoneRole::RightHand, 2),
        "足" => (BoneRole::LeftThigh, BoneRole::RightThigh, 2),
        "足d" => (BoneRole::LeftThigh, BoneRole::RightThigh, 3),
        "ひざ" => (BoneRole::LeftShin, BoneRole::RightShin, 2),
        "ひざd" => (BoneRole::LeftShin, BoneRole::RightShin, 3),
        "足首" => (BoneRole::LeftFoot, BoneRole::RightFoot, 2),
        "足首d" => (BoneRole::LeftFoot, BoneRole::RightFoot, 3),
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
        assert_eq!(classify_bone("LeftShoulder"), None);
        assert_eq!(classify_bone("mixamorig:LeftToeBase"), None);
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
        assert_eq!(classify_bone("DEF-toe.L"), None);
        assert_eq!(classify_bone("DEF-shoulder.L"), None);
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
            "ORG-upper_arm.L",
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
}
