//! Shared exercise abstraction for raiden-health.
//!
//! This crate is the single seam every exercise flows through: a stable
//! [`ExerciseId`], a compile-time metadata registry ([`ExerciseSpec`]), the
//! [`ExerciseAnalyzer`] trait and the generic three-metric set summary
//! ([`SetSummary`]). It deliberately depends only on
//! `raiden_pose::keypoint::{Pose, KeypointKind}` data: no Bevy, no file
//! system, no system clock and no window/render types, so every analyzer can
//! be driven headlessly from a timestamped keypoint sequence in `cargo test`.
//!
//! The goblet squat analyzer lives in `raiden-squat`; the biceps curl,
//! standing-press, reverse-lunge and lateral-raise analyzers live in
//! [`biceps_curl`], [`standing_press`], [`reverse_lunge`] and
//! [`lateral_raise`] here. Every V1 exercise now has a deterministic analyzer.
//!
//! Deviation from the ADR-0009 sketch, recorded in ADR-0009: there is no
//! `PoseFrame` wrapper type in the codebase, so the trait keeps the exact
//! input shape the squat analyzer already used —
//! `push_frame(timestamp, pose: Option<&Pose>)` — to preserve determinism and
//! behaviour bit-for-bit. Generic events mirror the squat events one-to-one.

use std::fmt;
use std::time::Duration;

use raiden_pose::keypoint::Pose;

pub mod biceps_curl;
pub mod custom;
pub mod generic;
pub mod lateral_raise;
pub mod reverse_lunge;
pub mod standing_press;

pub use custom::CustomExercise;

/// Prefix that marks a locally imported custom exercise id in persisted data.
pub const CUSTOM_EXERCISE_ID_PREFIX: &str = "custom:";
/// Longest accepted slug for a local custom exercise directory and id.
pub const CUSTOM_EXERCISE_SLUG_MAX: usize = 48;
/// Maximum bytes of a serialized custom id (`custom:` + slug).
pub const CUSTOM_EXERCISE_ID_MAX: usize =
    CUSTOM_EXERCISE_ID_PREFIX.len() + CUSTOM_EXERCISE_SLUG_MAX;

/// Validated slug of a local custom exercise, stored inline so [`ExerciseId`]
/// stays a small `Copy` value across plans, history and UI snapshots.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CustomExerciseId {
    bytes: [u8; CUSTOM_EXERCISE_ID_MAX],
    len: u8,
}

impl CustomExerciseId {
    /// Builds an inline custom id from a validated slug.
    pub fn from_slug(slug: &str) -> Option<Self> {
        if !valid_custom_slug(slug) {
            return None;
        }
        let full_len = CUSTOM_EXERCISE_ID_PREFIX.len() + slug.len();
        if full_len > CUSTOM_EXERCISE_ID_MAX {
            return None;
        }
        let mut bytes = [0u8; CUSTOM_EXERCISE_ID_MAX];
        bytes[..CUSTOM_EXERCISE_ID_PREFIX.len()]
            .copy_from_slice(CUSTOM_EXERCISE_ID_PREFIX.as_bytes());
        bytes[CUSTOM_EXERCISE_ID_PREFIX.len()..full_len].copy_from_slice(slug.as_bytes());
        Some(Self {
            bytes,
            len: full_len as u8,
        })
    }

    /// Stable serialized form, e.g. `custom:my_move`.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }

    /// Slug after the prefix, matching the local directory name.
    pub fn slug(&self) -> &str {
        self.as_str()
            .strip_prefix(CUSTOM_EXERCISE_ID_PREFIX)
            .unwrap_or("")
    }

    const fn placeholder() -> Self {
        let source = b"custom:__custom__";
        let mut bytes = [0u8; CUSTOM_EXERCISE_ID_MAX];
        let mut index = 0;
        while index < source.len() {
            bytes[index] = source[index];
            index += 1;
        }
        Self {
            bytes,
            len: source.len() as u8,
        }
    }
}

