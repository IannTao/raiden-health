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

use crate::coach::{CueId, CuePriority, SpeechCue, VoiceCoach};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// The global mute switch is on.
    Muted,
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
    current: Option<ActiveCue>,
    dropped: u64,
}

impl<C: VoiceCoach> CueArbiter<C> {
    pub fn new(coach: C) -> Self {
        Self {
            coach,
            next_id: 1,
            muted: false,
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
        self.coach.speak(&SpeechCue::new(id, text, priority));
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
}
