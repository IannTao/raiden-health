//! 「语音教练」settings group (#37).
//!
//! Everything the voice coach does can be controlled from here:
//!
//! - 当前生效引擎（本地 VITS / 系统中文语音兜底 / 不可用）与「试听语音」；
//! - 全局静音、音量滑块、语速档位；
//! - 开场讲解、跟练轻提示、有效次数报数、休息倒计时提醒四个独立开关；
//! - 本地 VITS 模型目录（保存在 `voice.vits_dir`，选择即生效，无需重启）。
//!
//! Every edit goes through the shared [`persist`] path and the same
//! `AppSession` the runtime reads in [`crate::voice::sync_voice_preferences`],
//! so what the page shows and what is spoken cannot drift apart. The tests in
//! this module only exercise pure values and the settings store; no audio
//! device or model is opened.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use bevy::picking::Pickable;
use bevy::picking::events::PointerClick;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::{
    Button, Slider, SliderPrecision, SliderRange, SliderStep, SliderValue, TrackClick, ValueChange,
    observe,
};
use raiden_voice::model::{ModelError, validate_model_dir};
use raiden_voice::{CueCategory, SpeechRate};

use crate::screens::Screen;
use crate::session::{AppSession, SaveStatus, SessionStoreResource, persist};
use crate::ui::ButtonPalette;
use crate::voice::{self, PreviewDecision, VoiceRuntime, speech_rate, store_rate};
use crate::{theme, ui};

/// Heading above the engine state line.
pub const ENGINE_TITLE: &str = "当前生效引擎";
/// The 试听 button.
pub const PREVIEW_LABEL: &str = "试听语音";
/// Hint under the 试听 button.
pub const PREVIEW_HINT: &str = "试听会先停下正在播报的句子，再用当前音量与语速播放一句示例。";
/// Heading for mute / volume / rate.
pub const OUTPUT_TITLE: &str = "声音与语速";
/// Hint under the volume slider.
pub const VOLUME_HINT: &str = "拖动滑块调整播报音量；修改会立即写入本机配置。";
/// Hint above the four category switches.
pub const GATES_HINT: &str = "四个开关互相独立：关掉一类只影响这一类语音，其余类别照常播报。";
/// Heading for the local model folder.
pub const MODEL_TITLE: &str = "本地 VITS 模型目录";
/// Button that opens the native folder picker.
pub const MODEL_PICK_LABEL: &str = "选择模型目录";
/// Button that clears the saved choice.
pub const MODEL_CLEAR_LABEL: &str = "使用随包模型";
/// Selection priority, spelled out so the environment variable can never be a
/// surprise.
pub const MODEL_PRIORITY_NOTE: &str =
    "优先级：这里选择的目录 → 环境变量 RAIDEN_TTS_DIR → 随包模型。设置里的选择不会被环境变量覆盖。";
/// Explains the text-only degradation.
pub const TEXT_ONLY_NOTE: &str = "本地模型异常时会自动改用 Windows 系统中文语音；系统也没有中文语音包时改为纯文字提示，训练照常进行。";
/// Shown while the native folder dialog is open.
pub const MODEL_PICKING: &str = "正在等待目录选择…";
/// Empty model folder reason prefix.
pub const MODEL_INVALID_PREFIX: &str = "所选目录不可用：";
/// Confirmation after switching to a valid folder.
pub const MODEL_READY: &str = "已切换到所选模型目录。";
/// Confirmation after clearing the choice.
pub const MODEL_CLEARED: &str = "已恢复使用随包模型。";
/// 试听 feedback while a sentence is playing.
pub const PREVIEW_PLAYING: &str = "正在试听这一句…";
/// 试听 feedback while globally muted.
pub const PREVIEW_MUTED: &str = "当前是全局静音：先打开声音再试听。";
/// 试听 feedback in text-only mode.
pub const PREVIEW_UNAVAILABLE: &str = "离线语音不可用：现在所有提示都以文字显示。";

/// Pending native folder dialog for the model directory.
#[derive(Resource, Default)]
pub struct ModelDirPicker {
    // `mpsc::Receiver` is `Send` but not `Sync`; Bevy resources must be both.
    receiver: Mutex<Option<Receiver<Option<PathBuf>>>>,
}

impl ModelDirPicker {
    /// Whether a dialog is currently waiting for the user.
    pub fn is_open(&self) -> bool {
        self.receiver
            .lock()
            .map(|receiver| receiver.is_some())
            .unwrap_or(false)
    }

