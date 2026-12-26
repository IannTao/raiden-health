//! Full-page 3D exercise detail (#31), delivered for the goblet squat.
//!
//! The 3D stage is the *same* `avatar` stage used by the opening
//! demonstration: the same character, orbit camera, drag/zoom handling and
//! [`DemoClock`] pause / 0.75x controls. This page only loops the clock and
//! adds the reading panel. The right panel renders the guide copy and the
//! per-item 「不评估」 list from [`ExerciseSpec`], so the page never claims the
//! analyser judges something it does not.
//!
//! 「直接开始单次训练」 hands the selected [`QuickStart`] to
//! [`WorkoutLaunch`]; the normal demonstration/station entry consumes it, so
//! the detail page never duplicates flow rules.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::ecs::spawn::SpawnIter;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::{TextInput, observe};

use crate::avatar::{CameraPreset, DemoClock, OrbitCamera, demo::SLOW_MOTION_RATE};
use crate::custom_exercises::CustomExercises;
use crate::exercise_catalog;
use crate::history::TrainingHistoryResource;
use crate::motion_import::{self, ImportDraft, MotionImportState};
use crate::quick_start::QuickStart;
use crate::screens::Screen;
use crate::screens::plan::PlanTab;
use crate::session::AppSession;
use crate::workout::WorkoutLaunch;
use crate::{scroll, theme, ui};
use raiden_exercise::{CustomExercise, ExerciseId, ExerciseSpec, RepRange};

const PANEL: Color = Color::srgba(0.043, 0.055, 0.071, 0.9);
const PANEL_BORDER: Color = Color::srgba(0.29, 0.34, 0.40, 0.7);

/// Back to the action list.
pub const LABEL_BACK: &str = "← 返回动作清单";
/// Secondary exit: stay on the page.
pub const LABEL_WATCH_ONLY: &str = "仅观看示范";
/// Primary exit: carry the chosen parameters into a single practice.
pub const LABEL_START: &str = "直接开始单次训练";
/// Static hint under the 3D viewport.
pub const VIEW_HINT: &str = "鼠标左键拖动旋转视角 · 滚轮缩放 · 数字键或下方按钮切换预设机位。";
/// Confirmation shown after 「仅观看示范」.
pub const WATCH_ONLY_NOTICE: &str =
    "就留在这里慢慢看。想开始的时候，点右下角的「直接开始单次训练」即可。";
/// Custom-action explanation box title and body.
pub const CUSTOM_DETAIL_TITLE: &str = "自定义动作说明";
pub const CUSTOM_DETAIL_NOTE: &str = "这个动作的动作曲线区分度不足或暂时不可用，目前以无识别伴练模式运行：不评估姿态质量，只记录完成组数、完成次数与训练时长。";
pub const CUSTOM_DETAIL_NOTE_CAMERA: &str = "这个动作来自本机自定义动作库，动作曲线可用于摄像头自动计数，并按完成幅度、起落贴合度和节奏给出温和轻提示；也可以随时切换到无识别伴练。";
/// Generic custom guide lines when the metadata tips are empty.
const CUSTOM_FALLBACK_TIPS: [&str; 2] = [
    "跟着 3D 示范熟悉这个自定义动作的整体节奏。",
    "保持均匀呼吸，按自己的节奏完成每一次。",
];
const CUSTOM_CAUTIONS: [&str; 2] = [
    "全程用自己舒适的速度，不必刻意追求很快或幅度很大。",
    "如果出现疼痛或明显不适，请立即停止并休息，不必勉强继续。",
];
const CUSTOM_STANCE: [&str; 2] = [
    "目前以无识别伴练模式运行，不需要打开摄像头。",
    "站在屏幕前 2–3 米，跟着 3D 示范按自己的节奏完成即可。",
];
const CUSTOM_STANCE_CAMERA: [&str; 2] = [
    "把摄像头放在正前方，站稳后让肩膀、髋部、膝盖和脚踝保持在画面内。",
    "跟着 3D 示范的节奏完成动作，幅度和节奏会通过实时轻提示呈现。",
];

const LABEL_PAUSE: &str = "暂停";
const LABEL_PLAY: &str = "播放";
const LABEL_SLOW: &str = "0.75x 慢放";
const LABEL_NORMAL_RATE: &str = "回到 1x";
const LABEL_RESET_VIEW: &str = "视角复位";
const DEFAULT_NOTICE: &str = "准备好了就开始；只想看看也没关系。";

/// Pointer of the goblet squat guide.
pub const KEY_POINTS: [&str; 3] = [
    "双脚约与肩同宽，脚尖自然向外，脚掌踩稳。",
    "双手捧住一只哑铃贴在胸前，肘部自然向下。",
    "吸气时髋部向后向下坐，呼气时脚掌踩稳起身。",
];
/// Gentle cautions, never absolute verdicts.
pub const CAUTIONS: [&str; 2] = [
    "蹲到自己觉得舒服、动作仍然稳定的位置就可以，不必刻意追最低点。",
    "如果膝盖或腰部出现不适，先停下来休息，不必勉强继续。",
];
/// Recommended station / camera placement.
pub const STANCE_HINTS: [&str; 2] = [
    "把摄像头放在正前方，高度大致与胸口齐平。",
    "退后 2–3 米，确认从脚踝到头部都在画面里；前斜 30°–45° 也能看清轨迹。",
];

/// Biceps-curl guide: one dumbbell, fixed elbow, forearm rotates.
pub const CURL_KEY_POINTS: [&str; 3] = [
    "单手持哑铃垂在身体一侧，双脚自然分开站稳。",
    "大臂贴住身体，肘部位置固定，前臂绕肘向上弯举。",
    "举到前臂靠近上臂后停一下，再慢慢放回起始位置。",
];
pub const CURL_CAUTIONS: [&str; 2] = [
    "全程用舒适的速度，不必追求很快或很重；肘部有不适就先停下。",
    "如果出现疼痛或明显不适，请立即停止并休息，不必勉强继续。",
];
pub const CURL_STANCE_HINTS: [&str; 2] = [
    "把摄像头放在正前方，高度大致与胸口齐平。",
    "退后 2–3 米，确认从肩膀到手腕都在画面里；前斜 30°–45° 也能看清上臂位置。",
];

