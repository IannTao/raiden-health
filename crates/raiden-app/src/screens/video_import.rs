//! Three-step video motion import screen (#99).
//!
//! Renders the pure [`VideoImportState`] state machine, polls the non-blocking
//! background worker, hosts the shared 3D character stage while previewing the
//! extracted clip, and cleans up the worker and preview resources when the
//! page is left.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::ecs::spawn::SpawnIter;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::{TextInput, observe};
use raiden_exercise::custom::{
    CUSTOM_REPS_MAX, CUSTOM_REPS_MIN, CUSTOM_SETS_MAX, CUSTOM_SETS_MIN, CUSTOM_TEMPO_MAX,
    CUSTOM_TEMPO_MIN,
};
use raiden_motion_extract::{ExtractionTask, ThroughputEstimate};

use crate::avatar::demo::DemoTimeline;
use crate::avatar::pose::ClipPoseTrack;
use crate::avatar::{CameraPreset, DemoClock, OrbitCamera, demo::SLOW_MOTION_RATE};
use crate::custom_exercises::CustomExercises;
use crate::motion_import::MotionImportState;
use crate::quick_start::QuickStart;
use crate::screens::{Screen, plan::PlanTab};
use crate::session::AppSession;
use crate::video_import::{
    self, VideoImportPhase, VideoImportPicker, VideoImportState, VideoPickerEvent,
};
use crate::workout::WorkoutLaunch;
use crate::{scroll, theme, ui};

const PANEL: Color = Color::srgba(0.043, 0.055, 0.071, 0.93);
const PANEL_BORDER: Color = Color::srgba(0.29, 0.34, 0.40, 0.7);
const MODEL_HINT: &str = "若提示模型缺失：请把 RTMW3D-X ONNX 放到 %APPDATA%\\raiden-health\\pose3d\\，或设置环境变量 RAIDEN_POSE3D_DIR。";

/// Root entity of one rebuilt page tree.
#[derive(Component)]
struct VideoImportRoot;

/// Marks a phase panel whose `Display` follows the current phase.
#[derive(Component, Clone, Copy)]
enum PhasePanel {
    Select,
    Extract,
    PreviewForm,
    Saved,
}

#[derive(Component)]
struct PreviewColumns;

#[derive(Component)]
struct ManualRangeRow;

#[derive(Component)]
struct FailureCard;

#[derive(Component)]
struct ProgressFill;