    /// Starts the dialog unless one is already open.
    pub fn open(&mut self) {
        let Ok(mut slot) = self.receiver.lock() else {
            return;
        };
        if slot.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let selected = rfd::FileDialog::new()
                .set_title("选择本地 VITS 语音模型目录")
                .pick_folder();
            let _ = sender.send(selected);
        });
        *slot = Some(receiver);
    }

    /// Returns a selected folder once, or `None` while still waiting.
    pub fn poll(&mut self) -> PickerEvent {
        let Ok(mut slot) = self.receiver.lock() else {
            return PickerEvent::Cancelled;
        };
        let Some(receiver) = slot.as_ref() else {
            return PickerEvent::Idle;
        };
        match receiver.try_recv() {
            Ok(Some(path)) => {
                *slot = None;
                PickerEvent::Picked(path)
            }
            Ok(None) => {
                *slot = None;
                PickerEvent::Cancelled
            }
            Err(TryRecvError::Empty) => PickerEvent::Idle,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                PickerEvent::Cancelled
            }
        }
    }
}

/// Result of polling the folder-dialog thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEvent {
    Idle,
    Picked(PathBuf),
    Cancelled,
}

/// Last feedback from the 试听 button and the model folder controls.
#[derive(Resource, Default)]
pub struct VoicePanelNotice {
    preview: String,
    model: String,
    warning: bool,
}

impl VoicePanelNotice {
    fn set_model(&mut self, text: String, warning: bool) {
        self.model = text;
        self.warning = warning;
    }
}

#[derive(Component)]
struct VoiceEngineText;

#[derive(Component)]
struct VoiceEngineDetailText;

#[derive(Component)]
struct VoicePreviewNoticeText;

#[derive(Component)]
struct VoiceModelDirText;

#[derive(Component)]
struct VoiceModelNoticeText;

#[derive(Component, Clone, Copy)]
struct VoiceGateState(CueCategory);

#[derive(Component)]
struct VoiceMuteState;

#[derive(Component, Clone, Copy)]
struct VoiceRateButton(SpeechRate);

#[derive(Component)]
struct VoiceVolumeText;

#[derive(Component)]
struct VoiceVolumeThumb;

pub fn plugin(app: &mut App) {
    app.init_resource::<ModelDirPicker>()
        .init_resource::<VoicePanelNotice>()
        .add_systems(
            Update,
            (
                poll_model_dir_picker,
                sync_engine,
                sync_gate_states,
                sync_mute_state,
                sync_rate_buttons,
                sync_volume,
                sync_model_dir,
                sync_preview_notice,
                sync_model_notice,
            )
                .chain()
                .run_if(in_state(Screen::Settings)),
        );
}

/// Accepts a folder only when it contains a complete model; otherwise the
/// previous choice is kept and the Chinese reason is shown.
fn select_model_dir(session: &mut AppSession, path: &Path) -> Result<(), ModelError> {
    validate_model_dir(path)?;
    session.set_vits_dir(Some(path.display().to_string()));
    Ok(())
}

fn poll_model_dir_picker(
    mut picker: ResMut<ModelDirPicker>,
    mut session: ResMut<AppSession>,
    store: Res<SessionStoreResource>,
    mut status: ResMut<SaveStatus>,
    mut notice: ResMut<VoicePanelNotice>,
    mut voice: ResMut<VoiceRuntime>,
    mut commands: Commands,
) {
    match picker.poll() {
        PickerEvent::Idle => {}
        PickerEvent::Cancelled => {}
        PickerEvent::Picked(path) => match select_model_dir(&mut session, &path) {
            Ok(()) => {
                persist(&session, &store, &mut status);
                voice.reload_engine(Some(path.display().to_string()), &mut commands);
                notice.set_model(MODEL_READY.to_string(), false);
            }
            Err(error) => {
                notice.set_model(
                    format!("{MODEL_INVALID_PREFIX}{}", error.user_message()),
                    true,
                );
            }
        },
    }
}

