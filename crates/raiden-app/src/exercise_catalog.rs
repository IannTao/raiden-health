//! Pure action-list metadata for the plan page's second-level tab (#31).
//!
//! Every card is derived from the `raiden-exercise` registry, so names, muscle
//! groups, equipment, recommended camera position, duration and safe ranges
//! can never drift between the list, the 3D detail page and a later workout.
//! The only per-user value is the exercise's cumulative completed-run count,
//! taken from the local history through [`TrainingHistory::completed_runs`]
//! (both `assessed` and `demo_only` runs count, per the #23 rule).

use raiden_exercise::{ExerciseId, ExerciseSpec};
use raiden_history::TrainingHistory;

use crate::custom_exercises::CustomExercises;

/// Cross-cutting badge/copy for a locally imported custom action.
pub const CUSTOM_TAG: &str = "自定义";
/// Action-list delete label for a custom action.
pub const CUSTOM_DELETE_LABEL: &str = "删除自定义动作";
/// Confirmation copy after deleting a custom action.
pub const CUSTOM_DELETED_NOTICE: &str =
    "已删除这个自定义动作；本地训练记录和计划里的历史快照都会保留。";
/// Confirmation prompt before deleting a custom action.
pub const CUSTOM_DELETE_CONFIRM: &str =
    "再点一次确认删除；只移除这个自定义动作的本机文件，不会删除训练记录。";
/// Clear explanation shown wherever a custom action falls back to companion mode.
pub const CUSTOM_DEMO_ONLY_NOTICE: &str = "自定义动作目前以无识别伴练模式运行：动作曲线区分度不足或未启用摄像头计数，每完成一次手动点「完成一次」。";
/// Clear explanation shown when a custom action uses camera counting.
pub const CUSTOM_CAMERA_NOTICE: &str =
    "自定义动作已启用摄像头自动计数：跟着 3D 示范完成完整起落，幅度和节奏会通过温和轻提示呈现。";

/// Copy shown on a card whose analyzer and 3D demonstration do not exist yet.
/// Every V1 exercise is available after #41; the constant is kept for any
/// future metadata-only registration.
pub const UNAVAILABLE_HINT: &str = "这个动作的 3D 示范与跟练分析还在准备中，暂时不能进入训练。";

/// One action-list card: registry metadata plus the user's local count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionCard {
    /// Exercise this card describes.
    pub exercise: ExerciseId,
    /// Completed practices of this exercise in the local history.
    pub completed_runs: usize,
    /// Whether the current build can open and start this exercise.
    pub trainable: bool,
}

impl ActionCard {
    /// Registry metadata for the card.
    pub fn spec(self) -> &'static ExerciseSpec {
        self.exercise.spec()
    }

    /// Extra line explaining an unavailable card; `None` when it can be used.
    pub fn block_hint(self) -> Option<&'static str> {
        (!self.trainable).then_some(UNAVAILABLE_HINT)
    }
}

/// One local custom-action card in the action list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomActionCard {
    /// Custom exercise id (`custom:<slug>`).
    pub exercise: ExerciseId,
    /// Chinese display name from `exercise.json`.
    pub name_zh: String,
    /// Short Chinese tips from `exercise.json`.
    pub tips_zh: Vec<String>,
    /// Default sets per session.
    pub default_sets: u8,
    /// Default target reps per set.
    pub default_reps: u8,
    /// Reference seconds per repetition.
    pub tempo_seconds: u8,
    /// Completed practices in local history (demo-only runs count).
    pub completed_runs: usize,
    /// Whether the library can start it now (always true once loaded).
    pub trainable: bool,
    /// Whether the embedded template is discriminative enough for camera
    /// automatic counting.
    pub camera_counting: bool,
}

/// The five V1 action cards, in registry order.
pub fn action_cards(history: &TrainingHistory) -> Vec<ActionCard> {
    ExerciseId::ALL
        .into_iter()
        .map(|exercise| ActionCard {
            exercise,
            completed_runs: history.completed_runs(exercise),
            trainable: exercise.spec().has_analyzer,
        })
        .collect()
}

/// Local custom action cards in the library's stable (oldest first) order.
pub fn custom_action_cards(
    history: &TrainingHistory,
    custom: &CustomExercises,
) -> Vec<CustomActionCard> {
    custom
        .list()
        .iter()
        .map(|loaded| CustomActionCard {
            exercise: loaded.metadata.id,
            name_zh: loaded.metadata.name_zh.clone(),
            tips_zh: loaded.metadata.tips_zh.clone(),
            default_sets: loaded.metadata.default_sets,
            default_reps: loaded.metadata.default_reps,
            tempo_seconds: loaded.metadata.tempo_seconds,
            completed_runs: history.completed_runs(loaded.metadata.id),
            trainable: true,
            camera_counting: custom.supports_camera_counting(loaded.metadata.id),
        })
        .collect()
}