/// Dynamic one-line or paragraph text updated every frame from state.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum DynamicText {
    StepBadge,
    Notice,
    FileMeta,
    FileError,
    RangeModeLabel,
    RangeToggleLabel,
    RangeHint,
    RangeError,
    RangeSummary,
    ExtractSourceMeta,
    StageLabel,
    PercentLabel,
    ProgressDetail,
    AcceleratorLabel,
    ThroughputLabel,
    FailureTitle,
    FailureMessage,
    FailureGuidance,
    FailureModelHint,
    DraftMeta,
    LoopSummary,
    LoopStartValue,
    LoopEndValue,
    TrimError,
    SetsValue,
    RepsValue,
    TempoValue,
    MirrorValue,
    SaveError,
    SavedSummary,
    SavedDetail,
    PlayLabel,
    RateLabel,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum VideoImportInput {
    Name,
    Tips,
    RangeStart,
    RangeEnd,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum VideoImportAction {
    BackToActions,
    ReturnToActions,
    OpenVideoPicker,
    ToggleManualRange,
    ToggleCollectionMode,
    StartExtraction,
    CancelExtraction,
    RetryExtraction,
    DiscardDraft,
    SelectCandidate(usize),
    ToggleCandidate(usize),
    SelectRep(usize),
    ResetLoop,
    SetsMinus,
    SetsPlus,
    RepsMinus,
    RepsPlus,
    TempoMinus,
    TempoPlus,
    ToggleMirror,
    LoopStartMinus,
    LoopStartPlus,
    LoopEndMinus,
    LoopEndPlus,
    ConfirmSave,
    LaunchNow,
    PausePlayback,
    ToggleRate,
    Preset(CameraPreset),
    ResetView,
}

/// Set by an action or worker transition; the next update rebuilds the tree so
/// text inputs pick up their new initial values without fighting user typing.
#[derive(Resource, Default)]
struct VideoImportUiDirty(bool);

pub fn plugin(app: &mut App) {
    app.init_resource::<VideoImportPicker>()
        .init_resource::<VideoImportUiDirty>()
        .add_systems(OnEnter(Screen::VideoImport), setup)
        .add_systems(OnExit(Screen::VideoImport), leave_page)
        .add_systems(
            Update,
            (
                poll_video_picker,
                poll_extraction_worker,
                auto_save_if_requested,
                rebuild_if_dirty,
                sync_inputs,
                sync_panels,
                sync_texts,
                sync_progress,
                sync_preview_clock,
                number_presets,
            )
                .chain()
                .run_if(in_state(Screen::VideoImport)),
        );
}

fn setup(
    mut commands: Commands,
    state: Res<VideoImportState>,
    session: Res<AppSession>,
    mut dirty: ResMut<VideoImportUiDirty>,
    mut next_screen: ResMut<NextState<Screen>>,
) {
    if !session.can_start_workout() {
        next_screen.set(Screen::SafetyGate);
        return;
    }
    dirty.0 = false;
    spawn_page(&mut commands, &state);
}

fn leave_page(mut state: ResMut<VideoImportState>, mut motion_import: ResMut<MotionImportState>) {
    if state.was_unfinished_before_exit() {
        motion_import.show_notice(video_import::LEFT_PAGE_NOTICE, false);
        info!("已取消未完成的视频导入并释放预览资源");
    }
    state.cleanup_on_exit();
}

fn spawn_page(commands: &mut Commands, state: &VideoImportState) -> Entity {
    commands
        .spawn((
            Node {
                width: vw(100),
                height: vh(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                padding: UiRect::all(px(14)),
                ..default()
            },
            VideoImportRoot,
            DespawnOnExit(Screen::VideoImport),
        ))
        .with_children(|root| {
            root.spawn(top_bar(state));
            root.spawn(Node {
                width: percent(100),
                flex_grow: 1.0,
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|content| {
                spawn_select_panel(content, state);
                spawn_extract_panel(content, state);
                spawn_preview_panel(content, state);
            });
        })
        .id()
}

fn top_bar(state: &VideoImportState) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(12),
            row_gap: px(6),
            flex_wrap: FlexWrap::Wrap,
            padding: UiRect::axes(px(14), px(8)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(14)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(PANEL_BORDER),
        children![
            (
                ui::button(
                    video_import::LABEL_BACK_TO_ACTIONS,
                    14.0,
                    ui::ButtonPalette::secondary(),
                    px(156)
                ),
                VideoImportAction::BackToActions,
                observe(on_action),
            ),
            (
                Node {
                    flex_grow: 1.0,
                    min_width: px(150),
                    flex_direction: FlexDirection::Column,
                    row_gap: px(1),
                    ..default()
                },
                children![
                    ui::text("RAIDEN HEALTH · 视频动作解析", 11.5, theme::ACCENT),
                    ui::text(video_import::VIDEO_IMPORT_TITLE, 21.0, theme::TEXT_PRIMARY),
                ],
            ),
            (
                ui::text(state.phase().step_label(), 13.0, theme::ACCENT),
                DynamicText::StepBadge,
            ),
        ],
    )
}

fn phase_visible(phase: VideoImportPhase, panel: PhasePanel) -> bool {
    match panel {
        PhasePanel::Select => phase == VideoImportPhase::Selecting,
        PhasePanel::Extract => phase == VideoImportPhase::Extracting,
        PhasePanel::PreviewForm => phase == VideoImportPhase::Previewing,
        PhasePanel::Saved => phase == VideoImportPhase::Saved,
    }
}

fn spawn_select_panel(parent: &mut ChildSpawnerCommands<'_>, state: &VideoImportState) {
    let range_start = state.range_start_text().to_string();
    let range_end = state.range_end_text().to_string();
    parent
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexStart,
                display: if phase_visible(state.phase(), PhasePanel::Select) {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            PhasePanel::Select,
        ))
        .with_children(|wrapper| {
            wrapper
                .spawn((
                    Node {
                        width: percent(100),
                        max_width: px(960),
                        height: percent(100),
                        min_height: px(0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(px(18)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(16)),
                        ..default()
                    },
                    BackgroundColor(PANEL),
                    BorderColor::all(PANEL_BORDER),
                ))
                .with_children(|card| {
                    scroll::spawn_region(
                        card,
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
                            content.spawn(ui::text(
                                video_import::STEP1_TITLE,
                                22.0,
                                theme::TEXT_PRIMARY,
                            ));
                            content.spawn((
                                ui::paragraph("", 13.0, theme::ACCENT),
                                DynamicText::Notice,
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(4),
                                    padding: UiRect::all(px(12)),
                                    border: UiRect::all(px(1)),
                                    border_radius: BorderRadius::all(px(12)),
                                    ..default()
                                },
                                BackgroundColor(theme::SURFACE_ALT),
                                BorderColor::all(theme::SURFACE_BORDER),
                                children![
                                    ui::text("拍摄建议", 14.0, theme::ACCENT),
                                    (
                                        Node {
                                            width: percent(100),
                                            flex_direction: FlexDirection::Column,
                                            row_gap: px(2),
                                            ..default()
                                        },
                                        Children::spawn(SpawnIter(
                                            video_import::SHOOTING_TIPS.into_iter().map(
                                                |tip| (
                                                    ui::paragraph(
                                                        format!("· {tip}"),
                                                        13.0,
                                                        theme::TEXT_MUTED
                                                    ),
                                                )
                                            )
                                        )),
                                    ),
                                ],
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    flex_wrap: FlexWrap::Wrap,
                                    column_gap: px(12),
                                    row_gap: px(8),
                                    ..default()
                                },
                                children![
                                    (
                                        ui::button(
                                            if state.video().is_some() {
                                                video_import::LABEL_REPLACE_VIDEO
                                            } else {
                                                video_import::LABEL_CHOOSE_VIDEO
                                            },
                                            14.0,
                                            ui::ButtonPalette::primary(),
                                            px(160)
                                        ),
                                        VideoImportAction::OpenVideoPicker,
                                        observe(on_action),
                                    ),
                                    ui::flex_paragraph(
                                        crate::video_import::VIDEO_IMPORT_BUTTON_HINT,
                                        12.5,
                                        theme::TEXT_MUTED
                                    ),
                                ],
                            ));
                            content.spawn((
                                ui::paragraph("", 13.5, theme::TEXT_PRIMARY),
                                DynamicText::FileMeta,
                            ));
                            content.spawn((
                                ui::paragraph("", 13.0, theme::DANGER),
                                DynamicText::FileError,
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(8),
                                    padding: UiRect::all(px(14)),
                                    border: UiRect::all(px(1)),
                                    border_radius: BorderRadius::all(px(12)),
                                    ..default()
                                },
                                BackgroundColor(theme::SURFACE),
                                BorderColor::all(theme::SURFACE_BORDER),
                                children![
                                    ui::text("区间与单周期切分", 15.0, theme::TEXT_PRIMARY),
                                    (
                                        ui::text("", 13.5, theme::ACCENT),
                                        DynamicText::RangeModeLabel,
                                    ),
                                    (
                                        ui::button_marked(
                                            video_import::LABEL_TOGGLE_MANUAL_RANGE,
                                            13.5,
                                            ui::ButtonPalette::secondary(),
                                            px(260),
                                            DynamicText::RangeToggleLabel
                                        ),
                                        VideoImportAction::ToggleManualRange,
                                        observe(on_action),
                                    ),
                                    ui::text(
                                        if state.collection_mode_enabled() {
                                            video_import::LABEL_COLLECTION_MODE
                                        } else {
                                            video_import::LABEL_SINGLE_CLIP_MODE
                                        },
                                        13.5,
                                        theme::ACCENT,
                                    ),
                                    (
                                        ui::button(
                                            if state.collection_mode_enabled() {
                                                video_import::LABEL_TOGGLE_SINGLE_MODE
                                            } else {
                                                video_import::LABEL_TOGGLE_COLLECTION_MODE
                                            },
                                            13.5,
                                            ui::ButtonPalette::secondary(),
                                            px(260)
                                        ),
                                        VideoImportAction::ToggleCollectionMode,
                                        observe(on_action),
                                    ),
                                    ui::paragraph(
                                        video_import::LABEL_COLLECTION_HINT,
                                        12.5,
                                        theme::TEXT_MUTED,
                                    ),
                                    (
                                        ui::paragraph("", 12.5, theme::TEXT_MUTED),
                                        DynamicText::RangeHint,
                                    ),
                                    (
                                        Node {
                                            width: percent(100),
                                            flex_direction: FlexDirection::Row,
                                            flex_wrap: FlexWrap::Wrap,
                                            column_gap: px(12),
                                            row_gap: px(8),
                                            display: if state.manual_range() {
                                                Display::Flex
                                            } else {
                                                Display::None
                                            },
                                            ..default()
                                        },
                                        ManualRangeRow,
                                        children![
                                            range_input_column(
                                                "起始秒数（秒）",
                                                range_start,
                                                VideoImportInput::RangeStart,
                                            ),
                                            range_input_column(
                                                "结束秒数（秒）",
                                                range_end,
                                                VideoImportInput::RangeEnd,
                                            ),
                                        ],
                                    ),
                                    (
                                        ui::paragraph("", 13.0, theme::DANGER),
                                        DynamicText::RangeError,
                                    ),
                                    (
                                        ui::paragraph("", 12.5, theme::TEXT_FAINT),
                                        DynamicText::RangeSummary,
                                    ),
                                ],
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    flex_wrap: FlexWrap::Wrap,
                                    column_gap: px(12),
                                    row_gap: px(8),
                                    ..default()
                                },
                                children![
                                    (
                                        ui::button(
                                            video_import::LABEL_START_EXTRACTION,
                                            15.0,
                                            ui::ButtonPalette::primary(),
                                            px(196)
                                        ),
                                        VideoImportAction::StartExtraction,
                                        observe(on_action),
                                    ),
                                    ui::flex_paragraph(
                                        "解析在后台进行，可随时取消；全程离线，不会上传视频，也不会打开摄像头。",
                                        12.5,
                                        theme::TEXT_MUTED
                                    ),
                                ],
                            ));
                        },
                    );
                });
        });
}

fn range_input_column(
    label: &'static str,
    initial: String,
    marker: VideoImportInput,
) -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            min_width: px(170),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            ..default()
        },
        children![
            ui::text(label, 12.5, theme::TEXT_MUTED),
            editable_input(initial, marker),
        ],
    )
}