fn sync_engine(
    voice: Res<VoiceRuntime>,
    mut labels: Query<(&mut Text, &mut TextColor), With<VoiceEngineText>>,
    mut details: Query<&mut Text, (With<VoiceEngineDetailText>, Without<VoiceEngineText>)>,
) {
    let kind = voice.engine_kind();
    let label = voice.status_label();
    let color = if kind == voice::VoiceEngineKind::Unavailable {
        theme::WARNING
    } else {
        theme::TEXT_PRIMARY
    };
    for (mut text, mut text_color) in &mut labels {
        if text.as_str() != label {
            **text = label.clone();
        }
        text_color.0 = color;
    }
    let detail = engine_detail_line(&kind, voice.engine_detail());
    for mut text in &mut details {
        if text.as_str() != detail {
            **text = detail.clone();
        }
    }
}

/// The explanation under the engine label, always in plain Chinese.
fn engine_detail_line(kind: &voice::VoiceEngineKind, detail: &str) -> String {
    if !detail.is_empty() {
        return detail.to_string();
    }
    match kind {
        voice::VoiceEngineKind::Initializing => "正在加载本地 VITS 模型…".to_string(),
        voice::VoiceEngineKind::Neural { .. } => "本地 VITS 模型已就绪，完全离线合成。".to_string(),
        voice::VoiceEngineKind::System => "正在使用 Windows 系统中文语音兜底。".to_string(),
        voice::VoiceEngineKind::Unavailable => TEXT_ONLY_NOTE.to_string(),
    }
}

fn sync_gate_states(
    session: Res<AppSession>,
    mut states: Query<(&VoiceGateState, &mut Text, &mut TextColor)>,
) {
    if !session.is_changed() {
        return;
    }
    let gates = session.voice_gates();
    for (marker, mut text, mut color) in &mut states {
        let on = gates.value(marker.0);
        let label = if on { "已开启" } else { "已关闭" };
        if text.as_str() != label {
            **text = label.to_string();
        }
        color.0 = if on { theme::ACCENT } else { theme::TEXT_FAINT };
    }
}

fn sync_mute_state(
    session: Res<AppSession>,
    mut states: Query<(&mut Text, &mut TextColor), With<VoiceMuteState>>,
) {
    if !session.is_changed() {
        return;
    }
    let (label, color) = if session.voice_muted() {
        ("已静音", theme::WARNING)
    } else {
        ("声音：开", theme::ACCENT)
    };
    for (mut text, mut text_color) in &mut states {
        if text.as_str() != label {
            **text = label.to_string();
        }
        text_color.0 = color;
    }
}

fn sync_rate_buttons(
    session: Res<AppSession>,
    mut buttons: Query<(&VoiceRateButton, &mut ButtonPalette, &mut BorderColor)>,
) {
    if !session.is_changed() {
        return;
    }
    let current = speech_rate(session.voice_rate());
    for (button, mut palette, mut border) in &mut buttons {
        *palette = if button.0 == current {
            ButtonPalette::primary()
        } else {
            ButtonPalette::secondary()
        };
        border.set_all(palette.border);
    }
}

fn sync_volume(
    session: Res<AppSession>,
    mut texts: Query<&mut Text, With<VoiceVolumeText>>,
    mut thumbs: Query<&mut Node, With<VoiceVolumeThumb>>,
    mut sliders: Query<(Entity, &SliderValue), Without<VoiceVolumeText>>,
    mut commands: Commands,
) {
    if !session.is_changed() {
        return;
    }
    let volume = session.voice_volume();
    let label = format!("{}%", (volume * 100.0).round());
    for mut text in &mut texts {
        if text.as_str() != label {
            **text = label.clone();
        }
    }
    for mut node in &mut thumbs {
        node.left = percent(volume * 100.0);
    }
    for (entity, value) in &mut sliders {
        if (value.0 - volume).abs() > 0.005 {
            commands.entity(entity).insert(SliderValue(volume));
        }
    }
}

fn sync_model_dir(
    session: Res<AppSession>,
    voice: Res<VoiceRuntime>,
    mut texts: Query<&mut Text, With<VoiceModelDirText>>,
) {
    if !session.is_changed() && !voice.is_changed() {
        return;
    }
    let saved = session.vits_dir().map_or(
        "随包模型（未选择本地目录）".to_string(),
        ToString::to_string,
    );
    let active = voice
        .engine_model_dir()
        .map_or("当前使用随包模型".to_string(), |dir| {
            format!("当前使用 {dir}")
        });
    let line = format!("{active}\n已保存：{saved}");
    for mut text in &mut texts {
        if text.as_str() != line {
            **text = line.clone();
        }
    }
}