/// Standing-press guide: a pair of dumbbells from shoulder height overhead.
pub const PRESS_KEY_POINTS: [&str; 3] = [
    "双脚与肩同宽站稳，一对哑铃举到肩膀两侧。",
    "收紧腹部，两侧一起把哑铃向上推起，手臂自然伸展。",
    "慢慢把哑铃放回肩膀两侧，全程保持匀速。",
];
pub const PRESS_CAUTIONS: [&str; 2] = [
    "肩膀或手腕有不适时先停下休息，不必勉强继续。",
    "如果出现疼痛或明显不适，请立即停止并休息。",
];
pub const PRESS_STANCE_HINTS: [&str; 2] = [
    "把摄像头放在正前方，高度大致与胸口齐平。",
    "退后 2–3 米，确认从肩膀到手腕都在画面里；前斜 30°–45° 也能看清两侧高度。",
];

/// Reverse-lunge guide: one leg stays in front, the other steps back.
pub const LUNGE_KEY_POINTS: [&str; 3] = [
    "双手持哑铃自然垂在身体两侧，双脚站稳。",
    "重心放在前脚，另一只脚向后撤一步，前脚踩实。",
    "重心垂直向下，前腿弯曲到比较深的位置，再慢慢站起。",
];
pub const LUNGE_CAUTIONS: [&str; 2] = [
    "先扶墙或椅子找平衡也可以，膝盖有不适就先停下休息。",
    "如果出现疼痛或明显不适，请立即停止并休息，不必勉强继续。",
];
pub const LUNGE_STANCE_HINTS: [&str; 2] = [
    "把摄像头放在正前方，高度大致与胸口齐平。",
    "退后 2–3 米，确认从头部到双脚都在画面里；前斜 30°–45° 也能看清前膝方向。",
];

/// Lateral-raise guide: a pair of dumbbells lifted out to shoulder height.
pub const RAISE_KEY_POINTS: [&str; 3] = [
    "双脚与肩同宽站稳，一对哑铃自然垂在身体两侧。",
    "肩膀放平、手臂微屈，向身体两侧把哑铃抬起来。",
    "抬到接近肩高停一下，再慢慢放回身体两侧。",
];
pub const RAISE_CAUTIONS: [&str; 2] = [
    "肩膀或手腕有不适时先停下休息，不必勉强继续。",
    "如果出现疼痛或明显不适，请立即停止并休息。",
];
pub const RAISE_STANCE_HINTS: [&str; 2] = [
    "把摄像头放在正前方，高度大致与胸口齐平。",
    "退后 2–3 米，确认从肩膀到手腕都在画面里；前斜 30°–45° 也能看清抬臂高度。",
];

/// Per-exercise reading-panel copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExerciseGuide {
    pub key_points: &'static [&'static str],
    pub cautions: &'static [&'static str],
    pub stance: &'static [&'static str],
}

/// Guide copy for `exercise`. Movements delivered after #40 add their own
/// entry here; the goblet squat remains the fallback.
pub const fn guide_for(exercise: ExerciseId) -> ExerciseGuide {
    match exercise {
        ExerciseId::BicepsCurl => ExerciseGuide {
            key_points: &CURL_KEY_POINTS,
            cautions: &CURL_CAUTIONS,
            stance: &CURL_STANCE_HINTS,
        },
        ExerciseId::StandingPress => ExerciseGuide {
            key_points: &PRESS_KEY_POINTS,
            cautions: &PRESS_CAUTIONS,
            stance: &PRESS_STANCE_HINTS,
        },
        ExerciseId::ReverseLunge => ExerciseGuide {
            key_points: &LUNGE_KEY_POINTS,
            cautions: &LUNGE_CAUTIONS,
            stance: &LUNGE_STANCE_HINTS,
        },
        ExerciseId::LateralRaise => ExerciseGuide {
            key_points: &RAISE_KEY_POINTS,
            cautions: &RAISE_CAUTIONS,
            stance: &RAISE_STANCE_HINTS,
        },
        _ => ExerciseGuide {
            key_points: &KEY_POINTS,
            cautions: &CAUTIONS,
            stance: &STANCE_HINTS,
        },
    }
}

/// Runtime selection for the detail page.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExerciseDetailState {
    /// Exercise currently shown.
    pub exercise: ExerciseId,
    /// Sets / target reps / rest chosen on this page.
    pub quick_start: QuickStart,
    /// Whether the user pressed 「仅观看示范」 on this visit.
    pub watching_only: bool,
    /// Whether the stage is previewing an unsaved external `.rmotion` draft.
    pub previewing_import: bool,
}

impl Default for ExerciseDetailState {
    fn default() -> Self {
        Self {
            exercise: ExerciseId::GobletSquat,
            quick_start: QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60),
            watching_only: false,
            previewing_import: false,
        }
    }
}

impl ExerciseDetailState {
    /// Selects the exercise opened from the action list.
    pub fn select(&mut self, exercise: ExerciseId) {
        self.exercise = exercise;
        self.quick_start = self.quick_start.with_exercise(exercise);
        self.watching_only = false;
        self.previewing_import = false;
    }

    /// Enters the external `.rmotion` preview mode on the 3D detail stage.
    pub fn begin_import_preview(&mut self) {
        self.previewing_import = true;
        self.watching_only = false;
    }

    /// Leaves external `.rmotion` preview mode.
    pub fn clear_import_preview(&mut self) {
        self.previewing_import = false;
    }

    /// Moves the set count within the quick-start range.
    pub fn adjust_sets(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_sets(delta);
    }

    /// Moves the target reps within the exercise's safe range.
    pub fn adjust_target_reps(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_target_reps(delta);
    }

    /// Moves the between-set rest on the 5-second grid.
    pub fn adjust_rest_seconds(&mut self, delta: i16) {
        self.quick_start = self.quick_start.adjust_rest_seconds(delta);
    }
}

#[derive(Component)]
struct DetailStatusText;

#[derive(Component)]
struct DetailPlayLabel;

#[derive(Component)]
struct DetailRateLabel;

#[derive(Component)]
struct DetailPresetButton(CameraPreset);

#[derive(Clone, Copy)]
enum DetailParam {
    Sets,
    Reps,
    Rest,
    Summary,
}