fn editable_input(initial: String, marker: VideoImportInput) -> impl Bundle {
    (
        Node {
            width: percent(100),
            min_height: px(44),
            padding: UiRect::axes(px(12), px(9)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        TextInput,
        EditableText::new(initial),
        TextFont {
            font: crate::font::ui_font(),
            font_size: FontSize::Px(14.0),
            ..default()
        },
        TextColor(theme::TEXT_PRIMARY),
        TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
        marker,
    )
}

fn spawn_extract_panel(parent: &mut ChildSpawnerCommands<'_>, state: &VideoImportState) {
    parent
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexStart,
                display: if phase_visible(state.phase(), PhasePanel::Extract) {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            PhasePanel::Extract,
        ))
        .with_children(|wrapper| {
            wrapper
                .spawn((
                    Node {
                        width: percent(100),
                        max_width: px(960),
                        height: percent(100),
                        min_height: px(0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(px(18)),
                        border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(16)),
                        ..default()
                    },
                    BackgroundColor(PANEL),
                    BorderColor::all(PANEL_BORDER),
                ))
                .with_children(|card| {
                    scroll::spawn_region(
                        card,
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
                            content.spawn(ui::text(
                                video_import::STEP2_TITLE,
                                22.0,
                                theme::TEXT_PRIMARY,
                            ));
                            content.spawn((
                                ui::paragraph("", 13.0, theme::TEXT_MUTED),
                                DynamicText::ExtractSourceMeta,
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(8),
                                    padding: UiRect::all(px(14)),
                                    border: UiRect::all(px(1)),
                                    border_radius: BorderRadius::all(px(12)),
                                    ..default()
                                },
                                BackgroundColor(theme::SURFACE_ALT),
                                BorderColor::all(theme::SURFACE_BORDER),
                                children![
                                    (
                                        Node {
                                            width: percent(100),
                                            flex_direction: FlexDirection::Row,
                                            justify_content: JustifyContent::SpaceBetween,
                                            align_items: AlignItems::Center,
                                            column_gap: px(8),
                                            ..default()
                                        },
                                        children![
                                            (
                                                ui::text("", 15.0, theme::ACCENT),
                                                DynamicText::StageLabel,
                                            ),
                                            (
                                                ui::text("", 18.0, theme::ACCENT),
                                                DynamicText::PercentLabel,
                                            ),
                                        ],
                                    ),
                                    (
                                        Node {
                                            width: percent(100),
                                            height: px(14),
                                            border: UiRect::all(px(1)),
                                            border_radius: BorderRadius::all(px(999)),
                                            ..default()
                                        },
                                        BackgroundColor(theme::SURFACE),
                                        BorderColor::all(theme::SURFACE_BORDER),
                                        children![(
                                            Node {
                                                width: percent(0),
                                                height: percent(100),
                                                border_radius: BorderRadius::all(px(999)),
                                                ..default()
                                            },
                                            BackgroundColor(theme::ACCENT),
                                            ProgressFill,
                                        )],
                                    ),
                                    (
                                        ui::paragraph("", 13.0, theme::TEXT_MUTED),
                                        DynamicText::ProgressDetail,
                                    ),
                                ],
                            ));
                            content.spawn((
                                ui::paragraph("", 13.0, theme::ACCENT),
                                DynamicText::AcceleratorLabel,
                            ));
                            content.spawn((
                                ui::paragraph("", 12.5, theme::TEXT_MUTED),
                                DynamicText::ThroughputLabel,
                            ));
                            content.spawn((
                                ui::paragraph("", 13.0, theme::ACCENT),
                                DynamicText::Notice,
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(6),
                                    padding: UiRect::all(px(14)),
                                    border: UiRect::all(px(1)),
                                    border_radius: BorderRadius::all(px(12)),
                                    display: if state.failure().is_some() {
                                        Display::Flex
                                    } else {
                                        Display::None
                                    },
                                    ..default()
                                },
                                BackgroundColor(theme::WARNING_SURFACE),
                                BorderColor::all(Color::srgb(0.55, 0.34, 0.20)),
                                FailureCard,
                                children![
                                    (
                                        ui::text(
                                            video_import::EXTRACT_NOT_FINISHED,
                                            15.0,
                                            theme::WARNING
                                        ),
                                        DynamicText::FailureTitle,
                                    ),
                                    (
                                        ui::paragraph("", 13.5, theme::TEXT_PRIMARY),
                                        DynamicText::FailureMessage,
                                    ),
                                    (
                                        ui::paragraph("", 13.0, theme::TEXT_MUTED),
                                        DynamicText::FailureGuidance,
                                    ),
                                    (
                                        ui::paragraph(MODEL_HINT, 12.5, theme::TEXT_FAINT),
                                        DynamicText::FailureModelHint,
                                    ),
                                ],
                            ));
                            content.spawn((
                                Node {
                                    width: percent(100),
                                    flex_direction: FlexDirection::Row,
                                    column_gap: px(10),
                                    flex_wrap: FlexWrap::Wrap,
                                    row_gap: px(8),
                                    ..default()
                                },
                                children![
                                    (
                                        ui::button(
                                            video_import::LABEL_CANCEL_EXTRACTION,
                                            14.5,
                                            ui::ButtonPalette::secondary(),
                                            px(150)
                                        ),
                                        VideoImportAction::CancelExtraction,
                                        observe(on_action),
                                    ),
                                    (
                                        ui::button(
                                            video_import::LABEL_RETRY_EXTRACTION,
                                            14.5,
                                            ui::ButtonPalette::primary(),
                                            px(150)
                                        ),
                                        VideoImportAction::RetryExtraction,
                                        observe(on_action),
                                    ),
                                ],
                            ));
                        },
                    );
                });
        });
}

fn spawn_preview_panel(parent: &mut ChildSpawnerCommands<'_>, state: &VideoImportState) {
    let previewing_or_saved = matches!(
        state.phase(),
        VideoImportPhase::Previewing | VideoImportPhase::Saved
    );
    parent
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Row,
                column_gap: px(14),
                display: if previewing_or_saved {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            PreviewColumns,
        ))
        .with_children(|row| {
            row.spawn(left_stage_column());
            spawn_preview_form(row, state);
            spawn_saved_panel(row, state);
        });
}