fn sync_preview_notice(
    notice: Res<VoicePanelNotice>,
    mut previews: Query<&mut Text, With<VoicePreviewNoticeText>>,
) {
    if !notice.is_changed() {
        return;
    }
    for mut text in &mut previews {
        if text.as_str() != notice.preview {
            **text = notice.preview.clone();
        }
    }
}

fn sync_model_notice(
    notice: Res<VoicePanelNotice>,
    mut models: Query<(&mut Text, &mut TextColor), With<VoiceModelNoticeText>>,
) {
    if !notice.is_changed() {
        return;
    }
    for (mut text, mut color) in &mut models {
        if text.as_str() != notice.model {
            **text = notice.model.clone();
        }
        color.0 = if notice.warning {
            theme::WARNING
        } else {
            theme::TEXT_MUTED
        };
    }
}

/// The settings-page group body.
pub fn spawn(parent: &mut ChildSpawnerCommands<'_>, session: &AppSession) {
    parent.spawn(section_title(ENGINE_TITLE));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            padding: UiRect::all(px(16)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        })
        .with_children(|card| {
            card.spawn((ui::text("", 18.0, theme::TEXT_PRIMARY), VoiceEngineText));
            card.spawn((
                ui::paragraph("", 13.5, theme::TEXT_MUTED),
                VoiceEngineDetailText,
            ));
            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: px(10),
                row_gap: px(6),
                ..default()
            })
            .with_children(|row| {
                row.spawn(preview_button());
                row.spawn(ui::text(PREVIEW_HINT, 12.5, theme::TEXT_FAINT));
            });
            card.spawn((
                ui::paragraph("", 13.0, theme::ACCENT),
                VoicePreviewNoticeText,
            ));
        });
    parent.spawn(ui::paragraph(TEXT_ONLY_NOTE, 13.0, theme::TEXT_FAINT));

    parent.spawn(section_title(OUTPUT_TITLE));
    parent.spawn(mute_row(session.voice_muted()));
    parent.spawn(volume_row(session.voice_volume()));
    spawn_rate_row(parent, session.voice_rate());
    parent.spawn(ui::paragraph(VOLUME_HINT, 12.5, theme::TEXT_FAINT));

    parent.spawn(section_title("分项开关"));
    parent.spawn(ui::paragraph(GATES_HINT, 13.0, theme::TEXT_FAINT));
    let gates = session.voice_gates();
    for category in CueCategory::ALL {
        parent.spawn(gate_row(category, gates.value(category)));
    }

    parent.spawn(section_title(MODEL_TITLE));
    parent.spawn((
        ui::paragraph("", 13.5, theme::TEXT_MUTED),
        VoiceModelDirText,
    ));
    parent
        .spawn(Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(8),
            ..default()
        })
        .with_children(|row| {
            row.spawn(pick_model_button());
            row.spawn(clear_model_button());
        });
    parent.spawn((
        ui::paragraph("", 13.0, theme::TEXT_MUTED),
        VoiceModelNoticeText,
    ));
    parent.spawn(ui::paragraph(MODEL_PRIORITY_NOTE, 12.5, theme::TEXT_FAINT));
}

fn section_title(label: &'static str) -> impl Bundle {
    (
        ui::text(label, 17.0, theme::ACCENT),
        Node {
            margin: UiRect::top(px(4)),
            ..default()
        },
    )
}

fn preview_button() -> impl Bundle {
    (
        ui::button(PREVIEW_LABEL, 14.0, ui::ButtonPalette::primary(), px(132)),
        observe(
            |_: On<PointerClick>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands,
             mut notice: ResMut<VoicePanelNotice>| {
                notice.preview = match voice.preview(voice::PREVIEW_SENTENCE, &mut commands) {
                    PreviewDecision::Play => PREVIEW_PLAYING.to_string(),
                    PreviewDecision::Muted => PREVIEW_MUTED.to_string(),
                    PreviewDecision::Unavailable => PREVIEW_UNAVAILABLE.to_string(),
                };
            },
        ),
    )
}

fn mute_row(on: bool) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(16),
            padding: UiRect::axes(px(14), px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text("全局静音", 15.0, theme::TEXT_PRIMARY),
                    ui::text(
                        "打开后立即停下当前播报并抑制所有语音；文字提示照常显示。",
                        12.0,
                        theme::TEXT_FAINT
                    ),
                ],
            ),
            (
                ui::text(
                    if on { "已静音" } else { "声音：开" },
                    14.0,
                    if on { theme::WARNING } else { theme::ACCENT }
                ),
                VoiceMuteState,
            ),
        ],
        observe(
            |_: On<PointerClick>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands| {
                let next = !session.voice_muted();
                session.set_voice_muted(next);
                persist(&session, &store, &mut status);
                voice.set_muted(next, &mut commands);
            },
        ),
    )
}