#[derive(Component, Clone, Copy)]
struct DetailParamValue(DetailParam);

#[derive(Clone, Copy)]
enum DetailField {
    Sets,
    Reps,
    Rest,
}

/// Editable action name for the external `.rmotion` preview draft.
#[derive(Component)]
struct ImportNameInput;

/// Marker for the dynamic preview-draft values.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum ImportValue {
    Sets,
    Reps,
    Mirror,
}

/// Marker for the inline save failure line.
#[derive(Component)]
struct ImportErrorText;

/// One preview-draft control.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum ImportAction {
    SetsMinus,
    SetsPlus,
    RepsMinus,
    RepsPlus,
    ToggleMirror,
    ConfirmSave,
    Cancel,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<ExerciseDetailState>()
        .init_resource::<DetailNotice>()
        .add_systems(
            OnEnter(Screen::ExerciseDetail),
            (prepare_detail, setup).chain(),
        )
        .add_systems(
            Update,
            (
                sync_param_texts,
                sync_status_text,
                sync_play_label,
                sync_rate_label,
                sync_preset_borders,
                sync_import_labels,
                sync_import_name_input,
                sync_import_status_text,
                number_presets,
            )
                .run_if(in_state(Screen::ExerciseDetail)),
        );
}

fn prepare_detail(
    session: Res<AppSession>,
    custom: Res<CustomExercises>,
    mut detail: ResMut<ExerciseDetailState>,
) {
    let exercise = detail.exercise;
    let rest_seconds = session.quick_start().rest_seconds();
    detail.quick_start = match custom.metadata(exercise) {
        Some(metadata) => QuickStart::new(
            exercise,
            metadata.default_sets,
            metadata.default_reps,
            rest_seconds,
        ),
        None => session.quick_start().with_exercise(exercise),
    };
    detail.watching_only = false;
}

fn detail_meta_line(exercise: ExerciseId, custom: &CustomExercises) -> String {
    match custom.metadata(exercise) {
        Some(metadata) => format!(
            "{} · 参考节拍 {} 秒 / 次 · {}",
            exercise_catalog::CUSTOM_TAG,
            metadata.tempo_seconds,
            if custom.supports_camera_counting(exercise) {
                "摄像头自动计数"
            } else {
                "无识别伴练模式"
            }
        ),
        None => {
            let spec = exercise.spec();
            format!(
                "{} · {} · 推荐机位 {}",
                spec.muscle_group_zh,
                spec.equipment.label_zh(),
                spec.camera_position.label_zh()
            )
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Bevy OnEnter setup receives one resource per page concern"
)]
fn setup(
    mut commands: Commands,
    detail: Res<ExerciseDetailState>,
    session: Res<AppSession>,
    history: Res<TrainingHistoryResource>,
    custom: Res<CustomExercises>,
    import: Res<MotionImportState>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    let import_preview = detail.previewing_import.then(|| import.draft()).flatten();

    let quick = detail.quick_start;
    let completed_runs = history.0.completed_runs(quick.exercise());
    let name = custom.name_zh(quick.exercise());
    let meta = detail_meta_line(quick.exercise(), &custom);
    let duration = if quick.exercise().is_custom() {
        format!(
            "{} · 参考节拍 {} 秒 / 次",
            exercise_catalog::CUSTOM_TAG,
            custom.tempo_seconds(quick.exercise())
        )
    } else {
        format!(
            "单次预计时长 约 {} 分钟",
            quick.exercise().spec().typical_duration_minutes
        )
    };

    commands
        .spawn((
            Node {
                width: vw(100),
                height: vh(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                padding: UiRect::all(px(18)),
                ..default()
            },
            DespawnOnExit(Screen::ExerciseDetail),
        ))
        .with_children(|root| {
            if let Some(draft) = import_preview {
                let import_meta = format!(
                    "文件 {} · {} 帧 · {:.1} FPS · 单周期 {:.2} 秒",
                    draft.source_name,
                    draft.clip.keyframes.len(),
                    draft.clip.fps,
                    draft.clip.cycle_seconds
                );
                root.spawn(import_top_bar(
                    draft.name_zh.clone(),
                    import_meta,
                    "导入预览 · 尚未保存".to_string(),
                ));
                root.spawn(Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(16),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(left_stage_column());
                    spawn_import_read_panel(row, draft);
                });
            } else {
                root.spawn(top_bar(name, meta, duration));
                root.spawn(Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(16),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(left_stage_column());
                    spawn_read_panel(row, detail.quick_start, completed_runs, &custom);
                });
            }
        });
}

fn top_bar(name: String, meta: String, duration: String) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(14),
            padding: UiRect::axes(px(18), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            (
                ui::button(LABEL_BACK, 15.0, ui::ButtonPalette::secondary(), px(168)),
                observe(
                    |_: On<PointerClick>, mut next_screen: ResMut<NextState<Screen>>| {
                        next_screen.set(Screen::Plan);
                    },
                ),
            ),
            (
                Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH · 3D 动作详情", 12.0, theme::ACCENT),
                    ui::text(name, 26.0, theme::TEXT_PRIMARY),
                    ui::text(meta, 14.0, theme::TEXT_MUTED),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::End,
                    row_gap: px(3),
                    ..default()
                },
                children![
                    ui::text(duration, 13.0, theme::TEXT_MUTED),
                    ui::text("循环示范 · 可暂停观察", 13.0, theme::ACCENT),
                ],
            ),
        ],
    )
}

fn import_top_bar(name: String, meta: String, status: String) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(14),
            padding: UiRect::axes(px(18), px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(16)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            (
                ui::button(LABEL_BACK, 15.0, ui::ButtonPalette::secondary(), px(168)),
                observe(
                    |_: On<PointerClick>,
                     mut import: ResMut<MotionImportState>,
                     mut detail: ResMut<ExerciseDetailState>,
                     mut tab: ResMut<PlanTab>,
                     mut next_screen: ResMut<NextState<Screen>>| {
                        import.cancel_draft();
                        detail.clear_import_preview();
                        *tab = PlanTab::Actions;
                        next_screen.set(Screen::Plan);
                    },
                ),
            ),
            (
                Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH · 导入动作预览", 12.0, theme::ACCENT),
                    ui::text(name, 26.0, theme::TEXT_PRIMARY),
                    ui::text(meta, 14.0, theme::TEXT_MUTED),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::End,
                    row_gap: px(3),
                    ..default()
                },
                children![
                    ui::text(status, 13.0, theme::WARNING),
                    ui::text("循环预览 · 可暂停观察", 13.0, theme::ACCENT),
                ],
            ),
        ],
    )
}

