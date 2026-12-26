use bevy::prelude::*;

mod demonstration;
pub(crate) mod exercise_detail;
pub(crate) mod fullscreen;
mod history;
mod home;
mod onboarding;
pub(crate) mod plan;
mod rest;
mod safety_gate;
mod settings;
mod settings_avatar;
pub(crate) mod settings_avatar_preview;
mod settings_camera;
mod settings_data;
mod settings_voice;
mod shell;
mod station_check;
mod summary;
pub(crate) mod transition;
pub(crate) mod video_import;
pub(crate) mod workout_companion;
mod workout_preview;

/// Top-level UI screens. `Home`, `Plan`, `History` and `Settings` share the
/// persistent left navigation shell; `SafetyGate` and `Onboarding` are the
/// pre-shell pages, and `Demonstration`, `StationCheck`, `WorkoutPreview`,
/// `Rest` and `Summary` are the immersive workout flow. None of those render
/// the rail.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    SafetyGate,
    /// One-time device check shown after a first safety confirmation (#38).
    /// Full-screen, like the gate: the shell is only one click away through
    /// 「稍后跳过」.
    Onboarding,
    Home,
    /// Navigation skeleton for the workout-plan feature (#44).
    Plan,
    /// Navigation skeleton for the full history feature (#32/#33).
    History,
    /// Application settings centre (#34–#38). The training, character,
    /// interface and security groups are delivered by #34/#35; camera and
    /// voice groups are added by their own issues.
    Settings,
    /// Full-page 3D exercise detail opened from the plan page's action list
    /// (#31). Immersive: the demonstration stage fills the page and the copy
    /// panel sits on the right, so the shell is hidden.
    ExerciseDetail,
    /// Three-step local video import with live 3D preview and micro trims (#99).
    VideoImport,
    Demonstration,
    StationCheck,
    WorkoutPreview,
    Rest,
    /// Rest between two exercises of one training day (#45). Shows the next
    /// exercise preview and its camera position.
    Transition,
    Summary,
}

/// One of the four first-level entries in the persistent shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Home,
    Plan,
    History,
    Settings,
}

impl NavSection {
    pub const fn screen(self) -> Screen {
        match self {
            Self::Home => Screen::Home,
            Self::Plan => Screen::Plan,
            Self::History => Screen::History,
            Self::Settings => Screen::Settings,
        }
    }
}

impl Screen {
    /// Which rail entry is active, or `None` when the shell must be hidden.
    pub const fn nav_section(self) -> Option<NavSection> {
        match self {
            Self::Home => Some(NavSection::Home),
            Self::Plan => Some(NavSection::Plan),
            Self::History => Some(NavSection::History),
            Self::Settings => Some(NavSection::Settings),
            Self::SafetyGate
            | Self::Onboarding
            | Self::ExerciseDetail
            | Self::VideoImport
            | Self::Demonstration
            | Self::StationCheck
            | Self::WorkoutPreview
            | Self::Rest
            | Self::Transition
            | Self::Summary => None,
        }
    }

    /// Whether this page renders the persistent left rail.
    pub const fn shows_shell(self) -> bool {
        self.nav_section().is_some()
    }

    /// Whether this page shows the shared 3D demonstration stage (camera,
    /// lighting, floor and animated character). All three pages reuse the same
    /// `avatar` systems; only their UI and clock behaviour differ.
    pub const fn shows_3d_stage(self) -> bool {
        matches!(
            self,
            Self::ExerciseDetail | Self::VideoImport | Self::Demonstration
        )
    }

    /// Whether this page belongs to the immersive workout flow that
    /// 「进入运动自动全屏」 covers. The 3D exercise detail page is a browsing
    /// page, not a workout, so it is deliberately excluded.
    pub const fn is_workout_flow(self) -> bool {
        matches!(
            self,
            Self::Demonstration
                | Self::StationCheck
                | Self::WorkoutPreview
                | Self::Rest
                | Self::Transition
                | Self::Summary
        )
    }
}

/// One group inside the settings centre.
///
/// The home status lights route to [`Self::Camera`] and [`Self::Voice`]. A new
/// group only needs one variant, one label and one panel builder.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    /// Training defaults and flow switches (#34).
    #[default]
    Training,
    /// Demonstration character validation, persistence and cache (#35).
    Avatar,
    /// Window, far-reading text and shortcut reference (#34).
    Interface,
    /// Camera device, live preview and picture switches (#36).
    Camera,
    /// Voice coach controls: engine, mute, volume, rate, per-category
    /// switches and the local VITS folder (#37).
    Voice,
    /// Local data: folder, single-file backup export/import, clearing the
    /// history and restoring factory defaults (#46).
    Data,
    /// Version, safety clauses, offline promise and licenses (#34).
    Safety,
}

impl SettingsSection {
    /// Every group in rail order.
    pub const ALL: [Self; 7] = [
        Self::Training,
        Self::Avatar,
        Self::Interface,
        Self::Camera,
        Self::Voice,
        Self::Data,
        Self::Safety,
    ];