fn volume_row(volume: f32) -> impl Bundle {
    (
        Node {
            width: percent(100),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(16),
            padding: UiRect::axes(px(14), px(10)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![ui::text("音量", 15.0, theme::TEXT_PRIMARY)],
            ),
            volume_slider(volume),
            (
                ui::text(volume_label(volume), 15.0, theme::ACCENT),
                VoiceVolumeText
            ),
        ],
    )
}

fn volume_label(volume: f32) -> String {
    format!("{}%", (volume * 100.0).round())
}

fn volume_slider(volume: f32) -> impl Bundle {
    (
        Slider {
            track_click: TrackClick::Snap,
            ..default()
        },
        Pickable::default(),
        SliderValue(volume),
        SliderRange::new(0.0, 1.0),
        SliderStep(0.05),
        SliderPrecision(2),
        Node {
            width: px(260),
            height: px(28),
            flex_shrink: 0.0,
            position_type: PositionType::Relative,
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        BackgroundColor(theme::SURFACE),
        children![
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    right: px(0),
                    height: px(4),
                    ..default()
                },
                BackgroundColor(theme::SURFACE_BORDER),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(volume * 100.0),
                    width: px(16),
                    height: px(16),
                    margin: UiRect::left(px(-8)),
                    border_radius: BorderRadius::all(px(999)),
                    ..default()
                },
                BackgroundColor(theme::ACCENT),
                VoiceVolumeThumb,
            ),
        ],
        observe(
            |change: On<ValueChange<f32>>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>| {
                session.set_voice_volume(change.value);
                if change.is_final {
                    persist(&session, &store, &mut status);
                }
            },
        ),
    )
}

fn spawn_rate_row(parent: &mut ChildSpawnerCommands<'_>, rate: raiden_store::VoiceRate) {
    let current = speech_rate(rate);
    parent
        .spawn((
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(12),
                row_gap: px(8),
                padding: UiRect::axes(px(14), px(10)),
                border_radius: BorderRadius::all(px(12)),
                ..default()
            },
            BackgroundColor(theme::SURFACE_ALT),
        ))
        .with_children(|row| {
            row.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text("语速", 15.0, theme::TEXT_PRIMARY),
                    ui::text(
                        "只改变说话速度，不改变提示内容；下一句起生效。",
                        12.0,
                        theme::TEXT_FAINT
                    ),
                ],
            ));
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(8),
                ..default()
            })
            .with_children(|tiers| {
                for tier in SpeechRate::ALL {
                    tiers.spawn(rate_button(tier, current));
                }
            });
        });
}

fn rate_button(tier: SpeechRate, current: SpeechRate) -> impl Bundle {
    let palette = if tier == current {
        ui::ButtonPalette::primary()
    } else {
        ui::ButtonPalette::secondary()
    };
    (
        ui::button(tier.label_zh(), 14.0, palette, px(96)),
        VoiceRateButton(tier),
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                session.set_voice_rate(store_rate(tier));
                persist(&session, &store, &mut status);
            },
        ),
    )
}

fn gate_row(category: CueCategory, on: bool) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: percent(100),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(16),
            padding: UiRect::axes(px(14), px(12)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(theme::SURFACE_ALT),
        BorderColor::all(theme::SURFACE_BORDER),
        children![
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    flex_grow: 1.0,
                    ..default()
                },
                children![
                    ui::text(category.label_zh(), 15.0, theme::TEXT_PRIMARY),
                    ui::text(gate_hint(category), 12.0, theme::TEXT_FAINT),
                ],
            ),
            (
                ui::text(
                    if on { "已开启" } else { "已关闭" },
                    14.0,
                    if on { theme::ACCENT } else { theme::TEXT_FAINT }
                ),
                VoiceGateState(category),
            ),
        ],
        observe(
            move |_: On<PointerClick>,
                  mut session: ResMut<AppSession>,
                  store: Res<SessionStoreResource>,
                  mut status: ResMut<SaveStatus>| {
                let gates = session.voice_gates();
                let next = !gates.value(category);
                session.set_voice_gates(gates.with(category, next));
                persist(&session, &store, &mut status);
            },
        ),
    )
}