fn left_stage_column() -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            height: percent(100),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexStart,
            ..default()
        },
        children![
            (
                Node {
                    max_width: px(340),
                    padding: UiRect::axes(px(12), px(7)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(PANEL_BORDER),
                children![ui::text(VIEW_HINT, 12.0, theme::TEXT_FAINT)],
            ),
            controls_panel(),
        ],
    )
}

fn controls_panel() -> impl Bundle {
    (
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            padding: UiRect::all(px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            max_width: px(560),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(8),
                    ..default()
                },
                children![
                    (
                        ui::button_marked(
                            LABEL_PAUSE,
                            15.0,
                            ui::ButtonPalette::secondary(),
                            px(104),
                            DetailPlayLabel
                        ),
                        observe(|_: On<PointerClick>, mut timeline: ResMut<DemoClock>| {
                            timeline.0.toggle_playing();
                        },),
                    ),
                    (
                        ui::button_marked(
                            LABEL_SLOW,
                            15.0,
                            ui::ButtonPalette::secondary(),
                            px(128),
                            DetailRateLabel
                        ),
                        observe(|_: On<PointerClick>, mut timeline: ResMut<DemoClock>| {
                            let next = if timeline.0.rate() < 0.999 {
                                1.0
                            } else {
                                SLOW_MOTION_RATE
                            };
                            timeline.0.set_rate(next);
                        },),
                    ),
                    preset_button("正面视角", CameraPreset::Front),
                    preset_button("侧面视角", CameraPreset::Side),
                    preset_button("前斜 45°", CameraPreset::FrontOblique),
                    (
                        ui::button(
                            LABEL_RESET_VIEW,
                            15.0,
                            ui::ButtonPalette::secondary(),
                            px(112)
                        ),
                        observe(|_: On<PointerClick>, mut orbit: ResMut<OrbitCamera>| {
                            orbit.reset_view();
                        },),
                    ),
                ],
            ),
            (ui::text("", 12.0, theme::TEXT_FAINT), DetailStatusText,),
        ],
    )
}

fn preset_button(label: &'static str, preset: CameraPreset) -> impl Bundle {
    (
        ui::button(label, 15.0, ui::ButtonPalette::secondary(), px(112)),
        DetailPresetButton(preset),
        observe(move |_: On<PointerClick>, mut orbit: ResMut<OrbitCamera>| {
            orbit.set_preset(preset);
        }),
    )
}

fn mirror_state_label(mirrored: bool) -> String {
    if mirrored {
        "已开启 · 左右对调播放".to_string()
    } else {
        "未开启 · 按原方向播放".to_string()
    }
}