fn left_stage_column() -> impl Bundle {
    (
        Node {
            flex_grow: 1.0,
            min_width: px(0),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexStart,
            ..default()
        },
        children![
            (
                Node {
                    max_width: px(360),
                    padding: UiRect::axes(px(12), px(7)),
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(PANEL_BORDER),
                children![ui::text(video_import::VIEW_HINT, 12.0, theme::TEXT_FAINT)],
            ),
            controls_panel(),
        ],
    )
}

fn controls_panel() -> impl Bundle {
    (
        Node {
            width: percent(100),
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
        children![(
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                row_gap: px(8),
                flex_wrap: FlexWrap::Wrap,
                ..default()
            },
            children![
                (
                    ui::button_marked(
                        video_import::LABEL_PAUSE,
                        14.0,
                        ui::ButtonPalette::secondary(),
                        px(96),
                        DynamicText::PlayLabel
                    ),
                    VideoImportAction::PausePlayback,
                    observe(on_action),
                ),
                (
                    ui::button_marked(
                        video_import::LABEL_SLOW,
                        14.0,
                        ui::ButtonPalette::secondary(),
                        px(116),
                        DynamicText::RateLabel
                    ),
                    VideoImportAction::ToggleRate,
                    observe(on_action),
                ),
                preset_button("正面视角", CameraPreset::Front),
                preset_button("侧面视角", CameraPreset::Side),
                preset_button("前斜 45°", CameraPreset::FrontOblique),
                (
                    ui::button(
                        video_import::LABEL_RESET_VIEW,
                        14.0,
                        ui::ButtonPalette::secondary(),
                        px(100)
                    ),
                    VideoImportAction::ResetView,
                    observe(on_action),
                ),
            ],
        )],
    )
}

fn preset_button(label: &'static str, preset: CameraPreset) -> impl Bundle {
    (
        ui::button(label, 14.0, ui::ButtonPalette::secondary(), px(100)),
        VideoImportAction::Preset(preset),
        observe(on_action),
    )
}

fn spawn_preview_form(parent: &mut ChildSpawnerCommands<'_>, state: &VideoImportState) {
    let draft = state.draft();
    let name = draft.map(|draft| draft.name_zh.clone()).unwrap_or_default();
    let tips = draft
        .map(|draft| draft.tips_raw.clone())
        .unwrap_or_default();
    let collection_state = state.collection().cloned();
    let collection_stats_line = state.collection_stats().map(|stats| {
        format!(
            "解析耗时 {:.1} 秒 · 加速后端 {} · {}",
            stats.elapsed.as_secs_f32(),
            stats.acceleration.badge_zh(),
            stats.acceleration.message_zh
        )
    });
    let save_label = collection_state
        .as_ref()
        .map(|collection| {
            format!(
                "{}（{}）",
                video_import::LABEL_SAVE_CHECKED_PREFIX,
                collection.checked_count()
            )
        })
        .unwrap_or_else(|| video_import::LABEL_SAVE_DRAFT.to_string());
    parent
        .spawn((
            Node {
                width: percent(42),
                min_width: px(290),
                max_width: px(460),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(14)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(16)),
                flex_shrink: 0.0,
                display: if phase_visible(state.phase(), PhasePanel::PreviewForm) {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(PANEL_BORDER),
            PhasePanel::PreviewForm,
        ))
        .with_children(|panel| {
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
                |form| {
                    if let Some(collection) = &collection_state {
                        spawn_collection_candidates(form, collection);
                        if let Some(line) = &collection_stats_line {
                            form.spawn(ui::paragraph(line.clone(), 12.0, theme::TEXT_FAINT));
                        }
                    }
                    form.spawn(ui::text(
                        video_import::STEP3_TITLE,
                        19.0,
                        theme::TEXT_PRIMARY,
                    ));
                    form.spawn(ui::paragraph("导入预览与微调", 13.0, theme::ACCENT));
                    form.spawn((
                        ui::paragraph("", 12.5, theme::TEXT_MUTED),
                        DynamicText::DraftMeta,
                    ));
                    form.spawn(loop_trim_section());
                    form.spawn(ui::text("动作名称", 13.5, theme::TEXT_MUTED));
                    form.spawn(editable_input(name, VideoImportInput::Name));
                    form.spawn(ui::paragraph(
                        "默认组数、每组目标次数与单次参考节拍会带入下一次单次训练。",
                        12.0,
                        theme::TEXT_FAINT,
                    ));
                    form.spawn(stepper_row(
                        "默认组数",
                        "1–5 组",
                        DynamicText::SetsValue,
                        VideoImportAction::SetsMinus,
                        VideoImportAction::SetsPlus,
                    ));
                    form.spawn(stepper_row(
                        "每组目标次数",
                        "范围 1–99 次",
                        DynamicText::RepsValue,
                        VideoImportAction::RepsMinus,
                        VideoImportAction::RepsPlus,
                    ));
                    form.spawn(stepper_row(
                        "单次参考节拍",
                        "1–30 秒 / 次",
                        DynamicText::TempoValue,
                        VideoImportAction::TempoMinus,
                        VideoImportAction::TempoPlus,
                    ));
                    form.spawn((
                        Node {
                            width: percent(100),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(6),
                            padding: UiRect::all(px(10)),
                            border: UiRect::all(px(1)),
                            border_radius: BorderRadius::all(px(10)),
                            ..default()
                        },
                        BackgroundColor(theme::SURFACE_ALT),
                        BorderColor::all(theme::SURFACE_BORDER),
                        children![
                            ui::text("左右镜像", 13.5, theme::TEXT_PRIMARY),
                            (ui::text("", 13.0, theme::ACCENT), DynamicText::MirrorValue,),
                            (
                                ui::button(
                                    video_import::LABEL_TOGGLE_MIRROR,
                                    13.5,
                                    ui::ButtonPalette::secondary(),
                                    px(160)
                                ),
                                VideoImportAction::ToggleMirror,
                                observe(on_action),
                            ),
                        ],
                    ));
                    form.spawn(ui::text(
                        "动作要点（用「；」分隔）",
                        13.5,
                        theme::TEXT_MUTED,
                    ));
                    form.spawn(editable_input(tips, VideoImportInput::Tips));
                    form.spawn(ui::paragraph(
                        "最多保留 6 条，每条不超过 80 字；会显示在动作详情和开场示范中。",
                        12.0,
                        theme::TEXT_FAINT,
                    ));
                    form.spawn((
                        ui::paragraph("", 13.0, theme::DANGER),
                        DynamicText::SaveError,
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
                            video_import::LABEL_DISCARD_DRAFT,
                            14.0,
                            ui::ButtonPalette::secondary(),
                            percent(34)
                        ),
                        VideoImportAction::DiscardDraft,
                        observe(on_action),
                    ),
                    (
                        ui::button(save_label, 14.0, ui::ButtonPalette::primary(), percent(66)),
                        VideoImportAction::ConfirmSave,
                        observe(on_action),
                    ),
                ],
            ));
        });
}

fn spawn_collection_candidates(
    form: &mut ChildSpawnerCommands<'_>,
    collection: &video_import::CollectionState,
) {
    form.spawn(ui::text(
        video_import::LABEL_CANDIDATE_LIST_TITLE,
        17.0,
        theme::ACCENT,
    ));
    form.spawn(ui::paragraph(
        video_import::collection_summary_line(&collection.collection),
        12.5,
        theme::TEXT_MUTED,
    ));
    for (index, candidate) in collection.candidates.iter().enumerate() {
        let cluster = &collection.collection.clusters[candidate.cluster_index];
        let selected = index == collection.selected;
        let checkbox_label = if candidate.checked {
            video_import::LABEL_CHECKED
        } else {
            video_import::LABEL_UNCHECKED
        };
        let preview_label = if selected {
            video_import::LABEL_PREVIEW_CURRENT
        } else {
            video_import::LABEL_PREVIEW_SWITCH
        };
        let quality_line = cluster
            .best_reps
            .first()
            .map(video_import::rep_quality_line)
            .unwrap_or_default();
        form.spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(4),
                padding: UiRect::all(px(10)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
                ..default()
            },
            BackgroundColor(if selected {
                theme::SURFACE_ALT
            } else {
                theme::SURFACE
            }),
            BorderColor::all(if selected {
                theme::ACCENT
            } else {
                theme::SURFACE_BORDER
            }),
            children![
                (
                    Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: px(6),
                        flex_wrap: FlexWrap::Wrap,
                        ..default()
                    },
                    children![
                        (
                            ui::button(
                                checkbox_label,
                                12.5,
                                if candidate.checked {
                                    ui::ButtonPalette::primary()
                                } else {
                                    ui::ButtonPalette::secondary()
                                },
                                px(96)
                            ),
                            VideoImportAction::ToggleCandidate(index),
                            observe(on_action),
                        ),
                        (
                            ui::button(
                                preview_label,
                                12.5,
                                if selected {
                                    ui::ButtonPalette::primary()
                                } else {
                                    ui::ButtonPalette::secondary()
                                },
                                px(84)
                            ),
                            VideoImportAction::SelectCandidate(index),
                            observe(on_action),
                        ),
                        ui::flex_paragraph(
                            video_import::candidate_title_line(cluster),
                            13.0,
                            theme::TEXT_PRIMARY,
                        ),
                    ],
                ),
                ui::paragraph(
                    video_import::candidate_spans_line(cluster),
                    12.0,
                    theme::TEXT_MUTED,
                ),
                ui::paragraph(quality_line, 12.0, theme::ACCENT),
                if let Some(hint) = &candidate.similar_existing {
                    ui::paragraph(hint.clone(), 12.0, theme::WARNING)
                } else {
                    ui::paragraph(String::new(), 12.0, theme::TEXT_FAINT)
                },
            ],
        ));
    }
    if let Some(cluster) = collection.selected_cluster() {
        let selected_rep = collection.selected_rep();
        let mut buttons: Vec<(String, usize, bool)> = Vec::new();
        for rank in 0..cluster.best_reps.len() {
            buttons.push((
                format!("第 {} 高分", rank + 1),
                rank,
                selected_rep.is_some_and(|rep| rep.rank == rank),
            ));
        }
        form.spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                padding: UiRect::all(px(10)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(10)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
            BorderColor::all(theme::SURFACE_BORDER),
            children![
                ui::text(video_import::LABEL_REP_SECTION_TITLE, 14.0, theme::ACCENT),
                if let Some(rep) = selected_rep {
                    ui::paragraph(video_import::rep_quality_line(rep), 12.0, theme::TEXT_MUTED)
                } else {
                    ui::paragraph(String::new(), 12.0, theme::TEXT_MUTED)
                },
                (
                    Node {
                        width: percent(100),
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        column_gap: px(6),
                        row_gap: px(6),
                        ..default()
                    },
                    Children::spawn(SpawnIter(buttons.into_iter().map(
                        |(label, rank, selected)| {
                            (
                                ui::button(
                                    label,
                                    12.5,
                                    if selected {
                                        ui::ButtonPalette::primary()
                                    } else {
                                        ui::ButtonPalette::secondary()
                                    },
                                    px(90),
                                ),
                                VideoImportAction::SelectRep(rank),
                                observe(on_action),
                            )
                        }
                    ))),
                ),
            ],
        ));
    }
}