    /// Short sidebar label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Training => "训练偏好",
            Self::Avatar => "示范角色",
            Self::Interface => "界面与快捷键",
            Self::Camera => "摄像头与画面",
            Self::Voice => "语音教练",
            Self::Data => "数据与隐私",
            Self::Safety => "安全与关于",
        }
    }

    /// One-line description shown under the group heading.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Training => "默认组数、目标次数、休息与示范策略会带进下一次开练。",
            Self::Avatar => "校验并记住本地 .glb 示范角色，管理已用角色缓存与内置 CC0 默认角色。",
            Self::Interface => "窗口模式、远距大字与只读快捷键速查。",
            Self::Camera => {
                "选择内置或外接摄像头，确认分辨率与采集帧率，并开关镜像、骨架、参考框与调试行。"
            }
            Self::Voice => {
                "全局静音、音量与语速、四类语音开关、当前引擎与试听，以及本地 VITS 模型目录。"
            }
            Self::Data => "数据目录、单文件备份导出与替换式导入，以及清空历史或恢复出厂设置。",
            Self::Safety => "应用版本、完整安全条款、离线承诺与随包素材许可。",
        }
    }

    /// Destination when the home camera status light is clicked.
    pub const fn for_camera_light() -> Self {
        Self::Camera
    }

    /// Destination when the home voice status light is clicked.
    pub const fn for_voice_light() -> Self {
        Self::Voice
    }
}

/// Run condition: the shared 3D stage systems are active.
pub fn in_3d_stage(state: Res<State<Screen>>) -> bool {
    state.get().shows_3d_stage()
}

pub fn plugin(app: &mut App) {
    safety_gate::plugin(app);
    onboarding::plugin(app);
    home::plugin(app);
    plan::plugin(app);
    history::plugin(app);
    settings::plugin(app);
    settings_avatar::plugin(app);
    settings_avatar_preview::plugin(app);
    settings_camera::plugin(app);
    settings_data::plugin(app);
    settings_voice::plugin(app);
    fullscreen::plugin(app);
    demonstration::plugin(app);
    exercise_detail::plugin(app);
    video_import::plugin(app);
    station_check::plugin(app);
    workout_companion::plugin(app);
    workout_preview::plugin(app);
    rest::plugin(app);
    transition::plugin(app);
    summary::plugin(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_first_level_entries_are_distinct_and_reachable() {
        let sections = [
            NavSection::Home,
            NavSection::Plan,
            NavSection::History,
            NavSection::Settings,
        ];
        for section in sections {
            assert_eq!(section.screen().nav_section(), Some(section));
        }
        assert_ne!(NavSection::Home.screen(), NavSection::Plan.screen());
        assert_ne!(NavSection::Plan.screen(), NavSection::History.screen());
        assert_ne!(NavSection::History.screen(), NavSection::Settings.screen());
    }

    #[test]
    fn the_shell_is_visible_on_navigation_pages_and_hidden_while_working_out() {
        for screen in [
            Screen::Home,
            Screen::Plan,
            Screen::History,
            Screen::Settings,
        ] {
            assert!(screen.shows_shell(), "{screen:?}");
        }
        for screen in [
            Screen::SafetyGate,
            Screen::Onboarding,
            Screen::ExerciseDetail,
            Screen::VideoImport,
            Screen::Demonstration,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Transition,
            Screen::Summary,
        ] {
            assert!(!screen.shows_shell(), "{screen:?}");
        }
    }

    #[test]
    fn only_the_three_3d_pages_share_the_demo_stage() {
        assert!(Screen::Demonstration.shows_3d_stage());
        assert!(Screen::ExerciseDetail.shows_3d_stage());
        assert!(Screen::VideoImport.shows_3d_stage());
        for screen in [
            Screen::SafetyGate,
            Screen::Onboarding,
            Screen::Home,
            Screen::Plan,
            Screen::History,
            Screen::Settings,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Transition,
            Screen::Summary,
        ] {
            assert!(!screen.shows_3d_stage(), "{screen:?}");
        }
    }

    #[test]
    fn the_auto_fullscreen_scope_is_the_workout_flow_only() {
        for screen in [
            Screen::Demonstration,
            Screen::StationCheck,
            Screen::WorkoutPreview,
            Screen::Rest,
            Screen::Transition,
            Screen::Summary,
        ] {
            assert!(screen.is_workout_flow(), "{screen:?}");
        }
        for screen in [
            Screen::SafetyGate,
            Screen::Onboarding,
            Screen::Home,
            Screen::Plan,
            Screen::History,
            Screen::Settings,
            Screen::ExerciseDetail,
            Screen::VideoImport,
        ] {
            assert!(!screen.is_workout_flow(), "{screen:?}");
        }
    }

    #[test]
    fn the_settings_groups_are_enumerable_and_unique() {
        let labels: Vec<&str> = SettingsSection::ALL.iter().map(|g| g.label()).collect();
        assert_eq!(labels.len(), 7);
        for (index, label) in labels.iter().enumerate() {
            assert!(
                labels[index + 1..].iter().all(|other| other != label),
                "duplicate settings group {label}"
            );
        }
        for section in SettingsSection::ALL {
            assert!(!section.label().is_empty());
            assert!(!section.subtitle().is_empty());
        }
    }

    #[test]
    fn the_home_status_lights_route_to_their_settings_group() {
        assert_eq!(SettingsSection::for_camera_light(), SettingsSection::Camera);
        assert_eq!(SettingsSection::for_voice_light(), SettingsSection::Voice);
        for placeholder in [SettingsSection::Camera, SettingsSection::Voice] {
            assert!(matches!(
                placeholder,
                SettingsSection::Camera | SettingsSection::Voice
            ));
        }
        for implemented in [
            SettingsSection::Training,
            SettingsSection::Avatar,
            SettingsSection::Interface,
            SettingsSection::Safety,
        ] {
            assert!(!matches!(
                implemented,
                SettingsSection::Camera | SettingsSection::Voice
            ));
        }
    }
}