fn spawn_import_read_panel(parent: &mut ChildSpawnerCommands<'_>, draft: &ImportDraft) {
    parent
        .spawn((
            Node {
                width: px(462),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(18)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(16)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(PANEL_BORDER),
        ))
        .with_children(|panel| {
            scroll::spawn_region(
                panel,
                Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(12),
                    padding: UiRect::right(px(14)),
                    ..default()
                },
                |content| {
                    content.spawn(ui::text("导入预览与保存", 20.0, theme::TEXT_PRIMARY));
                    content.spawn(ui::paragraph(
                        motion_import::IMPORT_HINT,
                        13.0,
                        theme::TEXT_MUTED,
                    ));
                    content.spawn(ui::text(
                        format!(
                            "来源文件：{} · 关键帧 {} 帧 · {:.1} FPS · 单周期 {:.2} 秒",
                            draft.source_name,
                            draft.clip.keyframes.len(),
                            draft.clip.fps,
                            draft.clip.cycle_seconds
                        ),
                        13.0,
                        theme::TEXT_MUTED,
                    ));
                    content.spawn(ui::text("动作名称", 14.0, theme::TEXT_MUTED));
                    content.spawn((
                        Node {
                            width: percent(100),
                            min_height: px(48),
                            padding: UiRect::axes(px(12), px(10)),
                            border: UiRect::all(px(1)),
                            border_radius: BorderRadius::all(px(10)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        BorderColor::all(theme::SURFACE_BORDER),
                        TextInput,
                        EditableText::new(draft.name_zh.clone()),
                        TextFont {
                            font: crate::font::ui_font(),
                            font_size: FontSize::Px(15.0),
                            ..default()
                        },
                        TextColor(theme::TEXT_PRIMARY),
                        TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
                        ImportNameInput,
                    ));
                    content.spawn(ui::text(
                        "默认组数与每组目标次数会带入下一次单次训练；保存后仍可在本机自定义动作库中继续使用。",
                        12.5,
                        theme::TEXT_FAINT,
                    ));
                    content.spawn((
                        Node {
                            width: percent(100),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::SpaceBetween,
                            column_gap: px(8),
                            ..default()
                        },
                        children![
                            (
                                Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(0),
                                    ..default()
                                },
                                children![
                                    ui::text("默认组数", 13.0, theme::TEXT_PRIMARY),
                                    ui::text("1–5 组", 11.0, theme::TEXT_FAINT),
                                ],
                            ),
                            (
                                Node {
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    column_gap: px(6),
                                    ..default()
                                },
                                children![
                                    (
                                        ui::stepper_button("-", ui::ButtonPalette::secondary()),
                                        ImportAction::SetsMinus,
                                        observe(on_import_action),
                                    ),
                                    (
                                        ui::text(
                                            format!("{} 组", draft.default_sets),
                                            15.0,
                                            theme::ACCENT
                                        ),
                                        ImportValue::Sets,
                                    ),
                                    (
                                        ui::stepper_button("+", ui::ButtonPalette::secondary()),
                                        ImportAction::SetsPlus,
                                        observe(on_import_action),
                                    ),
                                ],
                            ),
                        ],
                    ));
                    content.spawn((
                        Node {
                            width: percent(100),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::SpaceBetween,
                            column_gap: px(8),
                            ..default()
                        },
                        children![
                            (
                                Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(0),
                                    ..default()
                                },
                                children![
                                    ui::text("每组目标次数", 13.0, theme::TEXT_PRIMARY),
                                    ui::text("范围 1–99 次", 11.0, theme::TEXT_FAINT),
                                ],
                            ),
                            (
                                Node {
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    column_gap: px(6),
                                    ..default()
                                },
                                children![
                                    (
                                        ui::stepper_button("-", ui::ButtonPalette::secondary()),
                                        ImportAction::RepsMinus,
                                        observe(on_import_action),
                                    ),
                                    (
                                        ui::text(
                                            format!("{} 次", draft.default_reps),
                                            15.0,
                                            theme::ACCENT
                                        ),
                                        ImportValue::Reps,
                                    ),
                                    (
                                        ui::stepper_button("+", ui::ButtonPalette::secondary()),
                                        ImportAction::RepsPlus,
                                        observe(on_import_action),
                                    ),
                                ],
                            ),
                        ],
                    ));
                    content.spawn((
                        Node {
                            width: percent(100),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(6),
                            padding: UiRect::all(px(12)),
                            border: UiRect::all(px(1)),
                            border_radius: BorderRadius::all(px(12)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        BorderColor::all(theme::SURFACE_BORDER),
                        children![
                            ui::text("左右镜像", 13.0, theme::TEXT_PRIMARY),
                            (
                                ui::text(
                                    mirror_state_label(draft.mirrored),
                                    13.0,
                                    theme::ACCENT
                                ),
                                ImportValue::Mirror,
                            ),
                            (
                                ui::button(
                                    "切换左右镜像",
                                    14.0,
                                    ui::ButtonPalette::secondary(),
                                    px(176)
                                ),
                                ImportAction::ToggleMirror,
                                observe(on_import_action),
                            ),
                        ],
                    ));
                    content.spawn((
                        ui::paragraph(
                            draft.save_error.clone().unwrap_or_default(),
                            13.0,
                            theme::DANGER,
                        ),
                        ImportErrorText,
                    ));
                },
            );
            panel.spawn((
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(8),
                    flex_shrink: 0.0,
                    ..default()
                },
                children![
                    (
                        ui::button(
                            "放弃导入",
                            15.0,
                            ui::ButtonPalette::secondary(),
                            percent(34)
                        ),
                        ImportAction::Cancel,
                        observe(on_import_action),
                    ),
                    (
                        ui::button(
                            "保存到自定义动作库",
                            15.0,
                            ui::ButtonPalette::primary(),
                            percent(66)
                        ),
                        ImportAction::ConfirmSave,
                        observe(on_import_action),
                    ),
                ],
            ));
        });
}

fn spawn_read_panel(
    parent: &mut ChildSpawnerCommands<'_>,
    quick: QuickStart,
    completed_runs: usize,
    custom: &CustomExercises,
) {
    let exercise = quick.exercise();
    let guide = guide_for(exercise);
    let metadata = custom.metadata(exercise);
    let camera_ready = custom.supports_camera_counting(exercise);
    let meta_line = detail_meta_line(exercise, custom);
    parent
        .spawn((
            Node {
                width: px(462),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(18)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(16)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(PANEL_BORDER),
        ))
        .with_children(|panel| {
            // The guide text scrolls independently so the 3D stage, the
            // parameter steppers and the start actions stay fixed.
            scroll::spawn_region(
                panel,
                Node {
                    width: percent(100),
                    flex_grow: 1.0,
                    min_height: px(0),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(10),
                    padding: UiRect::right(px(14)),
                    ..default()
                },
                |reading| {
                    reading.spawn(ui::text(
                        format!("{meta_line} · 累计完成次数 {completed_runs}"),
                        13.0,
                        theme::TEXT_MUTED,
                    ));
                    if let Some(metadata) = metadata {
                        reading.spawn(custom_guide_section(metadata));
                        reading.spawn(static_guide_section("温和注意点", &CUSTOM_CAUTIONS));
                        reading.spawn(static_guide_section(
                            "推荐站位示意",
                            if camera_ready {
                                &CUSTOM_STANCE_CAMERA
                            } else {
                                &CUSTOM_STANCE
                            },
                        ));
                        reading.spawn(custom_notice_box(if camera_ready {
                            CUSTOM_DETAIL_NOTE_CAMERA
                        } else {
                            CUSTOM_DETAIL_NOTE
                        }));
                    } else {
                        reading.spawn(guide_section("动作要点", guide.key_points));
                        reading.spawn(guide_section("温和注意点", guide.cautions));
                        reading.spawn(guide_section("推荐站位示意", guide.stance));
                        reading.spawn(not_evaluated_box(exercise.spec()));
                    }
                },
            );
            panel.spawn(params_section(quick, custom.rep_range(exercise)));
            let demo_only = exercise.is_custom() && !camera_ready;
            panel.spawn(action_buttons(demo_only));
        });
}

fn custom_guide_section(metadata: &CustomExercise) -> impl Bundle {
    let lines: Vec<String> = if metadata.tips_zh.is_empty() {
        CUSTOM_FALLBACK_TIPS
            .iter()
            .map(|line| (*line).to_string())
            .collect()
    } else {
        metadata.tips_zh.clone()
    };
    dynamic_guide_section("动作要点", lines)
}

fn static_guide_section(title: &'static str, lines: &'static [&'static str]) -> impl Bundle {
    let lines: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
    dynamic_guide_section(title, lines)
}

fn dynamic_guide_section(title: &'static str, lines: Vec<String>) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            ..default()
        },
        children![
            ui::text(title, 15.0, theme::ACCENT),
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    ..default()
                },
                Children::spawn(SpawnIter(lines.into_iter().map(|line| {
                    (ui::paragraph(format!("· {line}"), 13.0, theme::TEXT_MUTED),)
                }))),
            ),
        ],
    )
}

fn custom_notice_box(note: &'static str) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(3),
            padding: UiRect::all(px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::WARNING_SURFACE),
        BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
        children![
            ui::text(CUSTOM_DETAIL_TITLE, 13.0, theme::WARNING),
            ui::paragraph(note, 13.0, theme::TEXT_MUTED),
        ],
    )
}

fn guide_section(title: &'static str, lines: &'static [&'static str]) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            ..default()
        },
        children![ui::text(title, 15.0, theme::ACCENT), bullet_list(lines),],
    )
}