fn loop_trim_section() -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            padding: UiRect::all(px(10)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            ui::text("循环起止帧微调", 14.0, theme::ACCENT),
            (
                ui::paragraph("", 12.5, theme::TEXT_MUTED),
                DynamicText::LoopSummary,
            ),
            stepper_row(
                "循环起点",
                "按关键帧序号微调",
                DynamicText::LoopStartValue,
                VideoImportAction::LoopStartMinus,
                VideoImportAction::LoopStartPlus,
            ),
            stepper_row(
                "循环终点",
                "至少保留 4 帧",
                DynamicText::LoopEndValue,
                VideoImportAction::LoopEndMinus,
                VideoImportAction::LoopEndPlus,
            ),
            (
                ui::button(
                    video_import::LABEL_RESET_LOOP,
                    13.5,
                    ui::ButtonPalette::secondary(),
                    px(160)
                ),
                VideoImportAction::ResetLoop,
                observe(on_action),
            ),
            (
                ui::paragraph("", 12.5, theme::DANGER),
                DynamicText::TrimError,
            ),
        ],
    )
}

fn stepper_row(
    label: &'static str,
    hint: &'static str,
    value: DynamicText,
    minus: VideoImportAction,
    plus: VideoImportAction,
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
                    ui::text(label, 12.5, theme::TEXT_PRIMARY),
                    ui::text(hint, 11.0, theme::TEXT_FAINT),
                ],
            ),
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(5),
                    ..default()
                },
                children![
                    (
                        ui::stepper_button("-", ui::ButtonPalette::secondary()),
                        minus,
                        observe(on_action),
                    ),
                    (ui::text("", 14.0, theme::ACCENT), value),
                    (
                        ui::stepper_button("+", ui::ButtonPalette::secondary()),
                        plus,
                        observe(on_action),
                    ),
                ],
            ),
        ],
    )
}

fn spawn_saved_panel(parent: &mut ChildSpawnerCommands<'_>, state: &VideoImportState) {
    parent
        .spawn((
            Node {
                width: percent(42),
                min_width: px(290),
                max_width: px(460),
                height: percent(100),
                min_height: px(0),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(14)),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(16)),
                flex_shrink: 0.0,
                display: if phase_visible(state.phase(), PhasePanel::Saved) {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(PANEL_BORDER),
            PhasePanel::Saved,
        ))
        .with_children(|panel| {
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
                |saved| {
                    saved.spawn(ui::text("动作已保存", 20.0, theme::ACCENT));
                    saved.spawn((
                        ui::paragraph("", 14.0, theme::TEXT_PRIMARY),
                        DynamicText::SavedSummary,
                    ));
                    saved.spawn((
                        ui::paragraph("", 13.0, theme::TEXT_MUTED),
                        DynamicText::SavedDetail,
                    ));
                    saved.spawn(ui::paragraph(
                        "3D 预览会继续循环播放；点击「立即开练」会带着默认组数与目标次数进入下一次训练，点击「返回动作清单」可稍后在列表里查看或安排训练日。",
                        12.5,
                        theme::TEXT_FAINT,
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
                            video_import::LABEL_RETURN_TO_ACTIONS,
                            14.0,
                            ui::ButtonPalette::secondary(),
                            percent(45)
                        ),
                        VideoImportAction::ReturnToActions,
                        observe(on_action),
                    ),
                    (
                        ui::button(
                            video_import::LABEL_LAUNCH_NOW,
                            14.0,
                            ui::ButtonPalette::primary(),
                            percent(55)
                        ),
                        VideoImportAction::LaunchNow,
                        observe(on_action),
                    ),
                ],
            ));
        });
}

fn poll_video_picker(
    mut picker: ResMut<VideoImportPicker>,
    mut state: ResMut<VideoImportState>,
    mut dirty: ResMut<VideoImportUiDirty>,
) {
    match picker.poll() {
        VideoPickerEvent::Picked(path) => {
            match state.choose_video(&path, video_import::probe_local_video) {
                Ok(()) => {
                    if let Some(video) = state.video() {
                        info!(
                            "已选择本地视频：{}（{}×{}，{:.2} 秒）",
                            video.display_name, video.width, video.height, video.duration_sec
                        );
                    }
                    dirty.0 = true;
                }
                Err(message) => {
                    warn!("{message}");
                    dirty.0 = true;
                }
            }
        }
        VideoPickerEvent::Cancelled | VideoPickerEvent::Idle => {}
    }
}

fn poll_extraction_worker(
    mut state: ResMut<VideoImportState>,
    mut dirty: ResMut<VideoImportUiDirty>,
    library: Res<CustomExercises>,
) {
    let before_phase = state.phase();
    let before_failure = state.failure().is_some();
    let before_draft = state.draft().is_some();
    let before_collection = state.collection().is_some();
    let before_acceleration = state
        .progress()
        .map(|progress| progress.acceleration.clone());
    let events = state.poll_worker_events();
    if events.is_empty() {
        return;
    }
    for event in events {
        state.apply_event(event);
    }
    if state.collection().is_some()
        && (!before_collection || before_draft != state.draft().is_some())
    {
        state.refresh_similar_hints(&library);
    }
    if let Some(progress) = state.progress()
        && progress.acceleration.ready
        && before_acceleration.as_ref() != Some(&progress.acceleration)
    {
        info!(
            "解析加速后端：{} · {}",
            progress.acceleration.badge_zh(),
            progress.acceleration.message_zh
        );
    }
    if state.phase() != before_phase
        || state.failure().is_some() != before_failure
        || state.draft().is_some() != before_draft
    {
        dirty.0 = true;
    }
    if state.phase() == VideoImportPhase::Previewing && !before_draft {
        if let Some(collection) = state.collection() {
            if let Some(stats) = collection.stats.as_ref() {
                info!(
                    "长合集解析完成：动作段 {} 个，去重后 {} 个唯一动作，重复候选 {} 次，跳过休息/讲解 {:.1} 秒，低置信度 {:.1} 秒，加速后端 {} · {}",
                    stats.candidate_segments_before_dedup,
                    stats.unique_action_count,
                    stats.total_rep_candidates,
                    stats.filtered_rest_seconds,
                    stats.filtered_low_confidence_seconds,
                    stats.acceleration.badge_zh(),
                    stats.acceleration.message_zh
                );
            } else {
                info!(
                    "长合集解析完成：{}",
                    video_import::collection_summary_line(&collection.collection)
                );
            }
        } else if let Some(draft) = state.draft() {
            if let Some(stats) = state.stats() {
                info!(
                    "视频解析完成：{} 个关键帧，单周期 {:.2} 秒，平均置信度 {:.3}，主关节 {}，加速后端 {} · {}",
                    draft.base_clip.keyframes.len(),
                    stats.cycle_seconds,
                    stats.average_confidence,
                    stats.primary_joint,
                    stats.acceleration.badge_zh(),
                    stats.acceleration.message_zh
                );
            } else {
                info!(
                    "视频解析完成：{} 个关键帧，单周期 {:.2} 秒",
                    draft.base_clip.keyframes.len(),
                    draft.preview_clip.cycle_seconds
                );
            }
        }
    } else if let Some(failure) = state.failure() {
        info!("视频解析未完成：{}", failure.message);
    }
}

