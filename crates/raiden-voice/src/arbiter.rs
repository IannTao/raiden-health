//! Anti-overlap / mute / preemption state machine.
//!
//! The arbiter never queues a cue. While a cue is speaking:
//!
//! - a cue with the same or lower priority is dropped;
//! - a strictly higher-priority cue stops the current one and starts
//!   immediately (one stop, one start, no overlap).
//!
//! Muting stops the current cue immediately and suppresses every later cue
//! until unmuted. Unmuting does not replay the interrupted sentence; the next
//! newly arriving cue starts normally.
//!
//! #37 adds two orthogonal controls on top of this state machine:
//!
//! - four independent category switches ([`VoiceGates`]) — a cue whose class is
//!   switched off is dropped before it reaches the backend, and no other class
//!   is affected;
//! - a [`SpeechProfile`] (rate and volume) stamped on every cue, plus
//!   [`CueArbiter::speak_preview`] for the settings-page 试听 button, which
//!   bypasses the switches but still occupies the single speaking slot.

use crate::coach::{CueId, CuePriority, SpeechCue, VoiceCoach};
use crate::settings::{CueCategory, SpeechProfile, VoiceGates};

/// Identifier reserved for the settings-page preview sentence. Real cues start
/// at 1, so this can never collide with one.
pub const PREVIEW_CUE_ID: CueId = CueId::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// The global mute switch is on.
    Muted,
    /// The user switched this voice category off.
    CategoryOff(CueCategory),
    /// Another cue is speaking and the new one is not more important.
    Busy,
    /// The text was empty or only whitespace.
    EmptyText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Muted,
    Skipped,
    EngineFallback,
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitOutcome {
    /// Nothing was speaking; the cue started.
    Started(CueId),
    /// A lower-priority cue was stopped to let this one start.
    Preempted { started: CueId, stopped: CueId },
    /// The cue did not reach the backend.
    Dropped(DropReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveCue {
    id: CueId,
    priority: CuePriority,
}

/// Owns the "is speaking / muted / drop or preempt" decision and the backend.
///
/// `C` is the backend; production uses the app's neural-or-system engine and
/// tests use [`crate::RecordingCoach`]. The important part is that the state
/// machine has no Bevy, audio-device or OS dependency.
pub struct CueArbiter<C: VoiceCoach> {
    coach: C,
    next_id: u64,
    muted: bool,
    gates: VoiceGates,
    profile: SpeechProfile,
    current: Option<ActiveCue>,
    dropped: u64,
}

impl<C: VoiceCoach> CueArbiter<C> {
    pub fn new(coach: C) -> Self {
        Self {
            coach,
            next_id: 1,
            muted: false,
            gates: VoiceGates::ALL_ON,
            profile: SpeechProfile::default(),
            current: None,
            dropped: 0,
        }
    }

    pub fn coach(&self) -> &C {
        &self.coach
    }

    pub fn coach_mut(&mut self) -> &mut C {
        &mut self.coach
    }

    /// Replaces the backend (engine switch or fallback). Mute, category
    /// switches and the profile are preserved; the current cue is stopped on
    /// the old backend first so two engines can never speak at once.
    pub fn replace_coach(&mut self, coach: C) -> Option<CueId> {
        let stopped = self.stop_current(StopReason::EngineFallback);
        self.coach = coach;
        stopped
    }

    /// The four independent category switches.
    pub fn gates(&self) -> VoiceGates {
        self.gates
    }

    /// Replaces the category switches. A currently speaking cue is left alone;
    /// the new matrix applies to the next cue.
    pub fn set_gates(&mut self, gates: VoiceGates) {
        self.gates = gates;
    }

    /// Rate and volume stamped on every cue this arbiter starts.
    pub fn profile(&self) -> SpeechProfile {
        self.profile
    }

    /// Replaces the rate and volume for subsequent cues. The current sentence
    /// keeps the profile it already started with.
    pub fn set_profile(&mut self, profile: SpeechProfile) {
        self.profile = SpeechProfile::new(profile.rate, profile.volume);
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn is_speaking(&self) -> bool {
        self.current.is_some()
    }

    pub fn current_id(&self) -> Option<CueId> {
        self.current.map(|active| active.id)
    }

    pub fn current_priority(&self) -> Option<CuePriority> {
        self.current.map(|active| active.priority)
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped
    }

    /// Changes the global mute state.
    ///
    /// Returns the cue that was stopped because of the transition to muted,
    /// if any. Unmuting never resumes an interrupted sentence.
    pub fn set_muted(&mut self, muted: bool) -> Option<CueId> {
        if self.muted == muted {
            return None;
        }
        self.muted = muted;
        if muted {
            self.stop_current(StopReason::Muted)
        } else {
            None
        }
    }

    /// Flips mute and returns the new state.
    pub fn toggle_muted(&mut self) -> bool {
        let next = !self.muted;
        self.set_muted(next);
        next
    }

    /// Offers a cue to the coach.
    pub fn submit(&mut self, text: impl Into<String>, priority: CuePriority) -> SubmitOutcome {
        let text = text.into();
        if text.trim().is_empty() {
            self.dropped += 1;
            return SubmitOutcome::Dropped(DropReason::EmptyText);
        }
        if self.muted {
            self.dropped += 1;
            return SubmitOutcome::Dropped(DropReason::Muted);
        }
        let category = CueCategory::of(priority);
        if !self.gates.allows(category) {
            self.dropped += 1;
            return SubmitOutcome::Dropped(DropReason::CategoryOff(category));
        }

        let id = CueId::new(self.next_id);
        self.next_id += 1;

        if let Some(current) = self.current {
            if priority <= current.priority {
                self.dropped += 1;
                return SubmitOutcome::Dropped(DropReason::Busy);
            }

            self.coach.stop();
            self.current = None;
            self.start(id, text, priority);
            return SubmitOutcome::Preempted {
                started: id,
                stopped: current.id,
            };
        }

        self.start(id, text, priority);
        SubmitOutcome::Started(id)
    }

    /// Speaks the settings-page 试听 sentence.
    ///
    /// The preview deliberately bypasses the four category switches (otherwise
    /// a user who switched everything off could never test the voice), but it
    /// still uses the single speaking slot: any current sentence is stopped
    /// first and a real cue can still preempt the preview. It never increments
    /// the cue counter and never queues, so it cannot disturb the on-screen
    /// workout narration budget.
    ///
    /// Returns the reserved [`PREVIEW_CUE_ID`], or `None` when muted, the text
    /// is empty or the backend has nothing to say.
    pub fn speak_preview(&mut self, text: impl Into<String>) -> Option<CueId> {
        let text = text.into();
        if self.muted || text.trim().is_empty() {
            return None;
        }
        self.stop_current(StopReason::Skipped);
        self.current = Some(ActiveCue {
            id: PREVIEW_CUE_ID,
            priority: CuePriority::Narration,
        });
        self.coach.speak(
            &SpeechCue::new(PREVIEW_CUE_ID, text, CuePriority::Narration)
                .with_profile(self.profile),
        );
        Some(PREVIEW_CUE_ID)
    }

    /// Reports that playback of `id` finished.
    ///
    /// Returns `false` for a stale completion (the cue was already stopped or
    /// replaced), so a late synthesis/playback result can never clear the
    /// state of a newer cue.
    pub fn finish(&mut self, id: CueId) -> bool {
        if self.current.is_some_and(|active| active.id == id) {
            self.current = None;
            true
        } else {
            false
        }
    }

    /// Lets the backend report completion (used by the system-TTS fallback).
    pub fn poll_finished(&mut self) -> Option<CueId> {
        let id = self.coach.poll_finished()?;
        if self.finish(id) { Some(id) } else { None }
    }

    /// Stops the current cue immediately (skip, exit, engine fallback).
    pub fn stop(&mut self, _reason: StopReason) -> Option<CueId> {
        self.stop_current(_reason)
    }

    fn start(&mut self, id: CueId, text: String, priority: CuePriority) {
        self.current = Some(ActiveCue { id, priority });
        self.coach
            .speak(&SpeechCue::new(id, text, priority).with_profile(self.profile));
    }

    fn stop_current(&mut self, _reason: StopReason) -> Option<CueId> {
        let active = self.current.take()?;
        self.coach.stop();
        Some(active.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{CoachCall, RecordingCoach};
    use crate::settings::{CueCategory, SpeechProfile, SpeechRate, VoiceGates};

    fn low(text: &str) -> (&str, CuePriority) {
        (text, CuePriority::Narration)
    }

    #[test]
    fn low_priority_cues_are_dropped_while_speaking_and_never_queued() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        let (text, priority) = low("第一句");
        assert!(matches!(
            arbiter.submit(text, priority),
            SubmitOutcome::Started(_)
        ));

        for index in 0..8 {
            let (text, priority) = low("后续提示");
            assert_eq!(
                arbiter.submit(text, priority),
                SubmitOutcome::Dropped(DropReason::Busy),
                "cue {index} must be dropped"
            );
        }

        assert_eq!(recorder.speak_count(), 1, "only one utterance may start");
        assert_eq!(
            recorder.stop_count(),
            0,
            "nothing may be stopped or restarted"
        );
        assert_eq!(
            recorder.active_utterances(),
            1,
            "exactly one utterance may be active"
        );
        assert_eq!(arbiter.dropped_count(), 8);
        assert_eq!(arbiter.current_id(), Some(CueId::new(1)));
        assert_eq!(
            recorder.calls(),
            vec![CoachCall::Speak {
                id: CueId::new(1),
                text: "第一句".to_string(),
                priority: CuePriority::Narration,
            }]
        );
    }

    #[test]
    fn a_more_important_cue_preempts_once_without_overlap() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        arbiter.submit("普通提示", CuePriority::Narration);
        assert_eq!(
            arbiter.submit("安全提示", CuePriority::Emergency),
            SubmitOutcome::Preempted {
                started: CueId::new(2),
                stopped: CueId::new(1),
            }
        );
        assert_eq!(
            arbiter.submit("再来一条", CuePriority::Correction),
            SubmitOutcome::Dropped(DropReason::Busy)
        );

        assert_eq!(
            recorder.calls(),
            vec![
                CoachCall::Speak {
                    id: CueId::new(1),
                    text: "普通提示".to_string(),
                    priority: CuePriority::Narration,
                },
                CoachCall::Stop,
                CoachCall::Speak {
                    id: CueId::new(2),
                    text: "安全提示".to_string(),
                    priority: CuePriority::Emergency,
                },
            ]
        );
        assert_eq!(arbiter.current_id(), Some(CueId::new(2)));
        assert_eq!(recorder.speak_count(), 2);
        assert_eq!(recorder.stop_count(), 1);
        assert_eq!(recorder.active_utterances(), 1);
    }

    #[test]
    fn mute_stops_immediately_and_suppresses_every_later_cue() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        arbiter.submit("正在播报", CuePriority::Narration);
        assert_eq!(arbiter.set_muted(true), Some(CueId::new(1)));
        assert!(arbiter.is_muted());
        assert!(!arbiter.is_speaking());
        assert_eq!(recorder.calls().last(), Some(&CoachCall::Stop));

        for _ in 0..5 {
            assert_eq!(
                arbiter.submit("静音期间", CuePriority::Emergency),
                SubmitOutcome::Dropped(DropReason::Muted)
            );
        }
        assert_eq!(
            recorder.speak_count(),
            1,
            "muted cues never reach the coach"
        );
        assert_eq!(recorder.stop_count(), 1);

        assert!(!arbiter.toggle_muted());
        assert!(matches!(
            arbiter.submit("恢复后的新提示", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(recorder.speak_count(), 2);
        assert_eq!(recorder.active_utterances(), 1);
    }

    #[test]
    fn muting_while_idle_does_not_touch_the_coach() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        assert_eq!(arbiter.set_muted(true), None);
        assert_eq!(recorder.calls(), vec![]);
        assert_eq!(
            arbiter.submit("提示", CuePriority::Narration),
            SubmitOutcome::Dropped(DropReason::Muted)
        );
    }

    #[test]
    fn emergency_skip_clears_the_current_utterance_once() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        arbiter.submit("讲解", CuePriority::Narration);
        assert_eq!(arbiter.stop(StopReason::Skipped), Some(CueId::new(1)));
        assert!(!arbiter.is_speaking());
        assert_eq!(arbiter.stop(StopReason::Skipped), None);
        assert_eq!(recorder.stop_count(), 1);
    }

    #[test]
    fn stale_finish_events_cannot_clear_a_newer_cue() {
        let coach = RecordingCoach::default();
        let mut arbiter = CueArbiter::new(coach);

        let first = match arbiter.submit("第一句", CuePriority::Narration) {
            SubmitOutcome::Started(id) => id,
            other => panic!("expected start, got {other:?}"),
        };
        assert!(arbiter.finish(first));
        assert!(!arbiter.is_speaking());

        let second = match arbiter.submit("第二句", CuePriority::Narration) {
            SubmitOutcome::Started(id) => id,
            other => panic!("expected start, got {other:?}"),
        };
        assert!(!arbiter.finish(first), "stale id must be ignored");
        assert_eq!(arbiter.current_id(), Some(second));
    }

    #[test]
    fn the_total_order_drops_same_or_lower_and_preempts_strictly_higher() {
        for speaking in CuePriority::ALL {
            for arriving in CuePriority::ALL {
                let coach = RecordingCoach::default();
                let recorder = coach.clone();
                let mut arbiter = CueArbiter::new(coach);
                assert!(matches!(
                    arbiter.submit("正在播报", speaking),
                    SubmitOutcome::Started(_)
                ));

                let outcome = arbiter.submit("新提示", arriving);
                if arriving > speaking {
                    assert!(
                        matches!(outcome, SubmitOutcome::Preempted { .. }),
                        "{arriving:?} should preempt {speaking:?}, got {outcome:?}"
                    );
                    assert_eq!(recorder.stop_count(), 1);
                    assert_eq!(recorder.active_utterances(), 1);
                } else {
                    assert_eq!(
                        outcome,
                        SubmitOutcome::Dropped(DropReason::Busy),
                        "{arriving:?} must yield to {speaking:?}"
                    );
                    assert_eq!(recorder.stop_count(), 0);
                    assert_eq!(recorder.active_utterances(), 1);
                }
            }
        }
    }

    #[test]
    fn a_preempted_sentence_is_discarded_and_never_replayed() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        // Narration is speaking; a station guidance sentence preempts it.
        let narration = match arbiter.submit("开场讲解", CuePriority::Narration) {
            SubmitOutcome::Started(id) => id,
            other => panic!("expected start, got {other:?}"),
        };
        assert!(matches!(
            arbiter.submit("请后退半步", CuePriority::StationGuidance),
            SubmitOutcome::Preempted { stopped, .. } if stopped == narration
        ));
        assert_eq!(recorder.speak_count(), 2);

        // Finishing the new sentence leaves the arbiter idle; the narrating
        // sentence is not resumed or re-queued.
        assert!(arbiter.finish(arbiter.current_id().expect("station cue id")));
        assert!(!arbiter.is_speaking());
        assert_eq!(
            recorder.speak_count(),
            2,
            "the preempted narration must not be replayed"
        );
    }

    #[test]
    fn a_rep_count_yields_to_a_correction_and_is_never_replayed() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        // The count starts, then a same-cycle correction preempts it.
        let rep = match arbiter.submit("八次", CuePriority::RepCount) {
            SubmitOutcome::Started(id) => id,
            other => panic!("expected start, got {other:?}"),
        };
        assert!(matches!(
            arbiter.submit("膝盖方向再稳一点", CuePriority::Correction),
            SubmitOutcome::Preempted { stopped, .. } if stopped == rep
        ));

        // Finishing the correction leaves the arbiter idle. The preempted
        // count is gone, not queued or replayed.
        assert!(arbiter.finish(arbiter.current_id().expect("correction id")));
        assert!(!arbiter.is_speaking());
        assert_eq!(
            recorder.speak_count(),
            2,
            "only the count and the correction may reach the coach"
        );
        assert_eq!(
            recorder.calls().last(),
            Some(&CoachCall::Speak {
                id: CueId::new(2),
                text: "膝盖方向再稳一点".to_string(),
                priority: CuePriority::Correction,
            })
        );
    }

    #[test]
    fn a_rep_count_arriving_while_a_correction_speaks_is_dropped_outright() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        arbiter.submit("下放慢一点", CuePriority::Correction);
        for count in ["三次", "五次", "八次"] {
            assert_eq!(
                arbiter.submit(count, CuePriority::RepCount),
                SubmitOutcome::Dropped(DropReason::Busy),
                "a lower-priority count must never interrupt or queue"
            );
        }
        assert_eq!(recorder.speak_count(), 1);
        assert_eq!(recorder.stop_count(), 0);

        assert!(arbiter.finish(arbiter.current_id().expect("correction id")));
        assert!(!arbiter.is_speaking());
        assert_eq!(
            recorder.speak_count(),
            1,
            "the dropped counts are not replayed later"
        );
    }

    #[test]
    fn rest_reminders_share_the_single_sentence_arbiter() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        assert!(matches!(
            arbiter.submit("休息还剩十秒", CuePriority::RestReminder),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(
            arbiter.submit("休息还剩五秒", CuePriority::RestReminder),
            SubmitOutcome::Dropped(DropReason::Busy),
            "the second reminder cannot overlap the first"
        );
        assert_eq!(
            arbiter.submit("九次", CuePriority::RepCount),
            SubmitOutcome::Dropped(DropReason::Busy)
        );
        assert_eq!(
            arbiter.submit("请回到画面中", CuePriority::Emergency),
            SubmitOutcome::Preempted {
                started: CueId::new(4),
                stopped: CueId::new(1),
            },
            "an emergency still preempts the reminder"
        );
        assert_eq!(recorder.active_utterances(), 1);
    }

    #[test]
    fn empty_text_is_not_sent_to_the_backend() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        assert_eq!(
            arbiter.submit("   ", CuePriority::Narration),
            SubmitOutcome::Dropped(DropReason::EmptyText)
        );
        assert_eq!(recorder.calls(), vec![]);
    }

    #[test]
    fn each_category_switch_gates_only_its_own_class() {
        // Full 16-row matrix: for every one of the four switches and every
        // priority, a cue is dropped exactly when its own class is off.
        for category in CueCategory::ALL {
            for priority in CuePriority::ALL {
                let coach = RecordingCoach::default();
                let recorder = coach.clone();
                let mut arbiter = CueArbiter::new(coach);
                arbiter.set_gates(VoiceGates::ALL_ON.with(category, false));

                let outcome = arbiter.submit("提示", priority);
                if CueCategory::of(priority) == category {
                    assert_eq!(
                        outcome,
                        SubmitOutcome::Dropped(DropReason::CategoryOff(category)),
                        "{priority:?} should be off with {category:?}"
                    );
                    assert_eq!(recorder.speak_count(), 0);
                } else {
                    assert!(
                        matches!(outcome, SubmitOutcome::Started(_)),
                        "{priority:?} must still speak when {category:?} is off"
                    );
                    assert_eq!(recorder.speak_count(), 1);
                }
            }
        }
    }

    #[test]
    fn switching_one_class_off_does_not_stop_a_playing_other_class() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);

        assert!(matches!(
            arbiter.submit("正在讲解", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        arbiter.set_gates(VoiceGates::ALL_ON.with(CueCategory::LiveCue, false));
        assert!(arbiter.is_speaking());
        assert_eq!(recorder.stop_count(), 0, "no cascade stop");

        // Its own class may still finish and the next narration still arrives.
        assert!(arbiter.finish(arbiter.current_id().unwrap()));
        assert!(matches!(
            arbiter.submit("下一条讲解", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        assert!(arbiter.finish(arbiter.current_id().unwrap()));
        assert!(matches!(
            arbiter.submit("九次", CuePriority::RepCount),
            SubmitOutcome::Started(_)
        ));
    }

    #[test]
    fn the_profile_is_stamped_on_every_spoken_cue() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);
        assert_eq!(arbiter.profile(), SpeechProfile::default());

        arbiter.set_profile(SpeechProfile::new(SpeechRate::Slow, 0.35));
        assert!(matches!(
            arbiter.submit("慢一点说", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(
            recorder.last_profile(),
            Some(SpeechProfile::new(SpeechRate::Slow, 0.35))
        );

        // The profile also survives a preemption: the new cue carries it too.
        arbiter.set_profile(SpeechProfile::new(SpeechRate::Fast, 1.0));
        assert!(matches!(
            arbiter.submit("安全提示", CuePriority::Emergency),
            SubmitOutcome::Preempted { .. }
        ));
        assert_eq!(
            recorder.last_profile(),
            Some(SpeechProfile::new(SpeechRate::Fast, 1.0))
        );
    }

    #[test]
    fn a_preview_speaks_one_sentence_and_never_queues_or_increments_ids() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);
        // Even with every category switch off, the preview must be audible:
        // otherwise the user could not test a configuration they just changed.
        arbiter.set_gates(VoiceGates {
            demo_narration: false,
            live_cue: false,
            rep_count: false,
            rest_reminder: false,
        });
        arbiter.set_profile(SpeechProfile::new(SpeechRate::Slow, 0.5));

        assert_eq!(arbiter.speak_preview("试听一句"), Some(PREVIEW_CUE_ID));
        assert_eq!(recorder.speak_count(), 1);
        assert_eq!(
            recorder.calls(),
            vec![CoachCall::Speak {
                id: PREVIEW_CUE_ID,
                text: "试听一句".to_string(),
                priority: CuePriority::Narration,
            }]
        );
        assert_eq!(
            recorder.last_profile(),
            Some(SpeechProfile::new(SpeechRate::Slow, 0.5))
        );
        assert_eq!(arbiter.current_id(), Some(PREVIEW_CUE_ID));
        assert!(arbiter.finish(PREVIEW_CUE_ID));

        // A muted preview is silent and does not touch the backend.
        arbiter.set_muted(true);
        assert_eq!(arbiter.speak_preview("静音试听"), None);
        assert_eq!(recorder.speak_count(), 1);
        assert_eq!(arbiter.dropped_count(), 0, "preview is not a dropped cue");

        // The reserved id never advances the real cue counter.
        arbiter.set_muted(false);
        arbiter.set_gates(VoiceGates::ALL_ON);
        match arbiter.submit("正常提示", CuePriority::Narration) {
            SubmitOutcome::Started(id) => assert_eq!(id, CueId::new(1)),
            other => panic!("expected start, got {other:?}"),
        }
    }

    #[test]
    fn a_preview_stops_the_current_sentence_so_two_engines_never_overlap() {
        let coach = RecordingCoach::default();
        let recorder = coach.clone();
        let mut arbiter = CueArbiter::new(coach);
        arbiter.submit("正在讲解", CuePriority::Narration);

        assert_eq!(arbiter.speak_preview("试听"), Some(PREVIEW_CUE_ID));
        assert_eq!(recorder.stop_count(), 1);
        assert_eq!(recorder.active_utterances(), 1);
        assert_eq!(arbiter.current_id(), Some(PREVIEW_CUE_ID));
    }

    #[test]
    fn replacing_the_coach_stops_the_old_backend_and_keeps_the_settings() {
        let old = RecordingCoach::default();
        let old_recorder = old.clone();
        let mut arbiter = CueArbiter::new(old);
        arbiter.set_muted(false);
        arbiter.set_gates(VoiceGates::ALL_ON.with(CueCategory::RestReminder, false));
        arbiter.set_profile(SpeechProfile::new(SpeechRate::Fast, 0.4));
        arbiter.submit("旧引擎正在说", CuePriority::Narration);

        let new = RecordingCoach::default();
        let new_recorder = new.clone();
        assert_eq!(
            arbiter.replace_coach(new),
            Some(CueId::new(1)),
            "the old cue is stopped on the old backend"
        );
        assert_eq!(old_recorder.stop_count(), 1);
        assert!(!arbiter.gates().rest_reminder);
        assert_eq!(arbiter.profile(), SpeechProfile::new(SpeechRate::Fast, 0.4));

        assert!(matches!(
            arbiter.submit("新引擎", CuePriority::Narration),
            SubmitOutcome::Started(_)
        ));
        assert_eq!(new_recorder.speak_count(), 1);
    }
}