fn bullet_list(lines: &'static [&'static str]) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            ..default()
        },
        Children::spawn(SpawnIter(lines.iter().map(|line| {
            (ui::paragraph(format!("· {line}"), 13.0, theme::TEXT_MUTED),)
        }))),
    )
}

fn not_evaluated_box(spec: &'static ExerciseSpec) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(3),
            padding: UiRect::all(px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::WARNING_SURFACE),
        BorderColor::all(Color::srgb(0.29, 0.23, 0.13)),
        children![
            ui::text("本动作不评估的项目", 13.0, theme::WARNING),
            ui::paragraph(not_evaluated_text(spec), 13.0, theme::TEXT_MUTED),
        ],
    )
}

/// One line listing everything the analyser deliberately ignores.
pub fn not_evaluated_text(spec: &ExerciseSpec) -> String {
    format!(
        "{} 不评估：{}",
        spec.name_zh,
        spec.not_evaluated_zh.join("、")
    )
}

fn params_section(quick: QuickStart, range: RepRange) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            flex_shrink: 0.0,
            ..default()
        },
        children![
            ui::text("单次参数", 15.0, theme::ACCENT),
            (
                ui::paragraph(params_summary(quick), 13.0, theme::TEXT_MUTED),
                DetailParamValue(DetailParam::Summary),
            ),
            param_row(
                "组数",
                format!("{} 组", quick.sets()),
                "1–5 组".to_string(),
                DetailField::Sets,
                DetailParam::Sets,
            ),
            param_row(
                "每组目标次数",
                format!("{} 次", quick.target_reps()),
                format!("范围 {}–{} 次", range.min, range.max),
                DetailField::Reps,
                DetailParam::Reps,
            ),
            param_row(
                "组间休息",
                format!("{} 秒", quick.rest_seconds()),
                "60–90 秒，每次 5 秒".to_string(),
                DetailField::Rest,
                DetailParam::Rest,
            ),
        ],
    )
}

fn param_row(
    label: &'static str,
    value: String,
    range: String,
    field: DetailField,
    param: DetailParam,
) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(8),
            ..default()
        },
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(0),
                    ..default()
                },
                children![
                    ui::text(label, 13.0, theme::TEXT_PRIMARY),
                    ui::text(range, 11.0, theme::TEXT_FAINT),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(6),
                    ..default()
                },
                children![
                    step_button(field, -1),
                    (
                        ui::text(value, 15.0, theme::ACCENT),
                        DetailParamValue(param)
                    ),
                    step_button(field, 1),
                ],
            ),
        ],
    )
}

fn step_button(field: DetailField, delta: i16) -> impl Bundle {
    (
        ui::stepper_button(
            if delta < 0 { "-" } else { "+" },
            ui::ButtonPalette::secondary(),
        ),
        observe(
            move |_: On<PointerClick>, mut detail: ResMut<ExerciseDetailState>| match field {
                DetailField::Sets => detail.adjust_sets(delta),
                DetailField::Reps => detail.adjust_target_reps(delta),
                DetailField::Rest => detail.adjust_rest_seconds(delta),
            },
        ),
    )
}

fn params_summary(quick: QuickStart) -> String {
    format!(
        "{} 组 × {} 次 · 组间 {} 秒 · 预估 {}",
        quick.sets(),
        quick.target_reps(),
        quick.rest_seconds(),
        quick.estimated_duration().clock_label()
    )
}

fn action_buttons(demo_only: bool) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            column_gap: px(8),
            flex_shrink: 0.0,
            ..default()
        },
        children![
            (
                ui::button(
                    LABEL_WATCH_ONLY,
                    15.0,
                    ui::ButtonPalette::secondary(),
                    percent(49)
                ),
                observe(
                    |_: On<PointerClick>,
                     mut detail: ResMut<ExerciseDetailState>,
                     mut status: ResMut<DetailNotice>| {
                        detail.watching_only = true;
                        status.0 = WATCH_ONLY_NOTICE;
                    },
                ),
            ),
            (
                ui::button(LABEL_START, 15.0, ui::ButtonPalette::primary(), percent(49)),
                observe(
                    move |_: On<PointerClick>,
                          detail: Res<ExerciseDetailState>,
                          session: Res<AppSession>,
                          mut launch: ResMut<WorkoutLaunch>,
                          mut next_screen: ResMut<NextState<Screen>>| {
                        if demo_only {
                            launch.request_demo_only(detail.quick_start);
                        } else {
                            launch.request(detail.quick_start);
                        }
                        next_screen.set(session.workout_entry_screen());
                    },
                ),
            ),
        ],
    )
}