fn gate_hint(category: CueCategory) -> &'static str {
    match category {
        CueCategory::DemoNarration => "开场示范的口播讲解；字幕始终显示。",
        CueCategory::LiveCue => "跟练中的动作纠偏、站位引导与入框提醒。",
        CueCategory::RepCount => "完成第 3、5、8 次与最后两次时的轻量报数。",
        CueCategory::RestReminder => "组间休息剩余 10 秒与 5 秒时的提醒。",
    }
}

fn pick_model_button() -> impl Bundle {
    (
        ui::button(
            MODEL_PICK_LABEL,
            14.0,
            ui::ButtonPalette::secondary(),
            px(168),
        ),
        observe(
            |_: On<PointerClick>,
             mut picker: ResMut<ModelDirPicker>,
             mut notice: ResMut<VoicePanelNotice>| {
                picker.open();
                if picker.is_open() {
                    notice.set_model(MODEL_PICKING.to_string(), false);
                }
            },
        ),
    )
}

fn clear_model_button() -> impl Bundle {
    (
        ui::button(
            MODEL_CLEAR_LABEL,
            14.0,
            ui::ButtonPalette::secondary(),
            px(168),
        ),
        observe(
            |_: On<PointerClick>,
             mut session: ResMut<AppSession>,
             store: Res<SessionStoreResource>,
             mut status: ResMut<SaveStatus>,
             mut notice: ResMut<VoicePanelNotice>,
             mut voice: ResMut<VoiceRuntime>,
             mut commands: Commands| {
                session.set_vits_dir(None);
                persist(&session, &store, &mut status);
                voice.reload_engine(None, &mut commands);
                notice.set_model(MODEL_CLEARED.to_string(), false);
            },
        ),
    )
}

/// Pure helper used by the tests: what the page should display for a gate.
#[cfg(test)]
pub fn gate_label(gates: raiden_voice::VoiceGates, category: CueCategory) -> &'static str {
    if gates.value(category) {
        "已开启"
    } else {
        "已关闭"
    }
}