fn apply_dev_overrides(state: &mut VideoImportState) {
    if let Ok(value) = std::env::var("RAIDEN_VIDEO_IMPORT_SELECT_CANDIDATE")
        && let Ok(index) = value.trim().parse::<usize>()
    {
        state.select_candidate(index);
    }
    if let Ok(value) = std::env::var("RAIDEN_VIDEO_IMPORT_REP_RANK")
        && let Ok(rank) = value.trim().parse::<usize>()
        && let Err(message) = state.select_rep_rank(rank)
    {
        warn!("代表周期切换未应用：{message}");
    }
    if let Ok(value) = std::env::var("RAIDEN_VIDEO_IMPORT_UNCHECKED") {
        for part in value.split(',') {
            if let Ok(index) = part.trim().parse::<usize>() {
                state.set_candidate_checked(index, false);
            }
        }
    }
    if let Ok(name) = std::env::var("RAIDEN_VIDEO_IMPORT_NAME")
        && !name.trim().is_empty()
    {
        state.set_name(name.trim());
    }
    if let Ok(sets) = std::env::var("RAIDEN_VIDEO_IMPORT_SETS")
        && let Ok(parsed) = sets.trim().parse::<u8>()
    {
        state.set_sets(parsed);
    }
    if let Ok(reps) = std::env::var("RAIDEN_VIDEO_IMPORT_REPS")
        && let Ok(parsed) = reps.trim().parse::<u8>()
    {
        state.set_reps(parsed);
    }
    if let Ok(tempo) = std::env::var("RAIDEN_VIDEO_IMPORT_TEMPO")
        && let Ok(parsed) = tempo.trim().parse::<u8>()
    {
        state.set_tempo(parsed);
    }
    if let Ok(tips) = std::env::var("RAIDEN_VIDEO_IMPORT_TIPS") {
        state.set_tips_raw(tips);
    }
    if std::env::var("RAIDEN_VIDEO_IMPORT_MIRROR").is_ok_and(|value| value.trim() == "1") {
        state.set_mirrored(true);
    }
    let trim_start = std::env::var("RAIDEN_VIDEO_IMPORT_TRIM_START_FRAME")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok());
    let trim_end = std::env::var("RAIDEN_VIDEO_IMPORT_TRIM_END_FRAME")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok());
    if let (Some(start), Some(end)) = (trim_start, trim_end)
        && let Err(message) = state.set_loop_range(start, end)
    {
        warn!("循环起止帧微调未应用：{message}");
    }
}

fn auto_save_if_requested(
    mut state: ResMut<VideoImportState>,
    mut dirty: ResMut<VideoImportUiDirty>,
    mut library: ResMut<CustomExercises>,
    mut motion_import: ResMut<MotionImportState>,
) {
    if !state.auto_save_enabled() || state.auto_save_done() {
        return;
    }
    if state.phase() != VideoImportPhase::Previewing || state.draft().is_none() {
        return;
    }
    apply_dev_overrides(&mut state);
    state.mark_auto_save_done();
    let timestamp = chrono::Local::now().timestamp();
    match state.confirm_save(&mut library, timestamp) {
        Ok(ids) => {
            if let Some(notice) = state.notice().map(str::to_string) {
                motion_import.show_notice(notice, false);
            }
            let joined = ids
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>()
                .join("、");
            info!("已导入并保存本地自定义动作：{joined}");
            dirty.0 = true;
        }
        Err(message) => warn!("自动保存导入动作未完成：{message}"),
    }
}

fn rebuild_if_dirty(
    mut commands: Commands,
    mut dirty: ResMut<VideoImportUiDirty>,
    state: Res<VideoImportState>,
    roots: Query<Entity, With<VideoImportRoot>>,
) {
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    for root in &roots {
        commands.entity(root).despawn();
    }
    spawn_page(&mut commands, &state);
}

fn commit_inputs(state: &mut VideoImportState, inputs: &Query<(&VideoImportInput, &EditableText)>) {
    for (kind, input) in inputs {
        let value = input.value().to_string();
        match kind {
            VideoImportInput::RangeStart => {
                if value != state.range_start_text() {
                    state.set_range_start_text(value);
                }
            }
            VideoImportInput::RangeEnd => {
                if value != state.range_end_text() {
                    state.set_range_end_text(value);
                }
            }
            VideoImportInput::Name => {
                let current = state.draft().map(|draft| draft.name_zh.clone());
                if current.as_deref().is_some_and(|name| name != value) {
                    state.set_name(value);
                }
            }
            VideoImportInput::Tips => {
                let current = state.draft().map(|draft| draft.tips_raw.clone());
                if current.as_deref().is_some_and(|tips| tips != value) {
                    state.set_tips_raw(value);
                }
            }
        }
    }
}

fn sync_inputs(
    mut state: ResMut<VideoImportState>,
    inputs: Query<(&VideoImportInput, &EditableText)>,
) {
    commit_inputs(&mut state, &inputs);
}

