//! Optional beat click for the no-recognition companion mode (#30).
//!
//! The 3D companion window already plays one full cycle per suggested tempo;
//! this module adds an *optional* audible click on every cycle. The tempo
//! clock is pure and can be driven with synthetic deltas in `cargo test`; the
//! Bevy layer only converts the counted beats into a short synthesized click.

use std::sync::Arc;
use std::time::Duration;

use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;

use crate::screens::Screen;
use crate::voice::VoiceRuntime;
use crate::workout::WorkoutState;

/// Click gain; deliberately below the voice so it never masks a cue.
const BEAT_VOLUME: f32 = 0.28;

/// A sink for beat indices. Tests record into a Vec instead of an audio device.
pub trait BeatSink {
    /// One beat at the given 0-based cycle index.
    fn beat(&mut self, index: u32);
}

impl BeatSink for Vec<u32> {
    fn beat(&mut self, index: u32) {
        self.push(index);
    }
}

/// Pure tempo clock that emits one beat per completed cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct BeatClock {
    cycle_seconds: f32,
    elapsed: f32,
    emitted: u32,
}

impl BeatClock {
    /// A clock for one beat every `tempo_seconds` seconds.
    pub fn new(tempo_seconds: u8) -> Self {
        Self {
            cycle_seconds: f32::from(tempo_seconds.max(1)),
            elapsed: 0.0,
            emitted: 0,
        }
    }

    /// Advances the clock and returns the beats crossed in this delta.
    pub fn tick(&mut self, delta: Duration, sink: &mut impl BeatSink) -> u32 {
        let seconds = delta.as_secs_f32().max(0.0);
        self.elapsed += seconds;
        let due = (self.elapsed / self.cycle_seconds).floor();
        let due = if due.is_finite() && due >= 0.0 {
            due as u32
        } else {
            self.emitted
        };
        let mut crossed = 0;
        while self.emitted < due {
            sink.beat(self.emitted);
            self.emitted = self.emitted.saturating_add(1);
            crossed += 1;
        }
        crossed
    }

    /// Restarts at the top of a cycle. Used by the tests to prove a new set
    /// resets both the phase and the beat index.
    #[cfg(test)]
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
        self.emitted = 0;
    }

    /// Seconds per beat.
    pub fn cycle_seconds(&self) -> f32 {
        self.cycle_seconds
    }

    /// Beats emitted so far (asserted by the beat-clock tests).
    #[cfg(test)]
    pub fn emitted(&self) -> u32 {
        self.emitted
    }
}

/// Per-session beat-sound state. Off by default: the user opts in from the
/// companion workout page.
#[derive(Resource, Debug, Default)]
pub struct BeatSoundRuntime {
    enabled: bool,
    session_serial: Option<u64>,
    set: u8,
    clock: Option<BeatClock>,
    click: Option<Handle<AudioSource>>,
}

impl BeatSoundRuntime {
    /// Whether the user turned the beat click on.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Toggles the click and returns the new state.
    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    /// Follows a new training session. The toggle resets to off so a later
    /// practice is silent unless the user asks for it again.
    pub fn begin_session(&mut self, session_serial: u64, tempo_seconds: u8) {
        if self.session_serial != Some(session_serial) {
            self.session_serial = Some(session_serial);
            self.set = 0;
            self.clock = Some(BeatClock::new(tempo_seconds));
            self.enabled = false;
        }
    }

    /// Follows the current set; a new set restarts the beat phase.
    pub fn begin_set(&mut self, set: u8, tempo_seconds: u8) {
        let clock = self
            .clock
            .get_or_insert_with(|| BeatClock::new(tempo_seconds));
        if self.set != set || (clock.cycle_seconds() - f32::from(tempo_seconds.max(1))).abs() > 0.01
        {
            self.set = set;
            *clock = BeatClock::new(tempo_seconds);
        }
    }

    /// Advances the beat clock while the click is on. Returns the beats due
    /// this frame (normally zero or one).
    pub fn tick(&mut self, delta: Duration, beats: &mut Vec<u32>) -> u32 {
        if !self.enabled {
            return 0;
        }
        let Some(clock) = self.clock.as_mut() else {
            return 0;
        };
        clock.tick(delta, beats)
    }
}

/// Bevy plugin: the click only runs on the companion workout page.
pub struct BeatSoundPlugin;