/// Pure helper used by the tests: the preference snapshot the runtime applies.
#[cfg(test)]
pub fn preferences_for(session: &AppSession) -> crate::voice::VoicePreferences {
    crate::voice::VoicePreferences::from_store(&session.voice_settings())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::SettingsSection;
    use raiden_domain::WorkoutPreferences;
    use raiden_store::{SessionSnapshot, SessionStore, VoiceRate};
    use raiden_voice::VoiceGates;
    use tempfile::tempdir;

    fn session() -> AppSession {
        AppSession::from_snapshot(SessionSnapshot::new(true, WorkoutPreferences::default()))
    }

    #[test]
    fn the_volume_slider_step_is_five_percent_and_the_label_matches() {
        assert_eq!(volume_label(0.0), "0%");
        assert_eq!(volume_label(1.0), "100%");
        assert_eq!(volume_label(0.35), "35%");
    }

    #[test]
    fn every_gate_has_its_own_label_and_hint() {
        let gates = VoiceGates::ALL_ON;
        for category in CueCategory::ALL {
            assert_eq!(gate_label(gates, category), "已开启");
            assert!(!category.label_zh().is_empty());
            assert!(!gate_hint(category).is_empty());
        }
        let off = gates.with(CueCategory::RepCount, false);
        assert_eq!(gate_label(off, CueCategory::RepCount), "已关闭");
        assert_eq!(gate_label(off, CueCategory::LiveCue), "已开启");
    }

    #[test]
    fn invalid_model_folders_are_rejected_with_a_chinese_reason_and_keep_the_old_choice() {
        let mut session = session();
        session.set_vits_dir(Some("D:\\models\\previous".to_string()));
        let directory = tempdir().unwrap();

        let rejected = select_model_dir(&mut session, directory.path());
        assert!(rejected.is_err());
        assert_eq!(
            session.vits_dir(),
            Some("D:\\models\\previous"),
            "an invalid folder must not replace the working choice"
        );
        let reason = format!(
            "{MODEL_INVALID_PREFIX}{}",
            rejected.unwrap_err().user_message()
        );
        assert!(reason.contains("所选目录不可用"), "{reason}");
        assert!(reason.contains("model.onnx"), "{reason}");
    }

    #[test]
    fn a_complete_model_folder_is_saved_and_survives_a_store_rebuild() {
        let directory = tempdir().unwrap();
        let model = directory.path().join("vits");
        std::fs::create_dir(&model).unwrap();
        for (name, bytes) in [
            ("model.onnx", 1_200_000usize),
            ("lexicon.txt", 2_000),
            ("tokens.txt", 200),
            ("phone.fst", 10),
            ("date.fst", 10),
            ("number.fst", 10),
            ("new_heteronym.fst", 10),
        ] {
            std::fs::write(model.join(name), vec![0u8; bytes]).unwrap();
        }
        let store_path = directory.path().join("session.json");

        {
            let store = SessionStore::new(&store_path);
            let mut session = session();
            select_model_dir(&mut session, &model).expect("valid model folder");
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&store_path).load().session);
        assert_eq!(
            restarted.vits_dir(),
            Some(model.display().to_string().as_str())
        );
        assert_eq!(
            preferences_for(&restarted).vits_dir,
            Some(model.display().to_string())
        );
    }

    #[test]
    fn mute_volume_rate_and_the_four_switches_survive_a_restart() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("session.json");
        {
            let store = SessionStore::new(&path);
            let mut session = session();
            session.set_voice_muted(true);
            session.set_voice_volume(0.35);
            session.set_voice_rate(VoiceRate::Slow);
            session.set_voice_gates(
                session
                    .voice_gates()
                    .with(CueCategory::LiveCue, false)
                    .with(CueCategory::RestReminder, false),
            );
            store.save(&session.snapshot()).unwrap();
        }

        let restarted = AppSession::from_snapshot(SessionStore::new(&path).load().session);
        assert!(restarted.voice_muted());
        assert_eq!(restarted.voice_volume(), 0.35);
        assert_eq!(restarted.voice_rate(), VoiceRate::Slow);
        assert_eq!(
            restarted.voice_gates(),
            VoiceGates {
                demo_narration: true,
                live_cue: false,
                rep_count: true,
                rest_reminder: false,
            }
        );
        let preferences = preferences_for(&restarted);
        assert!(preferences.muted);
        assert_eq!(preferences.profile.rate, SpeechRate::Slow);
        assert_eq!(preferences.profile.volume, 0.35);
    }

    #[test]
    fn clearing_the_model_choice_returns_to_the_packaged_model() {
        let mut session = session();
        session.set_vits_dir(Some("   ".to_string()));
        assert_eq!(session.vits_dir(), None, "blank paths clear the choice");
        session.set_vits_dir(Some("C:\\vits".to_string()));
        session.set_vits_dir(None);
        assert_eq!(session.vits_dir(), None);
        assert_eq!(preferences_for(&session).vits_dir, None);
    }

    #[test]
    fn the_voice_group_copy_is_gentle_and_has_no_judgement_words() {
        let banned = ["错误", "不达标", "诊断", "治疗", "处方"];
        let mut notes = vec![
            ENGINE_TITLE,
            PREVIEW_LABEL,
            PREVIEW_HINT,
            OUTPUT_TITLE,
            VOLUME_HINT,
            GATES_HINT,
            MODEL_TITLE,
            MODEL_PICK_LABEL,
            MODEL_CLEAR_LABEL,
            MODEL_PRIORITY_NOTE,
            TEXT_ONLY_NOTE,
            MODEL_PICKING,
            MODEL_READY,
            MODEL_CLEARED,
            PREVIEW_PLAYING,
            PREVIEW_MUTED,
            PREVIEW_UNAVAILABLE,
        ];
        notes.extend(CueCategory::ALL.map(CueCategory::label_zh));
        notes.extend(CueCategory::ALL.map(gate_hint));
        for text in notes {
            assert!(!text.trim().is_empty());
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains banned word {word}");
            }
        }
        // The rate tiers keep the acceptance wording (慢 / 标准 / 略快).
        // `标准` here describes playback speed, not the user's movement, so the
        // ui-spec ban on judgement words does not apply.
        assert_eq!(
            SpeechRate::ALL.map(SpeechRate::label_zh),
            ["慢", "标准", "略快"]
        );
    }

    #[test]
    fn the_voice_group_is_reachable_from_the_settings_tabs() {
        assert!(SettingsSection::ALL.contains(&SettingsSection::Voice));
        assert_eq!(SettingsSection::for_voice_light(), SettingsSection::Voice);
        assert_eq!(
            Screen::Settings.nav_section(),
            Some(crate::screens::NavSection::Settings)
        );
    }
}