#[allow(
    clippy::too_many_arguments,
    reason = "a single observer receives every resource the import actions touch"
)]
fn on_action(
    trigger: On<PointerClick>,
    actions: Query<&VideoImportAction>,
    inputs: Query<(&VideoImportInput, &EditableText)>,
    mut state: ResMut<VideoImportState>,
    mut dirty: ResMut<VideoImportUiDirty>,
    mut picker: ResMut<VideoImportPicker>,
    mut library: ResMut<CustomExercises>,
    mut motion_import: ResMut<MotionImportState>,
    session: Res<AppSession>,
    mut launch: ResMut<WorkoutLaunch>,
    mut tab: ResMut<PlanTab>,
    mut next_screen: ResMut<NextState<Screen>>,
    mut timeline: ResMut<DemoClock>,
    mut orbit: ResMut<OrbitCamera>,
) {
    let Ok(action) = actions.get(trigger.event().entity) else {
        return;
    };
    match *action {
        VideoImportAction::BackToActions => {
            *tab = PlanTab::Actions;
            next_screen.set(Screen::Plan);
        }
        VideoImportAction::ReturnToActions => {
            *tab = PlanTab::Actions;
            next_screen.set(Screen::Plan);
        }
        VideoImportAction::OpenVideoPicker => {
            picker.open();
        }
        VideoImportAction::ToggleManualRange => {
            commit_inputs(&mut state, &inputs);
            let next = !state.manual_range();
            state.set_manual_range_enabled(next);
            dirty.0 = true;
        }
        VideoImportAction::ToggleCollectionMode => {
            commit_inputs(&mut state, &inputs);
            state.toggle_collection_mode();
            dirty.0 = true;
        }
        VideoImportAction::SelectCandidate(index) => {
            commit_inputs(&mut state, &inputs);
            state.select_candidate(index);
            dirty.0 = true;
        }
        VideoImportAction::ToggleCandidate(index) => {
            commit_inputs(&mut state, &inputs);
            state.toggle_candidate_checked(index);
            dirty.0 = true;
        }
        VideoImportAction::SelectRep(rank) => {
            commit_inputs(&mut state, &inputs);
            if let Err(message) = state.select_rep_rank(rank) {
                info!("{message}");
            }
            dirty.0 = true;
        }
        VideoImportAction::StartExtraction => {
            commit_inputs(&mut state, &inputs);
            match state.begin_extraction() {
                Ok(request) => {
                    state.attach_task(ExtractionTask::spawn(request));
                    info!("开始后台视频解析");
                    dirty.0 = true;
                }
                Err(message) => {
                    info!("{message}");
                }
            }
        }
        VideoImportAction::CancelExtraction => {
            if state.phase() == VideoImportPhase::Extracting {
                if state.failure().is_some() {
                    state.complete_cancellation();
                    dirty.0 = true;
                } else {
                    state.request_cancel();
                }
            }
        }
        VideoImportAction::RetryExtraction => {
            if state.failure().is_some() {
                match state.retry_extraction() {
                    Ok(request) => {
                        state.attach_task(ExtractionTask::spawn(request));
                        info!("重试后台视频解析");
                        dirty.0 = true;
                    }
                    Err(message) => info!("{message}"),
                }
            }
        }
        VideoImportAction::DiscardDraft => {
            state.discard_draft();
            dirty.0 = true;
        }
        VideoImportAction::ResetLoop => state.reset_loop(),
        VideoImportAction::SetsMinus => state.adjust_sets(-1),
        VideoImportAction::SetsPlus => state.adjust_sets(1),
        VideoImportAction::RepsMinus => state.adjust_reps(-1),
        VideoImportAction::RepsPlus => state.adjust_reps(1),
        VideoImportAction::TempoMinus => state.adjust_tempo(-1),
        VideoImportAction::TempoPlus => state.adjust_tempo(1),
        VideoImportAction::ToggleMirror => state.toggle_mirror(),
        VideoImportAction::LoopStartMinus => state.adjust_loop_start(-1),
        VideoImportAction::LoopStartPlus => state.adjust_loop_start(1),
        VideoImportAction::LoopEndMinus => state.adjust_loop_end(-1),
        VideoImportAction::LoopEndPlus => state.adjust_loop_end(1),
        VideoImportAction::ConfirmSave => {
            commit_inputs(&mut state, &inputs);
            let timestamp = chrono::Local::now().timestamp();
            match state.confirm_save(&mut library, timestamp) {
                Ok(ids) => {
                    if let Some(notice) = state.notice().map(str::to_string) {
                        motion_import.show_notice(notice, false);
                    }
                    let joined = ids
                        .iter()
                        .map(|id| id.as_str())
                        .collect::<Vec<_>>()
                        .join("、");
                    info!("已导入并保存本地自定义动作：{joined}");
                    dirty.0 = true;
                }
                Err(message) => info!("{message}"),
            }
        }
        VideoImportAction::LaunchNow => {
            let Some(id) = state.last_saved() else {
                return;
            };
            let (sets, reps) = library
                .metadata(id)
                .map(|metadata| (metadata.default_sets, metadata.default_reps))
                .unwrap_or((3, 12));
            let quick_start = QuickStart::new(id, sets, reps, session.quick_start().rest_seconds());
            if library.supports_camera_counting(id) {
                launch.request(quick_start);
            } else {
                launch.request_demo_only(quick_start);
            }
            next_screen.set(session.workout_entry_screen());
        }
        VideoImportAction::PausePlayback => {
            timeline.0.toggle_playing();
        }
        VideoImportAction::ToggleRate => {
            let next = if timeline.0.rate() < 0.999 {
                1.0
            } else {
                SLOW_MOTION_RATE
            };
            timeline.0.set_rate(next);
        }
        VideoImportAction::Preset(preset) => orbit.set_preset(preset),
        VideoImportAction::ResetView => orbit.reset_view(),
    }
}