impl Plugin for BeatSoundPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BeatSoundRuntime>().add_systems(
            Update,
            tick_beat_sound.run_if(in_state(Screen::WorkoutPreview)),
        );
    }
}

fn tick_beat_sound(
    time: Res<Time>,
    state: Res<WorkoutState>,
    custom: Res<crate::custom_exercises::CustomExercises>,
    voice: Res<VoiceRuntime>,
    mut runtime: ResMut<BeatSoundRuntime>,
    mut commands: Commands,
    mut audio_sources: ResMut<Assets<AudioSource>>,
) {
    let tempo = custom.tempo_seconds(state.exercise_id());
    runtime.begin_session(state.session_serial(), tempo);
    if !state.is_demo_only() || !state.stage_is_active() || state.is_paused() {
        return;
    }
    runtime.begin_set(state.current_set(), tempo);
    if voice.is_muted() {
        // The click follows the global mute like every other sound.
        return;
    }
    let mut beats = Vec::new();
    runtime.tick(time.delta(), &mut beats);
    if beats.is_empty() {
        return;
    }
    let handle = runtime
        .click
        .get_or_insert_with(|| audio_sources.add(AudioSource { bytes: click_wav() }))
        .clone();
    for _ in 0..beats.len().min(2) {
        commands.spawn((
            AudioPlayer::new(handle.clone()),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(BEAT_VOLUME)),
        ));
    }
}

/// A short 48 kHz 16-bit mono click. Synthesized in memory so the app needs no
/// extra asset or dependency.
fn click_wav() -> Arc<[u8]> {
    const SAMPLE_RATE: u32 = 48_000;
    const SECONDS: f32 = 0.055;
    let samples = (SAMPLE_RATE as f32 * SECONDS) as u32;
    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for index in 0..samples {
        let t = index as f32 / SAMPLE_RATE as f32;
        let envelope = (-t * 78.0).exp();
        let sample = (std::f32::consts::TAU * 1_250.0 * t).sin() * envelope * 0.55;
        let value =
            (sample * f32::from(i16::MAX)).clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        pcm.extend_from_slice(&value.to_le_bytes());
    }

    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_emits_one_beat_per_cycle() {
        let mut clock = BeatClock::new(4);
        let mut beats = Vec::new();
        clock.tick(Duration::from_millis(3_900), &mut beats);
        assert!(beats.is_empty(), "no beat before the first full cycle");
        clock.tick(Duration::from_millis(100), &mut beats);
        assert_eq!(beats, vec![0]);
        clock.tick(Duration::from_secs(8), &mut beats);
        assert_eq!(beats, vec![0, 1, 2], "a stalled frame catches up once");
        assert_eq!(clock.emitted(), 3);
    }

    #[test]
    fn resetting_restarts_the_phase_and_index() {
        let mut clock = BeatClock::new(3);
        let mut beats = Vec::new();
        clock.tick(Duration::from_secs(6), &mut beats);
        assert_eq!(beats, vec![0, 1]);
        clock.reset();
        assert_eq!(clock.emitted(), 0);
        let mut after = Vec::new();
        clock.tick(Duration::from_secs(3), &mut after);
        assert_eq!(after, vec![0]);
    }

    #[test]
    fn the_toggle_is_off_by_default_and_stays_within_a_session() {
        let mut runtime = BeatSoundRuntime::default();
        assert!(!runtime.is_enabled());
        runtime.begin_session(1, 4);
        assert!(!runtime.is_enabled(), "the click is opt-in");
        assert!(runtime.toggle());
        let mut beats = Vec::new();
        runtime.begin_set(1, 4);
        runtime.tick(Duration::from_secs(4), &mut beats);
        assert_eq!(beats, vec![0]);
        // The next set restarts the phase but keeps the user's toggle.
        runtime.begin_set(2, 4);
        runtime.tick(Duration::from_secs(4), &mut beats);
        assert_eq!(beats.last(), Some(&0));
        // A new session resets to silent.
        runtime.begin_session(2, 4);
        assert!(!runtime.is_enabled());
    }

    #[test]
    fn the_synthesized_click_is_a_valid_short_pcm_wav() {
        let bytes = click_wav();
        assert!(bytes.len() > 44);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[36..40], b"data");
        let data_len = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), 44 + data_len);
    }
}
