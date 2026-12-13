//! In-memory recording backend for tests (and optional debug tooling).

use std::cell::RefCell;
use std::rc::Rc;

use crate::coach::{CueId, CuePriority, SpeechCue, VoiceCoach};
use crate::settings::SpeechProfile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoachCall {
    Speak {
        id: CueId,
        text: String,
        priority: CuePriority,
    },
    Stop,
}

/// A [`VoiceCoach`] that records every call instead of touching audio.
///
/// Cloning the coach shares the recording, which keeps the test assertion
/// side independent from the arbiter that owns the backend.
#[derive(Debug, Clone, Default)]
pub struct RecordingCoach {
    calls: Rc<RefCell<Vec<CoachCall>>>,
    profiles: Rc<RefCell<Vec<(CueId, SpeechProfile)>>>,
}

impl RecordingCoach {
    pub fn calls(&self) -> Vec<CoachCall> {
        self.calls.borrow().clone()
    }

    /// The rate and volume each `Speak` was stamped with, in call order.
    ///
    /// This is the assertion point for "volume and rate really reach the audio
    /// path" without opening an audio device (#37).
    pub fn profiles(&self) -> Vec<(CueId, SpeechProfile)> {
        self.profiles.borrow().clone()
    }

    /// The profile of the most recent `Speak`, if any.
    pub fn last_profile(&self) -> Option<SpeechProfile> {
        self.profiles.borrow().last().map(|(_, profile)| *profile)
    }

    pub fn speak_count(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, CoachCall::Speak { .. }))
            .count()
    }

    pub fn stop_count(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, CoachCall::Stop))
            .count()
    }

    /// Number of utterances that started and have not been stopped or
    /// finished by the test. Used to prove that speech never overlaps.
    pub fn active_utterances(&self) -> usize {
        let mut active = 0usize;
        for call in self.calls.borrow().iter() {
            match call {
                CoachCall::Speak { .. } => active += 1,
                CoachCall::Stop => active = active.saturating_sub(1),
            }
        }
        active
    }
}

impl VoiceCoach for RecordingCoach {
    fn speak(&mut self, cue: &SpeechCue) {
        self.calls.borrow_mut().push(CoachCall::Speak {
            id: cue.id,
            text: cue.text.clone(),
            priority: cue.priority,
        });
        self.profiles.borrow_mut().push((cue.id, cue.profile()));
    }

    fn stop(&mut self) {
        self.calls.borrow_mut().push(CoachCall::Stop);
    }
}