#[allow(
    clippy::type_complexity,
    reason = "one disjoint query per toggled UI panel keeps panel visibility syncable without rebuilds"
)]
fn sync_panels(
    state: Res<VideoImportState>,
    mut phase_panels: Query<(&PhasePanel, &mut Node)>,
    mut preview_columns: Query<&mut Node, (With<PreviewColumns>, Without<PhasePanel>)>,
    mut manual_rows: Query<
        &mut Node,
        (
            With<ManualRangeRow>,
            Without<PhasePanel>,
            Without<PreviewColumns>,
        ),
    >,
    mut failure_cards: Query<
        &mut Node,
        (
            With<FailureCard>,
            Without<PhasePanel>,
            Without<PreviewColumns>,
            Without<ManualRangeRow>,
        ),
    >,
) {
    let phase = state.phase();
    for (panel, mut node) in &mut phase_panels {
        let visible = phase_visible(phase, *panel);
        let next = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != next {
            node.display = next;
        }
    }
    let show_preview = matches!(
        phase,
        VideoImportPhase::Previewing | VideoImportPhase::Saved
    );
    for mut node in &mut preview_columns {
        let next = if show_preview {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != next {
            node.display = next;
        }
    }
    let manual_display = if state.manual_range() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut manual_rows {
        if node.display != manual_display {
            node.display = manual_display;
        }
    }
    let failure_display = if state.failure().is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut failure_cards {
        if node.display != failure_display {
            node.display = failure_display;
        }
    }
}

fn sync_progress(state: Res<VideoImportState>, mut fills: Query<&mut Node, With<ProgressFill>>) {
    let fraction = state
        .progress()
        .map_or(0.0, |progress| progress.overall_fraction)
        .clamp(0.0, 1.0);
    let width = Val::Percent(fraction * 100.0);
    for mut node in &mut fills {
        if node.width != width {
            node.width = width;
        }
    }
}

fn sync_preview_clock(mut state: ResMut<VideoImportState>, mut timeline: ResMut<DemoClock>) {
    if !state.clock_needs_sync() {
        return;
    }
    let duration = state
        .preview_track()
        .map(ClipPoseTrack::cycle_seconds)
        .unwrap_or(1.0);
    let rate = timeline.0.rate();
    let playing = timeline.0.is_playing();
    let mut next = DemoTimeline::new(duration);
    next.set_rate(rate);
    if !playing {
        next.pause();
    }
    timeline.0 = next;
    state.mark_clock_applied();
}

fn sync_texts(
    state: Res<VideoImportState>,
    timeline: Res<DemoClock>,
    mut texts: Query<(&DynamicText, &mut Text)>,
) {
    for (kind, mut text) in &mut texts {
        let next = dynamic_text(*kind, &state, &timeline);
        if text.as_str() != next {
            **text = next;
        }
    }
}

fn dynamic_text(kind: DynamicText, state: &VideoImportState, timeline: &DemoClock) -> String {
    match kind {
        DynamicText::StepBadge => state.phase().step_label().to_string(),
        DynamicText::Notice => state.notice().unwrap_or("").to_string(),
        DynamicText::FileMeta => match state.video() {
            Some(video) => format!(
                "已选视频：{} · {}",
                video.display_name,
                video.metadata_line()
            ),
            None => "尚未选择本地视频。".to_string(),
        },
        DynamicText::FileError => state.file_error().unwrap_or("").to_string(),
        DynamicText::RangeModeLabel => {
            if state.manual_range() {
                video_import::LABEL_MANUAL_RANGE.to_string()
            } else {
                video_import::LABEL_AUTO_RANGE.to_string()
            }
        }
        DynamicText::RangeToggleLabel => {
            if state.manual_range() {
                video_import::LABEL_TOGGLE_AUTO_RANGE.to_string()
            } else {
                video_import::LABEL_TOGGLE_MANUAL_RANGE.to_string()
            }
        }
        DynamicText::RangeHint => {
            if state.manual_range() {
                "手动填写长视频里单个动作的起止秒数（例如 1017 到 1029）；后台只读取这段切片，再自动选出完整周期。".to_string()
            } else {
                "保留默认自动单周期切分：整段视频交给后台分析，自动选出最稳定的一个完整动作周期；长合集建议改为手动填写起止秒数。".to_string()
            }
        }
        DynamicText::RangeError => state.range_error().unwrap_or("").to_string(),
        DynamicText::RangeSummary => match state.video() {
            None => "选择视频后会在这里显示时长与分辨率。".to_string(),
            Some(video) if !state.manual_range() => format!(
                "当前区间：0.00–{:.2} 秒（整段视频，共 {:.2} 秒）",
                video.duration_sec, video.duration_sec
            ),
            Some(_) => {
                let start = state.range_start_text().trim().parse::<f32>();
                let end = state.range_end_text().trim().parse::<f32>();
                match (start, end) {
                    (Ok(start), Ok(end)) if start.is_finite() && end.is_finite() => format!(
                        "当前填写区间：{start:.2}–{end:.2} 秒（共 {:.2} 秒）",
                        end - start
                    ),
                    _ => "请填写有效的起止秒数。".to_string(),
                }
            }
        },
        DynamicText::ExtractSourceMeta => match (state.video(), state.range_bounds()) {
            (Some(video), Some((start, end))) => format!(
                "来源视频：{} · 解析区间 {start:.2}–{end:.2} 秒",
                video.display_name
            ),
            _ => String::new(),
        },
        DynamicText::StageLabel => match state.progress() {
            Some(progress) => format!("当前阶段：{}", progress.stage.label_zh()),
            None => "当前阶段：准备".to_string(),
        },
        DynamicText::PercentLabel => match state.progress() {
            Some(progress) => format!("{:.0}%", progress.overall_fraction.clamp(0.0, 1.0) * 100.0),
            None => "0%".to_string(),
        },
        DynamicText::ProgressDetail => {
            if state.is_cancelling() {
                "正在取消解析…".to_string()
            } else {
                match state.progress() {
                    Some(progress) => progress.message.clone(),
                    None => String::new(),
                }
            }
        }
        DynamicText::AcceleratorLabel => match state.progress() {
            Some(progress) => video_import::acceleration_line(&progress.acceleration),
            None => "加速后端：检测中…".to_string(),
        },
        DynamicText::ThroughputLabel => match state.progress() {
            Some(progress) => video_import::throughput_line(progress.throughput),
            None => video_import::throughput_line(ThroughputEstimate::default()),
        },
        DynamicText::FailureTitle => state.failure().map_or_else(
            || video_import::EXTRACT_NOT_FINISHED.to_string(),
            video_import::failure_summary,
        ),
        DynamicText::FailureMessage => state
            .failure()
            .map_or_else(String::new, |failure| failure.message.clone()),
        DynamicText::FailureGuidance => state
            .failure()
            .map_or_else(String::new, |failure| failure.guidance.clone()),
        DynamicText::FailureModelHint => state.failure().map_or_else(
            || MODEL_HINT.to_string(),
            |failure| {
                if failure.is_model_issue() {
                    MODEL_HINT.to_string()
                } else {
                    "请确认视频文件完整、人物全身入镜后再重试；也可以回到第 1 步调整起止区间。"
                        .to_string()
                }
            },
        ),
        DynamicText::DraftMeta => {
            if let Some(collection) = state.collection() {
                if let (Some(candidate), Some(cluster), Some(rep)) = (
                    collection.selected_candidate(),
                    collection.selected_cluster(),
                    collection.selected_rep(),
                ) {
                    format!(
                        "当前预览：{} · 第 {}/{} 高分候选周期 · 原片 {} 关键帧 · 当前单周期 {:.2} 秒 · 质量指数 {:.2}",
                        video_import::candidate_title_line(cluster),
                        rep.rank + 1,
                        cluster.best_reps.len(),
                        candidate.draft.base_frame_count(),
                        candidate.draft.preview_clip.cycle_seconds,
                        rep.quality.quality
                    )
                } else {
                    String::new()
                }
            } else {
                match state.draft() {
                    Some(draft) => {
                        let confidence = state
                            .stats()
                            .map(|stats| format!(" · 平均置信度 {:.2}", stats.average_confidence))
                            .unwrap_or_default();
                        format!(
                            "来源 {} · 原片 {} 关键帧 · {:.1} FPS · 当前单周期 {:.2} 秒{confidence}",
                            draft.source_name,
                            draft.base_frame_count(),
                            draft.base_clip.fps,
                            draft.preview_clip.cycle_seconds
                        )
                    }
                    None => String::new(),
                }
            }
        }
        DynamicText::LoopSummary => state
            .draft()
            .map(video_import::loop_range_caption)
            .unwrap_or_default(),
        DynamicText::LoopStartValue => match state.draft() {
            Some(draft) => format!("第 {} 帧", draft.loop_start_frame + 1),
            None => "-".to_string(),
        },
        DynamicText::LoopEndValue => match state.draft() {
            Some(draft) => format!("第 {} 帧", draft.loop_end_frame + 1),
            None => "-".to_string(),
        },
        DynamicText::TrimError => state
            .draft()
            .and_then(|draft| draft.trim_error.clone())
            .unwrap_or_default(),
        DynamicText::SetsValue => match state.draft() {
            Some(draft) => format!("{} 组", draft.default_sets),
            None => format!("{CUSTOM_SETS_MIN}–{CUSTOM_SETS_MAX} 组"),
        },
        DynamicText::RepsValue => match state.draft() {
            Some(draft) => format!("{} 次", draft.default_reps),
            None => format!("{CUSTOM_REPS_MIN}–{CUSTOM_REPS_MAX} 次"),
        },
        DynamicText::TempoValue => match state.draft() {
            Some(draft) => format!("{} 秒 / 次", draft.tempo_seconds),
            None => format!("{CUSTOM_TEMPO_MIN}–{CUSTOM_TEMPO_MAX} 秒"),
        },
        DynamicText::MirrorValue => match state.draft() {
            Some(draft) if draft.mirrored => "已开启 · 左右对调播放".to_string(),
            Some(_) => "未开启 · 按原方向播放".to_string(),
            None => String::new(),
        },
        DynamicText::SaveError => state
            .draft()
            .and_then(|draft| draft.save_error.clone())
            .unwrap_or_default(),
        DynamicText::SavedSummary => {
            if let Some(collection) = state.collection()
                && !collection.saved_ids.is_empty()
            {
                format!(
                    "已保存到本机自定义动作库：{} 个动作（{}）。",
                    collection.saved_ids.len(),
                    collection.saved_names.join("、")
                )
            } else if state.last_saved_name().is_empty() {
                "已保存到本机自定义动作库。".to_string()
            } else {
                format!("已保存到本机自定义动作库：{}。", state.last_saved_name())
            }
        }
        DynamicText::SavedDetail => {
            if let Some(collection) = state.collection()
                && !collection.saved_ids.is_empty()
            {
                let ids = collection
                    .saved_ids
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join("、");
                format!("动作编号 {ids} · 重启应用后仍然保留，可在动作清单里继续查看或安排训练日。")
            } else if let Some(id) = state.last_saved() {
                format!(
                    "动作编号 {} · 重启应用后仍然保留，可在动作清单里继续查看或安排训练日。",
                    id.as_str()
                )
            } else {
                "重启应用后仍然保留，可在动作清单里继续查看或安排训练日。".to_string()
            }
        }
        DynamicText::PlayLabel => {
            if timeline.0.is_playing() {
                video_import::LABEL_PAUSE.to_string()
            } else {
                video_import::LABEL_PLAY.to_string()
            }
        }
        DynamicText::RateLabel => {
            if timeline.0.rate() < 0.999 {
                video_import::LABEL_NORMAL_RATE.to_string()
            } else {
                video_import::LABEL_SLOW.to_string()
            }
        }
    }
}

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