/// Short summary line for a custom card.
pub fn custom_meta_label(card: &CustomActionCard) -> String {
    let mode_label = if card.camera_counting {
        "摄像头自动计数"
    } else {
        "无识别伴练模式"
    };
    format!(
        "本地自定义动作 · {mode_label} · 参考节拍 {} 秒 / 次",
        card.tempo_seconds
    )
}

/// One line of custom defaults.
pub fn custom_defaults_label(card: &CustomActionCard) -> String {
    format!("默认 {} 组 × {} 次", card.default_sets, card.default_reps)
}

/// Muscle group plus equipment, e.g. `下肢 · 单只哑铃`.
pub fn meta_label(spec: &ExerciseSpec) -> String {
    format!("{} · {}", spec.muscle_group_zh, spec.equipment.label_zh())
}

/// Recommended camera position line.
pub fn camera_label(spec: &ExerciseSpec) -> String {
    format!("推荐机位 {}", spec.camera_position.label_zh())
}

/// One-session estimate line.
pub fn duration_label(spec: &ExerciseSpec) -> String {
    format!("单次预计时长 约 {} 分钟", spec.typical_duration_minutes)
}

/// Cumulative practice count for this exercise.
pub fn completed_label(card: ActionCard) -> String {
    format!("累计完成次数 {}", card.completed_runs)
}

/// Short status pill on the card.
pub fn availability_label(card: ActionCard) -> &'static str {
    if card.trainable {
        "可以练习"
    } else {
        "尚未提供"
    }
}