impl fmt::Debug for CustomExerciseId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Whether `slug` is safe as one directory name under `custom-exercises\`.
pub fn valid_custom_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= CUSTOM_EXERCISE_SLUG_MAX
        && slug.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

/// Stable exercise identifier. Written to plans/history in later schema
/// versions, so the string form must never change or be reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExerciseId {
    /// 哑铃高脚杯深蹲 — the only exercise with an analyzer in #22.
    GobletSquat,
    /// 哑铃反向箭步蹲 — metadata only in #22.
    ReverseLunge,
    /// 站姿哑铃推举 — metadata only in #22.
    StandingPress,
    /// 哑铃弯举 — metadata only in #22.
    BicepsCurl,
    /// 哑铃侧平举 — metadata only in #22.
    LateralRaise,
    /// A locally imported custom exercise (`custom:<slug>`).
    Custom(CustomExerciseId),
}

impl ExerciseId {
    /// All five V1 exercise ids, in registry order.
    pub const ALL: [Self; 5] = [
        Self::GobletSquat,
        Self::ReverseLunge,
        Self::StandingPress,
        Self::BicepsCurl,
        Self::LateralRaise,
    ];

    /// Builds a custom exercise id from its validated directory slug.
    pub fn custom(slug: &str) -> Option<Self> {
        CustomExerciseId::from_slug(slug).map(Self::Custom)
    }

    /// Whether this id refers to a locally stored custom exercise.
    pub const fn is_custom(self) -> bool {
        matches!(self, Self::Custom(_))
    }

    /// Slug of a custom id (`custom:<slug>` → `<slug>`), or `None` for a
    /// built-in exercise.
    pub fn custom_slug(&self) -> Option<&str> {
        match self {
            Self::Custom(id) => Some(id.slug()),
            _ => None,
        }
    }

    /// Stable snake-case id, e.g. `goblet_squat`, or `custom:<slug>`.
    pub fn as_str(&self) -> &str {
        match self {
            Self::GobletSquat => "goblet_squat",
            Self::ReverseLunge => "reverse_lunge",
            Self::StandingPress => "standing_press",
            Self::BicepsCurl => "biceps_curl",
            Self::LateralRaise => "lateral_raise",
            Self::Custom(id) => id.as_str(),
        }
    }

    /// Parses a stable id string. Unknown ids return `None` so corrupted
    /// persisted data can be dropped instead of panicking.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|id| id.as_str() == value)
            .or_else(|| {
                value
                    .strip_prefix(CUSTOM_EXERCISE_ID_PREFIX)
                    .and_then(Self::custom)
            })
    }

    /// Metadata for this exercise in the built-in registry. Custom exercises
    /// resolve to a generic metadata template; the local library owns their
    /// names, tips and clip.
    pub fn spec(self) -> &'static ExerciseSpec {
        match self {
            Self::Custom(_) => &CUSTOM_EXERCISE_SPEC,
            _ => spec_for(self).expect("every ExerciseId has a registry entry"),
        }
    }
}

/// Equipment an exercise needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Equipment {
    /// A single dumbbell.
    SingleDumbbell,
    /// A pair of dumbbells.
    PairOfDumbbells,
    /// A pair of dumbbells or a single one held at the chest; the reverse
    /// lunge is safe either way and the choice does not change the movement.
    PairOrSingleDumbbell,
    /// Body weight only.
    Bodyweight,
}

impl Equipment {
    /// Short Chinese label for exercise lists and plan hints.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::SingleDumbbell => "单只哑铃",
            Self::PairOfDumbbells => "一对哑铃",
            Self::PairOrSingleDumbbell => "一对或单只哑铃",
            Self::Bodyweight => "自重",
        }
    }
}

/// Recommended camera position. V1.0 supports front and front-oblique only;
/// side views are V1.1 (ADR-0009) and `raiden-pose` is unchanged by #22.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraPosition {
    /// Facing the camera.
    Front,
    /// Front-oblique, 30°–45°.
    FrontOblique,
}

impl CameraPosition {
    /// Short Chinese label for exercise lists and station hints.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Front => "正面",
            Self::FrontOblique => "前斜 30°–45°",
        }
    }
}

/// Default opening-demonstration strategy for an exercise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoMode {
    /// Full demonstration before the first set.
    Full,
    /// Shortened core demonstration, mainly for repeat sessions.
    Brief,
    /// Skip straight to the station check.
    Skip,
}

impl DemoMode {
    /// Short Chinese label.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Full => "完整示范",
            Self::Brief => "精简示范",
            Self::Skip => "跳过示范",
        }
    }
}

/// Safe target-rep range for one exercise, plus its default target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepRange {
    pub min: u8,
    pub max: u8,
    pub default: u8,
}

impl RepRange {
    /// Clamps a requested target into this exercise's safe range.
    pub const fn clamp(self, target: u8) -> u8 {
        if target < self.min {
            self.min
        } else if target > self.max {
            self.max
        } else {
            target
        }
    }
}

/// Whether a larger metric value is the helpful direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricDirection {
    /// Higher is better (for example depth-sufficient ratio).
    HigherIsBetter,
    /// Lower is better (for example knee-inward tendency ratio).
    LowerIsBetter,
}

impl MetricDirection {
    /// Arrow matching the direction, used next to trend text.
    pub const fn arrow(self) -> &'static str {
        match self {
            Self::HigherIsBetter => "↑",
            Self::LowerIsBetter => "↓",
        }
    }

    /// `true` when an increase is the helpful direction.
    pub const fn higher_is_better(self) -> bool {
        matches!(self, Self::HigherIsBetter)
    }
}

/// Trend-line suffixes for one metric. Each phrase is appended after
/// `"{metric name}："` and already carries its arrow, so the goblet squat
/// keeps its exact pre-refactor wording while future exercises can carry
/// their own phrases as metadata. The four future exercises use shared
/// direction-based placeholders — no demo or voice script is added in #22.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricTrendText {
    /// Fewer than two points: nothing can be compared yet.
    pub insufficient: &'static str,
    /// Moving in the helpful direction.
    pub improving: &'static str,
    /// Change inside the noise threshold.
    pub stable: &'static str,
    /// Moving away from the helpful direction.
    pub slipping: &'static str,
}

/// One of the exactly-three headline metrics of an exercise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricSpec {
    /// Chinese metric name, also used as the trend-line prefix and card title.
    pub name: &'static str,
    /// Helpful direction; trends and rendering must read it from here.
    pub direction: MetricDirection,
    /// Unit of the stored ratio value (`%` for every V1 headline metric).
    pub unit: &'static str,
    /// Gentle trend phrases for this metric (see [`MetricTrendText`]).
    pub trend: MetricTrendText,
}

/// Immutable metadata for one exercise. The registry is compile-time data;
/// adding a metadata-only exercise means adding one entry here, which must
/// not disturb the existing single-exercise flow (see tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExerciseSpec {
    /// Stable id.
    pub id: ExerciseId,
    /// Chinese display name, shared by lists, history cards and scripts.
    pub name_zh: &'static str,
    /// Target muscle group, Chinese label.
    pub muscle_group_zh: &'static str,
    /// Required equipment.
    pub equipment: Equipment,
    /// Recommended camera position.
    pub camera_position: CameraPosition,
    /// Items this exercise's V1 analyzer deliberately does not assess, shown
    /// on the 3D detail page so the user never assumes the app judges them.
    /// Empty only if an exercise genuinely has nothing to declare.
    pub not_evaluated_zh: &'static [&'static str],
    /// Rough duration of one typical single-exercise session, in minutes.
    pub typical_duration_minutes: u8,
    /// Safe target-rep range and default target.
    pub rep_range: RepRange,
    /// Default number of sets.
    pub default_sets: u8,
    /// Default rest between sets, in seconds.
    pub default_rest_seconds: u16,
    /// Whether a deterministic analyzer exists for this exercise yet.
    pub has_analyzer: bool,
    /// Default opening-demonstration strategy.
    pub default_demo_mode: DemoMode,
    /// Suggested seconds for one complete repetition, used by the rhythm
    /// companion window (#27). Rendering-only metadata: the analyzer never
    /// reads it and no counting rule depends on it.
    pub tempo_seconds: u8,
    /// Exactly three headline metrics, in display/trend order.
    pub metrics: [MetricSpec; 3],
}

/// 哑铃高脚杯深蹲 metadata. Metric names match the pre-refactor UI labels
/// (下蹲深度 / 膝盖方向 / 下 / 上节奏) and the trend phrases reproduce the
/// exact MVP-7 lines, so behaviour and wording are unchanged by #22.
pub const GOBLET_SQUAT_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::GobletSquat,
    name_zh: "哑铃高脚杯深蹲",
    muscle_group_zh: "下肢",
    equipment: Equipment::SingleDumbbell,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &["躯干后仰", "侧面膝踝角度"],
    typical_duration_minutes: 6,
    rep_range: RepRange {
        min: 8,
        max: 12,
        default: 10,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: true,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 4,
    metrics: [
        MetricSpec {
            name: "下蹲深度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "逐步更充分 ↑",
                stable: "整体比较稳定 →",
                slipping: "略有回落，下次可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "膝盖方向",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "向内靠拢的倾向在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "向内靠拢的倾向略有增加，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "下 / 上节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "下放偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "下放偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// 哑铃反向箭步蹲 metadata. #43 delivers the analyzer, the procedural 3D
/// demonstration and the narration. The three headline metrics are the
/// front-leg bend depth, the front-knee inward tendency and the down-up tempo;
/// the front / front-oblique camera cannot see torso lean or how high the rear
/// knee stays, so the detail page declares those as not assessed.
pub const REVERSE_LUNGE_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::ReverseLunge,
    name_zh: "哑铃反向箭步蹲",
    muscle_group_zh: "股四头肌与臀大肌",
    equipment: Equipment::PairOrSingleDumbbell,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &[
        "躯干前倾",
        "后腿膝盖离地高度",
        "撤步方向（向后还是向前）",
        "侧视角下的膝踝角度",
    ],
    typical_duration_minutes: 6,
    rep_range: RepRange {
        min: 8,
        max: 12,
        default: 10,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: true,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 4,
    metrics: [
        MetricSpec {
            name: "前腿屈膝深度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "前腿弯曲得越来越充分 ↑",
                stable: "整体比较稳定 →",
                slipping: "深度略有回落，下次可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "前膝内扣倾向",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "前膝向内靠的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "前膝向内靠的情况略有增加，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "下-上节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "下蹲偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "下蹲偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// 站姿哑铃推举 metadata. #42 delivers the analyzer, 3D demo and narration;
/// the front camera can see both wrists, so the three headline metrics are
/// reach, left/right height symmetry and tempo. Torso lean-back is explicitly
/// not assessed and the detail page declares it.
pub const STANDING_PRESS_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::StandingPress,
    name_zh: "站姿哑铃推举",
    muscle_group_zh: "三角肌前束与肱三头肌",
    equipment: Equipment::PairOfDumbbells,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &["躯干后仰", "手腕角度"],
    typical_duration_minutes: 6,
    rep_range: RepRange {
        min: 8,
        max: 12,
        default: 10,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: true,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 3,
    metrics: [
        MetricSpec {
            name: "推举幅度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "推举高度在逐步提高 ↑",
                stable: "整体比较稳定 →",
                slipping: "略有回落，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "左右高度对称度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "左右两侧越来越接近 ↑",
                stable: "整体比较稳定 →",
                slipping: "左右高度差异略有增加，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "上-下节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "节奏偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "节奏偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// 哑铃弯举 metadata. #40 delivers the analyzer, 3D demo and narration; the
/// product card follows the issue's single-dumbbell口径 (one arm at a time)
/// even though the reference benchmark happens to show both arms together.
pub const BICEPS_CURL_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::BicepsCurl,
    name_zh: "哑铃弯举",
    muscle_group_zh: "肱二头肌",
    equipment: Equipment::SingleDumbbell,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &["躯干摆动", "手腕翻转角度"],
    typical_duration_minutes: 5,
    rep_range: RepRange {
        min: 8,
        max: 15,
        default: 10,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: true,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 3,
    metrics: [
        MetricSpec {
            name: "幅度完整度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "逐步更完整 ↑",
                stable: "整体比较稳定 →",
                slipping: "略有回落，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "上臂前移漂移",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "上臂前移的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "上臂前移的情况略有增加，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "上-下节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "节奏偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "节奏偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// 哑铃侧平举 metadata. #41 delivers the analyzer, procedural 3D
/// demonstration and narration. The three headline metrics are the raise
/// height, the shoulder-elevation (shrug) tendency and the up-down tempo; the
/// front / front-oblique camera cannot see torso swing or momentum, so the
/// detail page declares those as not assessed.
pub const LATERAL_RAISE_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::LateralRaise,
    name_zh: "哑铃侧平举",
    muscle_group_zh: "三角肌中束",
    equipment: Equipment::PairOfDumbbells,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &["躯干代偿（摆动 / 借力）", "手臂旋转角度", "手腕角度"],
    typical_duration_minutes: 5,
    rep_range: RepRange {
        min: 10,
        max: 15,
        default: 12,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: true,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 3,
    metrics: [
        MetricSpec {
            name: "抬臂高度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "抬臂高度在逐步提高 ↑",
                stable: "整体比较稳定 →",
                slipping: "抬臂高度略有回落，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "耸肩倾向",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "耸肩的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "耸肩的情况略有增加，可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "上-下节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "数据还少，暂时看不出变化 –",
                improving: "节奏偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "节奏偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// Generic metadata template for locally imported custom exercises. Their
/// real name, default sets/reps, tips and clip live in the local custom
/// exercise library; this template only lets shared plan/history/quick-start
/// code stay total without touching the five built-in registry entries.
pub const CUSTOM_EXERCISE_SPEC: ExerciseSpec = ExerciseSpec {
    id: ExerciseId::Custom(CustomExerciseId::placeholder()),
    name_zh: "自定义动作",
    muscle_group_zh: "本地自定义动作",
    equipment: Equipment::Bodyweight,
    camera_position: CameraPosition::Front,
    not_evaluated_zh: &["姿态质量指标"],
    typical_duration_minutes: 5,
    rep_range: RepRange {
        min: 1,
        max: 99,
        default: 10,
    },
    default_sets: 3,
    default_rest_seconds: 60,
    has_analyzer: false,
    default_demo_mode: DemoMode::Full,
    tempo_seconds: 3,
    metrics: [
        MetricSpec {
            name: "动作幅度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "逐步更充分 ↑",
                stable: "整体比较稳定 →",
                slipping: "略有回落，下次可以多留意 ↓",
            },
        },
        MetricSpec {
            name: "动作贴合度",
            direction: MetricDirection::HigherIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "起落越来越贴合示范曲线 ↑",
                stable: "整体比较稳定 →",
                slipping: "略有偏离，下次可以跟着示范的起落节奏 ↓",
            },
        },
        MetricSpec {
            name: "上-下节奏",
            direction: MetricDirection::LowerIsBetter,
            unit: "%",
            trend: MetricTrendText {
                insufficient: "组数还少，暂时看不出变化 –",
                improving: "节奏偏快的情况在减少 ↑",
                stable: "整体比较稳定 →",
                slipping: "节奏偏快的情况略有增加，可以试着放慢 ↓",
            },
        },
    ],
};

/// Built-in registry: one entry per V1 exercise, in [`ExerciseId::ALL`]
/// order. Only the goblet squat has an analyzer in #22.
pub const ALL_SPECS: &[ExerciseSpec] = &[
    GOBLET_SQUAT_SPEC,
    REVERSE_LUNGE_SPEC,
    STANDING_PRESS_SPEC,
    BICEPS_CURL_SPEC,
    LATERAL_RAISE_SPEC,
];

/// Every built-in exercise spec, in registry order.
pub fn all_specs() -> &'static [ExerciseSpec] {
    ALL_SPECS
}

/// Looks up one exercise in an arbitrary registry slice. Taking the slice as
/// a parameter is what makes the registry extensible: callers and tests can
/// pass a registry with an extra metadata-only entry without touching the
/// built-in table or the single-exercise flow.
pub fn find_spec(specs: &[ExerciseSpec], id: ExerciseId) -> Option<&ExerciseSpec> {
    specs.iter().find(|spec| spec.id == id)
}

/// Metadata for `id` in the built-in registry, if present.
pub fn spec_for(id: ExerciseId) -> Option<&'static ExerciseSpec> {
    find_spec(ALL_SPECS, id)
}

/// Why a set ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetEndReason {
    /// The configured target rep count was reached.
    TargetReached,
    /// The user pressed "结束本组" (or the set was finished manually).
    Manual,
}

/// One headline metric value for a finished set. For every V1 exercise the
/// stored [`Self::value`] is a ratio in `0.0..=1.0` (displayed as `%`);
/// name, helpful direction and unit come from the matching [`MetricSpec`]
/// in [`ExerciseSpec::metrics`], in the same index order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricValue {
    pub value: f32,
}

/// Generic post-set summary shared by every exercise. This is the up-moved
/// form of the squat set summary: squat-specific detail (depth counts,
/// knee/ankle ratios, per-rep records) stays inside `raiden-squat` and is
/// converted into this shape by its [`ExerciseAnalyzer`] implementation.
#[derive(Debug, Clone, PartialEq)]
pub struct SetSummary {
    /// Exercise this summary belongs to; metrics are only comparable
    /// within the same exercise.
    pub exercise_id: ExerciseId,
    /// Counted effective reps.
    pub reps: u8,
    /// Target reps for the set.
    pub target_reps: u8,
    /// How the set ended.
    pub reason: SetEndReason,
    /// Completed cycles, counted and discarded (drives live cues).
    pub attempts: u32,
    /// Exactly three headline metric values, in [`ExerciseSpec::metrics`]
    /// order.
    pub metrics: [MetricValue; 3],
    /// Mean phase durations in seconds: `[lowering, raising]` for the goblet
    /// squat. Kept generic (every V1 exercise has a down/up rhythm metric)
    /// so existing tempo wording survives the refactor without a squat
    /// dependency in history/rendering.
    pub average_phase_seconds: [f32; 2],
    /// Exactly three gentle suggestions, one per headline metric, in the
    /// same order as [`Self::metrics`].
    pub advice: [String; 3],
}

/// One counted effective rep, generic view. Exercise-specific per-rep detail
/// stays in the implementing analyzer crate.
#[derive(Debug, Clone, PartialEq)]
pub struct RepRecord {
    /// 1-based rep number inside the set.
    pub index: u8,
    /// Timestamp at which the cycle completed.
    pub completed_at: Duration,
}

/// One completed cycle, counted or not, generic view. [`Self::issues`] is
/// indexed by [`ExerciseSpec::metrics`] order: `issues[i]` means metric `i`
/// flagged this cycle (for the goblet squat: depth insufficient, knee
/// inward, descent too fast). The app maps those positions to the existing
/// `raiden-cue` issues; the arbitration contract itself is #28's scope and
/// is unchanged here.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptRecord {
    /// 1-based completed-cycle number inside the set.
    pub index: u32,
    /// Whether the cycle became an effective rep.
    pub counted: bool,
    /// Per-metric issue flags, in spec metric order.
    pub issues: [bool; 3],
    /// Timestamp at which the cycle completed.
    pub completed_at: Duration,
}

/// Events emitted by [`ExerciseAnalyzer::push_frame`].
#[derive(Debug, Clone, PartialEq)]
pub enum ExerciseEvent {
    /// One effective rep was counted.
    Rep(RepRecord),
    /// One cycle finished. Always emitted before a matching [`Self::Rep`].
    Attempt(AttemptRecord),
    /// Required keypoints were missing too long; counting is paused and
    /// `guidance` is the single station-guidance line for the episode.
    Paused { guidance: String },
    /// Required keypoints are visible again; counting resumes.
    Resumed,
    /// The set ended, automatically or manually.
    SetEnded(SetSummary),
}

/// Deterministic analyzer shared by every exercise: feed timestamped frames,
/// consume generic events, finish the set. Implementations must not read a
/// system clock, a random source or a render frame rate. Thresholds,
/// smoothing and the state machine stay inside each implementation.
pub trait ExerciseAnalyzer: Send + Sync {
    /// Metadata of the exercise this analyzer implements.
    fn spec(&self) -> &'static ExerciseSpec;

    /// Exercise id, derived from [`Self::spec`].
    fn exercise_id(&self) -> ExerciseId {
        self.spec().id
    }

    /// Feeds one timestamped frame. `timestamp` must come from the
    /// capture/replay stream, never from a call-site system clock. `None`
    /// means the pipeline found no body in this frame.
    fn push_frame(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<ExerciseEvent>;

    /// Ends the current set now and returns its generic summary. Every
    /// implementation is expected to make repeated calls return the same
    /// summary, mirroring the squat analyzer's manual-end contract.
    fn finish_set(&mut self) -> SetSummary;

    /// Discards the in-progress cycle without touching counted reps
    /// (manual pause/resume). The paused interval must never be backfilled.
    fn interrupt(&mut self);

    /// Clears the current set so it can be redone from a fresh baseline.
    fn reset_set(&mut self);

    /// Counted effective reps so far in the current set (HUD counter).
    fn counted_reps(&self) -> u8;

    /// Completed cycles so far, counted and discarded.
    fn attempts(&self) -> u32;

    /// Current amplitude progress for the HUD (goblet squat: normalised hip
    /// depth, `0.0` standing). Generic so the workout screen needs no
    /// per-exercise geometry.
    fn amplitude(&self) -> f32;

    /// Minimum keypoint confidence the implementation counts as visible.
    /// The workout screen uses it for full-body-loss marking, matching the
    /// analyzer's own visibility rule.
    fn visibility_threshold(&self) -> f32;

    /// Whether the keypoints this exercise needs are visible in `pose`.
    ///
    /// The default keeps the full-body station rule. Exercises whose counting
    /// only needs an upper-body view (for example the biceps curl) override it
    /// so a close-up frame does not trigger a false full-body-lost cue, while
    /// the station self-check keeps its own full-body requirement.
    fn body_visible(&self, pose: &Pose) -> bool {
        pose.visible_required(self.visibility_threshold())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_their_stable_strings() {
        assert_eq!(ExerciseId::GobletSquat.as_str(), "goblet_squat");
        for id in ExerciseId::ALL {
            assert_eq!(ExerciseId::parse(id.as_str()), Some(id));
        }
        assert_eq!(ExerciseId::parse("unknown_exercise"), None);
        assert_eq!(ExerciseId::parse(""), None);
    }

    #[test]
    fn registry_has_one_entry_per_v1_exercise_in_id_order() {
        assert_eq!(ALL_SPECS.len(), 5);
        assert_eq!(ExerciseId::ALL.len(), 5);
        for (id, spec) in ExerciseId::ALL.iter().zip(ALL_SPECS.iter()) {
            assert_eq!(spec.id, *id);
            assert!(!spec.name_zh.is_empty());
            assert!(!spec.muscle_group_zh.is_empty());
            assert_eq!(
                spec.metrics.len(),
                3,
                "{} needs exactly three metrics",
                spec.id.as_str()
            );
            for metric in &spec.metrics {
                assert!(!metric.name.is_empty());
                assert!(!metric.unit.is_empty());
            }
            assert!(
                !spec.not_evaluated_zh.is_empty(),
                "{} must declare what it does not assess",
                spec.id.as_str()
            );
            assert!(spec.rep_range.min <= spec.rep_range.default);
            assert!(spec.rep_range.default <= spec.rep_range.max);
            assert_eq!(spec.default_sets, 3);
            assert_eq!(spec.default_rest_seconds, 60);
            assert!(
                (2..=6).contains(&spec.tempo_seconds),
                "{} needs a plausible suggested tempo",
                spec.id.as_str()
            );
        }
        // Unique ids: the registry must never alias two exercises.
        for (index, spec) in ALL_SPECS.iter().enumerate() {
            assert!(
                ALL_SPECS[index + 1..]
                    .iter()
                    .all(|other| other.id != spec.id)
            );
        }
    }

    #[test]
    fn goblet_squat_spec_matches_the_existing_product_values() {
        let spec = ExerciseId::GobletSquat.spec();
        assert_eq!(spec.name_zh, "哑铃高脚杯深蹲");
        assert_eq!(spec.equipment, Equipment::SingleDumbbell);
        assert_eq!(spec.equipment.label_zh(), "单只哑铃");
        assert_eq!(
            spec.rep_range,
            RepRange {
                min: 8,
                max: 12,
                default: 10
            }
        );
        assert!(spec.has_analyzer);
        assert_eq!(spec.default_demo_mode, DemoMode::Full);
        assert_eq!(
            spec.tempo_seconds, 4,
            "the goblet squat companion keeps the 4-second demonstration cycle"
        );
        let names: Vec<&str> = spec.metrics.iter().map(|metric| metric.name).collect();
        assert_eq!(names, ["下蹲深度", "膝盖方向", "下 / 上节奏"]);
        assert_eq!(spec.metrics[0].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[1].direction, MetricDirection::LowerIsBetter);
        assert_eq!(spec.metrics[2].direction, MetricDirection::LowerIsBetter);
        assert!(spec.metrics.iter().all(|metric| metric.unit == "%"));
        assert!(
            spec.not_evaluated_zh.contains(&"躯干后仰"),
            "the detail page must declare that torso lean-back is not assessed"
        );
        assert_eq!(spec.rep_range.clamp(2), 8);
        assert_eq!(spec.rep_range.clamp(30), 12);
        assert_eq!(spec.rep_range.clamp(10), 10);
    }

    #[test]
    fn biceps_curl_spec_matches_the_issue_40_product_values() {
        let spec = ExerciseId::BicepsCurl.spec();
        assert_eq!(spec.name_zh, "哑铃弯举");
        assert_eq!(spec.muscle_group_zh, "肱二头肌");
        assert_eq!(spec.equipment, Equipment::SingleDumbbell);
        assert_eq!(
            spec.rep_range,
            RepRange {
                min: 8,
                max: 15,
                default: 10
            }
        );
        assert_eq!(spec.default_sets, 3);
        assert_eq!(spec.default_rest_seconds, 60);
        assert_eq!(spec.rep_range.clamp(2), 8);
        assert_eq!(spec.rep_range.clamp(20), 15);
        let names: Vec<&str> = spec.metrics.iter().map(|metric| metric.name).collect();
        assert_eq!(names, ["幅度完整度", "上臂前移漂移", "上-下节奏"]);
        assert_eq!(spec.metrics[0].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[1].direction, MetricDirection::LowerIsBetter);
        assert_eq!(spec.metrics[2].direction, MetricDirection::LowerIsBetter);
        assert!(spec.not_evaluated_zh.contains(&"躯干摆动"));
    }

    #[test]
    fn biceps_curl_analyzer_runs_through_the_shared_interface() {
        let mut analyzer: Box<dyn ExerciseAnalyzer> = biceps_curl::create_analyzer(
            spec_for(ExerciseId::BicepsCurl).unwrap().rep_range.default,
        );
        assert_eq!(analyzer.exercise_id(), ExerciseId::BicepsCurl);
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, ExerciseId::BicepsCurl);
        assert_eq!(summary.metrics.len(), 3);
    }

    #[test]
    fn standing_press_spec_matches_the_issue_42_product_values() {
        let spec = ExerciseId::StandingPress.spec();
        assert_eq!(spec.name_zh, "站姿哑铃推举");
        assert_eq!(spec.muscle_group_zh, "三角肌前束与肱三头肌");
        assert_eq!(spec.equipment, Equipment::PairOfDumbbells);
        assert_eq!(spec.camera_position, CameraPosition::Front);
        assert_eq!(
            spec.rep_range,
            RepRange {
                min: 8,
                max: 12,
                default: 10
            }
        );
        assert_eq!(spec.default_sets, 3);
        assert_eq!(spec.default_rest_seconds, 60);
        assert_eq!(spec.rep_range.clamp(2), 8);
        assert_eq!(spec.rep_range.clamp(20), 12);
        assert!(spec.has_analyzer);
        let names: Vec<&str> = spec.metrics.iter().map(|metric| metric.name).collect();
        assert_eq!(names, ["推举幅度", "左右高度对称度", "上-下节奏"]);
        assert_eq!(spec.metrics[0].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[1].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[2].direction, MetricDirection::LowerIsBetter);
        assert!(spec.not_evaluated_zh.contains(&"躯干后仰"));
    }

    #[test]
    fn standing_press_analyzer_runs_through_the_shared_interface() {
        let mut analyzer: Box<dyn ExerciseAnalyzer> = standing_press::create_analyzer(
            spec_for(ExerciseId::StandingPress)
                .unwrap()
                .rep_range
                .default,
        );
        assert_eq!(analyzer.exercise_id(), ExerciseId::StandingPress);
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, ExerciseId::StandingPress);
        assert_eq!(summary.metrics.len(), 3);
    }

    #[test]
    fn reverse_lunge_spec_matches_the_issue_43_product_values() {
        let spec = ExerciseId::ReverseLunge.spec();
        assert_eq!(spec.name_zh, "哑铃反向箭步蹲");
        assert_eq!(spec.muscle_group_zh, "股四头肌与臀大肌");
        assert_eq!(spec.equipment, Equipment::PairOrSingleDumbbell);
        assert_eq!(spec.equipment.label_zh(), "一对或单只哑铃");
        assert_eq!(spec.camera_position, CameraPosition::Front);
        assert_eq!(
            spec.rep_range,
            RepRange {
                min: 8,
                max: 12,
                default: 10
            }
        );
        assert_eq!(spec.default_sets, 3);
        assert_eq!(spec.default_rest_seconds, 60);
        assert_eq!(spec.rep_range.clamp(2), 8);
        assert_eq!(spec.rep_range.clamp(20), 12);
        assert!(spec.has_analyzer);
        assert_eq!(spec.typical_duration_minutes, 6);
        let names: Vec<&str> = spec.metrics.iter().map(|metric| metric.name).collect();
        assert_eq!(names, ["前腿屈膝深度", "前膝内扣倾向", "下-上节奏"]);
        assert_eq!(spec.metrics[0].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[1].direction, MetricDirection::LowerIsBetter);
        assert_eq!(spec.metrics[2].direction, MetricDirection::LowerIsBetter);
        for banned in ["标准", "错误", "不达标", "诊断", "治疗", "医疗"] {
            for text in [spec.name_zh, spec.muscle_group_zh]
                .into_iter()
                .chain(spec.not_evaluated_zh.iter().copied())
                .chain(spec.metrics.iter().map(|metric| metric.name))
            {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
        for item in ["躯干前倾", "后腿膝盖离地高度", "撤步方向（向后还是向前）"]
        {
            assert!(
                spec.not_evaluated_zh.contains(&item),
                "the detail page must declare that {item} is not assessed"
            );
        }
    }

    #[test]
    fn reverse_lunge_analyzer_runs_through_the_shared_interface() {
        let mut analyzer: Box<dyn ExerciseAnalyzer> = reverse_lunge::create_analyzer(
            spec_for(ExerciseId::ReverseLunge)
                .unwrap()
                .rep_range
                .default,
        );
        assert_eq!(analyzer.exercise_id(), ExerciseId::ReverseLunge);
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, ExerciseId::ReverseLunge);
        assert_eq!(summary.metrics.len(), 3);
        assert_eq!(summary.target_reps, 10);
    }

    #[test]
    fn all_five_v1_exercises_have_analyzers_after_issue_41() {
        for id in ExerciseId::ALL {
            assert!(
                id.spec().has_analyzer,
                "#41 closes the registry gap for {}",
                id.as_str()
            );
        }
        assert!(
            ExerciseId::LateralRaise.spec().has_analyzer,
            "#41 delivers the lateral-raise analyzer"
        );
        assert_eq!(spec_for(ExerciseId::BicepsCurl).unwrap().rep_range.min, 8);
        assert_eq!(spec_for(ExerciseId::BicepsCurl).unwrap().rep_range.max, 15);
        assert_eq!(
            spec_for(ExerciseId::BicepsCurl).unwrap().muscle_group_zh,
            "肱二头肌"
        );
        assert_eq!(
            spec_for(ExerciseId::BicepsCurl).unwrap().equipment,
            Equipment::SingleDumbbell
        );
        assert_eq!(
            spec_for(ExerciseId::LateralRaise).unwrap().rep_range.min,
            10
        );
        assert_eq!(
            spec_for(ExerciseId::LateralRaise).unwrap().rep_range.max,
            15
        );
    }

    #[test]
    fn lateral_raise_spec_matches_the_issue_41_product_values() {
        let spec = ExerciseId::LateralRaise.spec();
        assert_eq!(spec.name_zh, "哑铃侧平举");
        assert_eq!(spec.muscle_group_zh, "三角肌中束");
        assert_eq!(spec.equipment, Equipment::PairOfDumbbells);
        assert_eq!(spec.equipment.label_zh(), "一对哑铃");
        assert_eq!(spec.camera_position, CameraPosition::Front);
        assert_eq!(
            spec.rep_range,
            RepRange {
                min: 10,
                max: 15,
                default: 12
            }
        );
        assert_eq!(spec.default_sets, 3);
        assert_eq!(spec.default_rest_seconds, 60);
        assert_eq!(spec.rep_range.clamp(2), 10);
        assert_eq!(spec.rep_range.clamp(20), 15);
        assert_eq!(spec.typical_duration_minutes, 5);
        assert!(spec.has_analyzer);
        let names: Vec<&str> = spec.metrics.iter().map(|metric| metric.name).collect();
        assert_eq!(names, ["抬臂高度", "耸肩倾向", "上-下节奏"]);
        assert_eq!(spec.metrics[0].direction, MetricDirection::HigherIsBetter);
        assert_eq!(spec.metrics[1].direction, MetricDirection::LowerIsBetter);
        assert_eq!(spec.metrics[2].direction, MetricDirection::LowerIsBetter);
        assert!(
            spec.not_evaluated_zh.contains(&"躯干代偿（摆动 / 借力）"),
            "the detail page must declare that torso swing is not assessed"
        );
        for banned in ["标准", "错误", "不达标", "诊断", "治疗", "医疗"] {
            for text in [spec.name_zh, spec.muscle_group_zh]
                .into_iter()
                .chain(spec.not_evaluated_zh.iter().copied())
                .chain(spec.metrics.iter().map(|metric| metric.name))
            {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }

    #[test]
    fn lateral_raise_analyzer_runs_through_the_shared_interface() {
        let mut analyzer: Box<dyn ExerciseAnalyzer> = lateral_raise::create_analyzer(
            spec_for(ExerciseId::LateralRaise)
                .unwrap()
                .rep_range
                .default,
        );
        assert_eq!(analyzer.exercise_id(), ExerciseId::LateralRaise);
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, ExerciseId::LateralRaise);
        assert_eq!(summary.metrics.len(), 3);
        assert_eq!(summary.target_reps, 12);
    }

    #[test]
    fn a_metadata_only_registry_entry_does_not_disturb_existing_lookup() {
        // Simulate "one more metadata-only action registered": a custom
        // registry slice carrying an extra spec (here reusing a future slot
        // with trial metadata) must leave goblet lookup and the built-in
        // registry untouched.
        let mut trial = LATERAL_RAISE_SPEC;
        trial.name_zh = "侧平举（元数据扩展示例）";
        trial.has_analyzer = false;
        let custom: Vec<ExerciseSpec> = vec![GOBLET_SQUAT_SPEC, trial];

        let goblet = find_spec(&custom, ExerciseId::GobletSquat).expect("goblet still found");
        assert_eq!(goblet.name_zh, "哑铃高脚杯深蹲");
        assert_eq!(goblet.metrics.len(), 3);
        assert!(goblet.has_analyzer);
        let extended = find_spec(&custom, ExerciseId::LateralRaise).expect("extension found");
        assert_eq!(extended.name_zh, "侧平举（元数据扩展示例）");
        assert!(!extended.has_analyzer);
        // The built-in registry is unchanged by constructing a custom one.
        assert_eq!(
            spec_for(ExerciseId::LateralRaise).unwrap().name_zh,
            "哑铃侧平举"
        );
        assert_eq!(all_specs().len(), 5);
    }

    /// Minimal trait consumer proving a new metadata-only exercise can plug
    /// into the shared interface unchanged: it counts every visible frame as
    /// an attempt and finishes with spec-ordered metrics.
    struct StubAnalyzer {
        spec: &'static ExerciseSpec,
        attempts: u32,
        ended: Option<SetSummary>,
    }

    impl ExerciseAnalyzer for StubAnalyzer {
        fn spec(&self) -> &'static ExerciseSpec {
            self.spec
        }

        fn push_frame(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<ExerciseEvent> {
            if pose.is_none() || self.ended.is_some() {
                return Vec::new();
            }
            self.attempts += 1;
            vec![
                ExerciseEvent::Attempt(AttemptRecord {
                    index: self.attempts,
                    counted: true,
                    issues: [false, false, false],
                    completed_at: timestamp,
                }),
                ExerciseEvent::Rep(RepRecord {
                    index: self.attempts as u8,
                    completed_at: timestamp,
                }),
            ]
        }

        fn finish_set(&mut self) -> SetSummary {
            if let Some(summary) = self.ended.clone() {
                return summary;
            }
            let summary = SetSummary {
                exercise_id: self.spec.id,
                reps: self.attempts as u8,
                target_reps: self.spec.rep_range.default,
                reason: SetEndReason::Manual,
                attempts: self.attempts,
                metrics: [MetricValue { value: 1.0 }; 3],
                average_phase_seconds: [2.0, 1.0],
                advice: [String::new(), String::new(), String::new()],
            };
            self.ended = Some(summary.clone());
            summary
        }

        fn interrupt(&mut self) {}

        fn reset_set(&mut self) {
            self.attempts = 0;
            self.ended = None;
        }

        fn counted_reps(&self) -> u8 {
            self.attempts as u8
        }

        fn attempts(&self) -> u32 {
            self.attempts
        }

        fn amplitude(&self) -> f32 {
            0.0
        }

        fn visibility_threshold(&self) -> f32 {
            0.30
        }
    }

    #[test]
    fn a_new_metadata_exercise_runs_through_the_shared_interface() {
        // A registry entry that has no production analyzer yet can still be
        // driven through the trait (here with a test stub) while goblet
        // metadata stays intact.
        let mut analyzer: Box<dyn ExerciseAnalyzer> = Box::new(StubAnalyzer {
            spec: ExerciseId::LateralRaise.spec(),
            attempts: 0,
            ended: None,
        });
        let pose = Pose::default();
        let events = analyzer.push_frame(Duration::from_millis(33), Some(&pose));
        assert_eq!(events.len(), 2);
        assert_eq!(analyzer.counted_reps(), 1);
        let summary = analyzer.finish_set();
        assert_eq!(summary.exercise_id, ExerciseId::LateralRaise);
        assert_eq!(summary.metrics.len(), 3);
        assert_eq!(summary.advice.len(), 3);
        for (value, metric) in summary.metrics.iter().zip(analyzer.spec().metrics.iter()) {
            let _ = (value, metric); // spec order consumed generically
        }
        assert_eq!(ExerciseId::GobletSquat.spec().name_zh, "哑铃高脚杯深蹲");
    }
}
