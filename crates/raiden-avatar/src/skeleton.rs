//! Canonical humanoid bone roles used by the demonstration rig.
//!
//! Third-party `.glb` files rarely share one naming convention. Instead of
//! requiring an exact skeleton, the loader maps Mixamo, Blender and common
//! DCC names onto a small set of roles. The app only animates roles that were
//! found, and the loader rejects files that are missing the bones needed to
//! perform a squat.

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

/// Maps a raw glTF node name onto a canonical role.
///
/// Recognised families include Mixamo (`mixamorig:LeftUpLeg`), Blender
/// (`thigh.L`, `shin.L`), and common exports (`LeftUpperArm`, `RightCalf`).
/// Unrelated mesh and prop nodes return `None`.
pub fn classify_bone(raw: &str) -> Option<BoneRole> {
    let name = normalize(raw);
    if name.is_empty() {
        return None;
    }

    // Centre bones first. Blender and Mixamo sometimes add numeric suffixes.
    let stem = name.trim_end_matches(|character: char| character.is_ascii_digit());
    match stem {
        "hips" | "hip" | "pelvis" => return Some(BoneRole::Hips),
        "spine" | "spine1" => return Some(BoneRole::Spine),
        "chest" | "upperchest" | "spine2" | "spine3" => return Some(BoneRole::Chest),
        "neck" => return Some(BoneRole::Neck),
        "head" => return Some(BoneRole::Head),
        _ => {}
    }

    // Try every prefix/suffix spelling before accepting a side, so names like
    // Blender's "leg.L" are not mistaken for an "l" prefix.
    for (side, rest) in side_candidates(stem) {
        let rest = rest.trim_end_matches(|character: char| character.is_ascii_digit());
        if let Some(role) = role_for_side(side, rest) {
            return Some(role);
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

fn role_for_side(side: Side, rest: &str) -> Option<BoneRole> {
    let left = side == Side::Left;
    match rest {
        // Match "forearm"/"lowerarm" before the generic arm pattern.
        "forearm" | "lowerarm" | "loarm" => Some(if left {
            BoneRole::LeftForeArm
        } else {
            BoneRole::RightForeArm
        }),
        "upperarm" | "arm" | "uparm" => Some(if left {
            BoneRole::LeftUpperArm
        } else {
            BoneRole::RightUpperArm
        }),
        "hand" | "wrist" => Some(if left {
            BoneRole::LeftHand
        } else {
            BoneRole::RightHand
        }),
        // Mixamo calls the thigh "UpLeg" and the shin "Leg".
        "upleg" | "upperleg" | "thigh" => Some(if left {
            BoneRole::LeftThigh
        } else {
            BoneRole::RightThigh
        }),
        "leg" | "shin" | "calf" | "lowerleg" | "lowleg" => Some(if left {
            BoneRole::LeftShin
        } else {
            BoneRole::RightShin
        }),
        "foot" | "ankle" => Some(if left {
            BoneRole::LeftFoot
        } else {
            BoneRole::RightFoot
        }),
        _ => None,
    }
}

/// Lower-cases, keeps alphanumerics, and removes exporter prefixes.
fn normalize(raw: &str) -> String {
    let lower = raw.to_lowercase();
    let tail = lower.rsplit([':', '|']).next().unwrap_or(&lower);
    let mut name: String = tail
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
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
    name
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
}