/// Call to action on an available card.
pub fn open_label(card: ActionCard) -> &'static str {
    if card.trainable {
        "打开 3D 详情 →"
    } else {
        "后续版本开放"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_history::{RecordMode, SetMetrics, TrainingRecord};

    fn record(group: u64, exercise: ExerciseId, mode: RecordMode) -> TrainingRecord {
        TrainingRecord::new(
            group,
            group as i64,
            group as i64,
            exercise,
            None,
            mode,
            1,
            vec![SetMetrics {
                target_reps: 10,
                reps: 10,
                values: [0.5, 0.0, 0.0],
                average_phase_seconds: [1.0, 1.0],
            }],
        )
        .expect("one completed set")
    }

    #[test]
    fn the_list_has_all_five_registry_cards_with_complete_metadata() {
        let cards = action_cards(&TrainingHistory::new());
        assert_eq!(cards.len(), 5);
        assert_eq!(
            cards.iter().map(|card| card.exercise).collect::<Vec<_>>(),
            ExerciseId::ALL
        );
        for card in &cards {
            let spec = card.spec();
            assert!(!spec.name_zh.is_empty());
            assert!(!meta_label(spec).trim().is_empty());
            assert!(camera_label(spec).contains("推荐机位"));
            assert!(duration_label(spec).contains("单次预计时长"));
            assert!(completed_label(*card).contains("累计完成次数"));
        }
        assert_eq!(completed_label(cards[0]), "累计完成次数 0");
    }

    #[test]
    fn all_five_v1_exercises_are_trainable() {
        let cards = action_cards(&TrainingHistory::new());
        assert!(cards[0].trainable);
        assert_eq!(cards[0].exercise, ExerciseId::GobletSquat);
        assert!(cards[0].block_hint().is_none());
        assert_eq!(availability_label(cards[0]), "可以练习");

        // #40 lights up the biceps-curl card.
        let curl = cards
            .iter()
            .find(|card| card.exercise == ExerciseId::BicepsCurl)
            .expect("curl card");
        assert!(curl.trainable);
        assert!(curl.block_hint().is_none());
        assert_eq!(availability_label(*curl), "可以练习");
        assert_eq!(curl.spec().muscle_group_zh, "肱二头肌");
        assert!(meta_label(curl.spec()).contains("单只哑铃"));

        // #42 lights up the standing-press card.
        let press = cards
            .iter()
            .find(|card| card.exercise == ExerciseId::StandingPress)
            .expect("press card");
        assert!(press.trainable);
        assert!(press.block_hint().is_none());
        assert_eq!(availability_label(*press), "可以练习");
        assert_eq!(press.spec().muscle_group_zh, "三角肌前束与肱三头肌");
        assert!(meta_label(press.spec()).contains("一对哑铃"));
        assert!(camera_label(press.spec()).contains("正面"));
        assert!(duration_label(press.spec()).contains("6"));

        // #43 lights up the reverse-lunge card with its own metadata.
        let lunge = cards
            .iter()
            .find(|card| card.exercise == ExerciseId::ReverseLunge)
            .expect("lunge card");
        assert!(lunge.trainable);
        assert!(lunge.block_hint().is_none());
        assert_eq!(availability_label(*lunge), "可以练习");
        assert_eq!(lunge.spec().muscle_group_zh, "股四头肌与臀大肌");
        assert!(meta_label(lunge.spec()).contains("一对或单只哑铃"));
        assert!(camera_label(lunge.spec()).contains("正面"));
        assert!(duration_label(lunge.spec()).contains("6"));
        assert_eq!(completed_label(*lunge), "累计完成次数 0");

        // #41 lights up the lateral-raise card and closes the list.
        let raise = cards
            .iter()
            .find(|card| card.exercise == ExerciseId::LateralRaise)
            .expect("raise card");
        assert!(raise.trainable);
        assert!(raise.block_hint().is_none());
        assert_eq!(availability_label(*raise), "可以练习");
        assert_eq!(raise.spec().muscle_group_zh, "三角肌中束");
        assert_eq!(
            raise.spec().equipment,
            raiden_exercise::Equipment::PairOfDumbbells
        );
        assert!(meta_label(raise.spec()).contains("一对哑铃"));
        assert!(camera_label(raise.spec()).contains("正面"));
        assert!(duration_label(raise.spec()).contains("5"));
        assert_eq!(completed_label(*raise), "累计完成次数 0");

        assert!(
            cards.iter().all(|card| card.trainable),
            "every V1 exercise must be trainable after #41"
        );
    }

    #[test]
    fn custom_action_cards_carry_metadata_counts_and_demo_only_copy() {
        use std::collections::BTreeMap;

        use raiden_exercise::CustomExercise;
        use raiden_motion::clip::{MotionClip, MotionKeyframe};

        use crate::custom_exercises::CustomExercises;
        use raiden_history::{RecordMode, SetMetrics, TrainingRecord};

        let directory = tempfile::tempdir().unwrap();
        let mut library = CustomExercises::load_at(directory.path().join("custom-exercises"));
        let id = ExerciseId::custom("demo_move").unwrap();
        let metadata = CustomExercise::new(
            id,
            "我的示范动作",
            4,
            15,
            3,
            ["先站稳", "慢慢完成"],
            false,
            1_700_000_000,
        )
        .unwrap();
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
        .unwrap();
        library.save(&metadata, &clip).unwrap();
        let history = TrainingHistory::from_records([TrainingRecord::new(
            1,
            1_000,
            1_100,
            id,
            None,
            RecordMode::DemoOnly,
            1,
            vec![SetMetrics {
                target_reps: 15,
                reps: 15,
                values: [0.0; 3],
                average_phase_seconds: [0.0; 2],
            }],
        )
        .unwrap()]);
        let cards = custom_action_cards(&history, &library);
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        assert_eq!(card.exercise, id);
        assert_eq!(card.name_zh, "我的示范动作");
        assert_eq!(card.default_sets, 4);
        assert_eq!(card.default_reps, 15);
        assert_eq!(card.completed_runs, 1);
        assert!(card.trainable);
        assert!(!card.camera_counting);
        assert!(custom_meta_label(card).contains("无识别伴练模式"));
        assert!(custom_defaults_label(card).contains("4 组 × 15 次"));
        // Built-in cards are unchanged by the presence of a custom action.
        let builtin = action_cards(&TrainingHistory::new());
        assert_eq!(builtin.len(), 5);
        assert_eq!(builtin[0].exercise, ExerciseId::GobletSquat);
        for banned in ["标准", "错误", "不达标", "诊断", "治疗", "处方", "评分"] {
            for text in [
                CUSTOM_TAG,
                CUSTOM_DELETE_LABEL,
                CUSTOM_DELETED_NOTICE,
                CUSTOM_DELETE_CONFIRM,
                CUSTOM_DEMO_ONLY_NOTICE,
                &custom_meta_label(card),
                &custom_defaults_label(card),
            ] {
                assert!(!text.contains(banned), "{text:?} contains {banned}");
            }
        }
    }

    #[test]
    fn the_count_is_per_exercise_and_demo_only_runs_count() {
        let history = TrainingHistory::from_records([
            record(1, ExerciseId::GobletSquat, RecordMode::Assessed),
            record(2, ExerciseId::GobletSquat, RecordMode::DemoOnly),
            record(3, ExerciseId::BicepsCurl, RecordMode::Assessed),
            record(4, ExerciseId::GobletSquat, RecordMode::Assessed),
        ]);
        let cards = action_cards(&history);
        assert_eq!(cards[0].completed_runs, 3);
        assert_eq!(completed_label(cards[0]), "累计完成次数 3");
        assert_eq!(cards[3].completed_runs, 1, "biceps curl has its own count");
        assert_eq!(cards[1].completed_runs, 0);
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
            "课程",
            "动作库条目",
            "锻炼记录",
            "打分",
            "评分",
        ];
        let cards = action_cards(&TrainingHistory::new());
        let mut texts = vec![UNAVAILABLE_HINT.to_string()];
        for card in cards {
            let spec = card.spec();
            texts.push(spec.name_zh.to_string());
            texts.push(meta_label(spec));
            texts.push(camera_label(spec));
            texts.push(duration_label(spec));
            texts.push(completed_label(card));
            texts.push(availability_label(card).to_string());
            texts.push(open_label(card).to_string());
            if let Some(hint) = card.block_hint() {
                texts.push(hint.to_string());
            }
        }
        for text in texts {
            for word in banned {
                assert!(!text.contains(word), "{text:?} contains {word}");
            }
        }
    }
}