/// Latest one-line status under the playback controls.
#[derive(Resource, Debug)]
struct DetailNotice(&'static str);

impl Default for DetailNotice {
    fn default() -> Self {
        Self(DEFAULT_NOTICE)
    }
}

fn sync_param_texts(
    detail: Res<ExerciseDetailState>,
    mut values: Query<(&DetailParamValue, &mut Text)>,
) {
    if !detail.is_changed() {
        return;
    }
    let quick = detail.quick_start;
    for (param, mut text) in &mut values {
        **text = match param.0 {
            DetailParam::Sets => format!("{} 组", quick.sets()),
            DetailParam::Reps => format!("{} 次", quick.target_reps()),
            DetailParam::Rest => format!("{} 秒", quick.rest_seconds()),
            DetailParam::Summary => params_summary(quick),
        };
    }
}

fn sync_status_text(
    detail: Res<ExerciseDetailState>,
    notice: Res<DetailNotice>,
    custom: Res<CustomExercises>,
    mut texts: Query<&mut Text, With<DetailStatusText>>,
) {
    if !detail.is_changed() && !notice.is_changed() {
        return;
    }
    let message = if detail.watching_only {
        WATCH_ONLY_NOTICE
    } else if detail.exercise.is_custom() && notice.0 == DEFAULT_NOTICE {
        if custom.supports_camera_counting(detail.exercise) {
            CUSTOM_DETAIL_NOTE_CAMERA
        } else {
            exercise_catalog::CUSTOM_DEMO_ONLY_NOTICE
        }
    } else {
        notice.0
    };
    for mut text in &mut texts {
        if text.as_str() != message {
            **text = message.to_string();
        }
    }
}

fn sync_play_label(timeline: Res<DemoClock>, mut labels: Query<&mut Text, With<DetailPlayLabel>>) {
    let label = if timeline.0.is_playing() {
        LABEL_PAUSE
    } else {
        LABEL_PLAY
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

fn sync_rate_label(timeline: Res<DemoClock>, mut labels: Query<&mut Text, With<DetailRateLabel>>) {
    let label = if timeline.0.rate() < 0.999 {
        LABEL_NORMAL_RATE
    } else {
        LABEL_SLOW
    };
    for mut text in &mut labels {
        if text.as_str() != label {
            **text = label.to_string();
        }
    }
}

fn sync_preset_borders(
    orbit: Res<OrbitCamera>,
    mut buttons: Query<(&DetailPresetButton, &mut BorderColor)>,
) {
    let active = orbit.preset();
    for (button, mut border) in &mut buttons {
        border.set_all(if button.0 == active {
            theme::ACCENT
        } else {
            theme::SURFACE_BORDER
        });
    }
}

/// Number keys mirror the demonstration page: 1 front, 2 oblique, 3 side,
/// R reset. The guide hint promises this without adding a second input model.
fn number_presets(
    keys: Res<ButtonInput<KeyCode>>,
    mut orbit: ResMut<OrbitCamera>,
    mut timeline: ResMut<DemoClock>,
) {
    if keys.just_pressed(KeyCode::Digit1) {
        orbit.set_preset(CameraPreset::Front);
    } else if keys.just_pressed(KeyCode::Digit2) {
        orbit.set_preset(CameraPreset::FrontOblique);
    } else if keys.just_pressed(KeyCode::Digit3) {
        orbit.set_preset(CameraPreset::Side);
    } else if keys.just_pressed(KeyCode::KeyR) {
        orbit.reset_view();
    } else if keys.just_pressed(KeyCode::KeyS) {
        let next = if timeline.0.rate() < 0.999 {
            1.0
        } else {
            SLOW_MOTION_RATE
        };
        timeline.0.set_rate(next);
    }
}

fn sync_import_labels(
    import: Res<MotionImportState>,
    mut values: Query<(&mut Text, &ImportValue)>,
) {
    if !import.is_changed() {
        return;
    }
    let Some(draft) = import.draft() else {
        return;
    };
    for (mut text, value) in &mut values {
        let next = match value {
            ImportValue::Sets => format!("{} 组", draft.default_sets),
            ImportValue::Reps => format!("{} 次", draft.default_reps),
            ImportValue::Mirror => mirror_state_label(draft.mirrored),
        };
        if text.as_str() != next {
            **text = next;
        }
    }
}

fn sync_import_name_input(
    mut import: ResMut<MotionImportState>,
    names: Query<&EditableText, With<ImportNameInput>>,
) {
    let Some(current) = import.draft().map(|draft| draft.name_zh.clone()) else {
        return;
    };
    let Ok(input) = names.single() else {
        return;
    };
    let value = input.value().to_string();
    if value != current {
        import.set_name(value);
    }
}

fn sync_import_status_text(
    import: Res<MotionImportState>,
    mut texts: Query<&mut Text, With<ImportErrorText>>,
) {
    if !import.is_changed() {
        return;
    }
    let message = import
        .draft()
        .and_then(|draft| draft.save_error.clone())
        .unwrap_or_default();
    for mut text in &mut texts {
        if text.as_str() != message {
            **text = message.clone();
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the import controls touch the draft state, custom library, detail route and name input"
)]
fn on_import_action(
    trigger: On<PointerClick>,
    actions: Query<&ImportAction>,
    mut import: ResMut<MotionImportState>,
    mut custom: ResMut<CustomExercises>,
    mut detail: ResMut<ExerciseDetailState>,
    mut tab: ResMut<PlanTab>,
    mut next_screen: ResMut<NextState<Screen>>,
    names: Query<&EditableText, With<ImportNameInput>>,
) {
    let Ok(action) = actions.get(trigger.event().entity) else {
        return;
    };
    match *action {
        ImportAction::SetsMinus => import.adjust_sets(-1),
        ImportAction::SetsPlus => import.adjust_sets(1),
        ImportAction::RepsMinus => import.adjust_reps(-1),
        ImportAction::RepsPlus => import.adjust_reps(1),
        ImportAction::ToggleMirror => import.toggle_mirror(),
        ImportAction::Cancel => {
            import.cancel_draft();
            detail.clear_import_preview();
            *tab = PlanTab::Actions;
            next_screen.set(Screen::Plan);
        }
        ImportAction::ConfirmSave => {
            if let Ok(input) = names.single() {
                import.set_name(input.value().to_string());
            }
            let timestamp = chrono::Local::now().timestamp();
            if import.save_draft(&mut custom, timestamp).is_ok() {
                detail.clear_import_preview();
                *tab = PlanTab::Actions;
                next_screen.set(Screen::Plan);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_exercise::GOBLET_SQUAT_SPEC;

    #[test]
    fn the_detail_declares_what_the_squat_analyzer_does_not_assess() {
        let text = not_evaluated_text(&GOBLET_SQUAT_SPEC);
        assert!(text.contains("哑铃高脚杯深蹲"));
        assert!(text.contains("躯干后仰"));
        assert!(text.contains("侧面膝踝角度"));
    }

    #[test]
    fn the_detail_selection_clamps_every_parameter_into_the_safe_range() {
        let mut detail = ExerciseDetailState::default();
        assert_eq!(detail.exercise, ExerciseId::GobletSquat);
        detail.adjust_target_reps(99);
        assert_eq!(detail.quick_start.target_reps(), 12);
        detail.adjust_target_reps(-99);
        assert_eq!(detail.quick_start.target_reps(), 8);
        detail.adjust_sets(99);
        assert_eq!(detail.quick_start.sets(), 5);
        detail.adjust_rest_seconds(-99);
        assert_eq!(detail.quick_start.rest_seconds(), 60);

        detail.select(ExerciseId::GobletSquat);
        assert_eq!(detail.exercise, ExerciseId::GobletSquat);
        assert_eq!(detail.quick_start.sets(), 5);
        assert!(!detail.watching_only);
    }

    #[test]
    fn the_parameter_summary_moves_with_the_chosen_values() {
        let base = QuickStart::new(ExerciseId::GobletSquat, 3, 10, 60);
        let summary = params_summary(base);
        assert!(summary.contains("3 组 × 10 次"));
        assert!(summary.contains("组间 60 秒"));
        assert!(summary.contains("预估 5:32"));

        let changed = QuickStart::new(ExerciseId::GobletSquat, 4, 12, 90);
        assert_ne!(params_summary(changed), summary);
        assert!(params_summary(changed).contains("4 组 × 12 次"));
    }

    #[test]
    fn the_two_exits_have_distinct_labels_and_watch_only_stays_gentle() {
        assert_ne!(LABEL_WATCH_ONLY, LABEL_START);
        assert!(WATCH_ONLY_NOTICE.contains("慢慢看"));
        for label in [
            LABEL_BACK,
            LABEL_WATCH_ONLY,
            LABEL_START,
            VIEW_HINT,
            WATCH_ONLY_NOTICE,
            DEFAULT_NOTICE,
            LABEL_PAUSE,
            LABEL_PLAY,
            LABEL_SLOW,
            LABEL_NORMAL_RATE,
            LABEL_RESET_VIEW,
            "正面视角",
            "侧面视角",
            "前斜 45°",
        ] {
            assert!(!label.trim().is_empty());
        }
    }

    #[test]
    fn the_biceps_curl_panel_reads_its_own_copy_and_declares_torso_swing() {
        let guide = guide_for(ExerciseId::BicepsCurl);
        assert_eq!(guide.key_points, &CURL_KEY_POINTS);
        assert_ne!(guide.key_points, &KEY_POINTS);
        assert!(guide.key_points.iter().any(|line| line.contains("前臂")));
        let text = not_evaluated_text(ExerciseId::BicepsCurl.spec());
        assert!(text.contains("躯干摆动"), "{text}");
    }

    #[test]
    fn the_standing_press_panel_reads_its_own_copy_and_declares_lean_back() {
        let guide = guide_for(ExerciseId::StandingPress);
        assert_eq!(guide.key_points, &PRESS_KEY_POINTS);
        assert_ne!(guide.key_points, &KEY_POINTS);
        assert_ne!(guide.key_points, &CURL_KEY_POINTS);
        assert!(guide.key_points.iter().any(|line| line.contains("哑铃")));
        let text = not_evaluated_text(ExerciseId::StandingPress.spec());
        assert!(text.contains("躯干后仰"), "{text}");
    }

    #[test]
    fn the_reverse_lunge_panel_reads_its_own_copy_and_declares_the_compensations() {
        let guide = guide_for(ExerciseId::ReverseLunge);
        assert_eq!(guide.key_points, &LUNGE_KEY_POINTS);
        assert_ne!(guide.key_points, &KEY_POINTS);
        assert_ne!(guide.key_points, &CURL_KEY_POINTS);
        assert_ne!(guide.key_points, &PRESS_KEY_POINTS);
        assert!(
            guide
                .key_points
                .iter()
                .any(|line| line.contains("向后撤一步"))
        );
        let text = not_evaluated_text(ExerciseId::ReverseLunge.spec());
        for item in [
            "躯干前倾",
            "后腿膝盖离地高度",
            "撤步方向（向后还是向前）",
            "侧视角下的膝踝角度",
        ] {
            assert!(text.contains(item), "{text} must declare {item}");
        }
    }

    #[test]
    fn the_lateral_raise_panel_reads_its_own_copy_and_declares_torso_swing() {
        let guide = guide_for(ExerciseId::LateralRaise);
        assert_eq!(guide.key_points, &RAISE_KEY_POINTS);
        assert_ne!(guide.key_points, &KEY_POINTS);
        assert_ne!(guide.key_points, &CURL_KEY_POINTS);
        assert!(guide.key_points.iter().any(|line| line.contains("两侧")));
        let text = not_evaluated_text(ExerciseId::LateralRaise.spec());
        assert!(text.contains("躯干代偿"), "{text}");
        assert!(text.contains("摆动"), "{text}");
    }

    #[test]
    fn visible_copy_avoids_absolute_and_medical_wording() {
        let banned = [
            "标准",
            "错误",
            "不达标",
            "诊断",
            "治疗",
            "处方",
            "医疗",
            "课程",
            "动作库条目",
            "锻炼记录",
            "打分",
            "评分",
        ];
        let mut texts: Vec<String> = [
            LABEL_BACK,
            LABEL_WATCH_ONLY,
            LABEL_START,
            VIEW_HINT,
            WATCH_ONLY_NOTICE,
            DEFAULT_NOTICE,
            LABEL_PAUSE,
            LABEL_PLAY,
            LABEL_SLOW,
            LABEL_NORMAL_RATE,
            LABEL_RESET_VIEW,
            "动作要点",
            "温和注意点",
            "推荐站位示意",
            "本动作不评估的项目",
            "单次参数",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        texts.extend(KEY_POINTS.map(str::to_string));
        texts.extend(CAUTIONS.map(str::to_string));
        texts.extend(STANCE_HINTS.map(str::to_string));
        texts.extend(CURL_KEY_POINTS.map(str::to_string));
        texts.extend(CURL_CAUTIONS.map(str::to_string));
        texts.extend(CURL_STANCE_HINTS.map(str::to_string));
        texts.extend(PRESS_KEY_POINTS.map(str::to_string));
        texts.extend(PRESS_CAUTIONS.map(str::to_string));
        texts.extend(PRESS_STANCE_HINTS.map(str::to_string));
        texts.extend(LUNGE_KEY_POINTS.map(str::to_string));
        texts.extend(LUNGE_CAUTIONS.map(str::to_string));
        texts.extend(LUNGE_STANCE_HINTS.map(str::to_string));
        texts.push(not_evaluated_text(&GOBLET_SQUAT_SPEC));
        texts.push(not_evaluated_text(ExerciseId::BicepsCurl.spec()));
        texts.push(not_evaluated_text(ExerciseId::StandingPress.spec()));
        texts.push(not_evaluated_text(ExerciseId::ReverseLunge.spec()));
        texts.push(params_summary(QuickStart::new(
            ExerciseId::GobletSquat,
            3,
            10,
            60,
        )));
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}
