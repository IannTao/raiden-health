//! Background sherpa-onnx VITS synthesis worker.
//!
//! Model creation and synthesis are CPU-heavy and must never block the Bevy
//! update loop. The worker owns the `OfflineTts` instance, turns each cue into
//! a 48 kHz stereo WAV buffer and caches fixed narration lines. Playback is
//! done by Bevy/rodio; this module only produces bytes.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use bevy::log::{info, warn};
use crossbeam_channel::{Receiver, Sender, unbounded};
use raiden_voice::pcm;
use raiden_voice::{CueId, SpeechCue, SpeechRate, VoiceCoach};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsVitsModelConfig,
};

/// Speaker used by the multi-speaker AISHELL-3 model.
const SPEAKER_ID: i32 = 88;
const NUM_THREADS: i32 = 2;

#[derive(Debug)]
pub enum WorkerCommand {
    Speak {
        id: CueId,
        text: String,
        rate: SpeechRate,
    },
    Stop,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Ready {
        sample_rate: u32,
    },
    Failed {
        reason: String,
    },
    Clip {
        id: CueId,
        wav: Arc<[u8]>,
        duration_seconds: f32,
    },
    ClipFailed {
        id: CueId,
        reason: String,
    },
}

pub struct SherpaCoach {
    commands: Sender<WorkerCommand>,
}

impl SherpaCoach {
    /// Spawns the worker and returns the coach plus the event stream.
    pub fn spawn(model_dir: PathBuf) -> (Self, Receiver<WorkerEvent>) {
        let (commands, command_rx) = unbounded();
        let (event_tx, events) = unbounded();
        let spawned = thread::Builder::new()
            .name("raiden-tts".to_string())
            .spawn(move || worker(model_dir, &command_rx, &event_tx));
        if let Err(error) = spawned {
            warn!("无法启动离线语音线程：{error}");
        }
        (Self { commands }, events)
    }
}

impl VoiceCoach for SherpaCoach {
    fn speak(&mut self, cue: &SpeechCue) {
        let _ = self.commands.send(WorkerCommand::Speak {
            id: cue.id,
            text: cue.text.clone(),
            rate: cue.profile().rate,
        });
    }

    fn stop(&mut self) {
        let _ = self.commands.send(WorkerCommand::Stop);
    }
}

fn worker(model_dir: PathBuf, commands: &Receiver<WorkerCommand>, events: &Sender<WorkerEvent>) {
    let created = std::time::Instant::now();
    let tts = match build_tts(&model_dir) {
        Ok(tts) => tts,
        Err(reason) => {
            warn!("离线神经网络语音初始化失败：{reason}");
            let _ = events.send(WorkerEvent::Failed { reason });
            return;
        }
    };
    let sample_rate = tts.sample_rate().max(1) as u32;
    info!(
        "离线神经网络语音已就绪：采样率 {} Hz，模型加载耗时 {:?}",
        sample_rate,
        created.elapsed()
    );
    if events.send(WorkerEvent::Ready { sample_rate }).is_err() {
        return;
    }

    let mut cache: HashMap<(String, SpeechRate), CachedClip> = HashMap::new();
    for command in commands {
        let WorkerCommand::Speak { id, text, rate } = command else {
            continue;
        };

        if let Some(clip) = cache.get(&(text.clone(), rate)) {
            if events
                .send(WorkerEvent::Clip {
                    id,
                    wav: clip.wav.clone(),
                    duration_seconds: clip.duration_seconds,
                })
                .is_err()
            {
                return;
            }
            continue;
        }

        let started = std::time::Instant::now();
        match synthesize(&tts, &text, rate) {
            Ok((wav, duration_seconds)) => {
                let wav: Arc<[u8]> = Arc::from(wav);
                cache.insert(
                    (text.clone(), rate),
                    CachedClip {
                        wav: wav.clone(),
                        duration_seconds,
                    },
                );
                info!(
                    "语音合成完成：{:?}（语速 {}，音频 {:.2}s，缓存 {} 条）",
                    started.elapsed(),
                    rate.label_zh(),
                    duration_seconds,
                    cache.len()
                );
                if events
                    .send(WorkerEvent::Clip {
                        id,
                        wav,
                        duration_seconds,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Err(reason) => {
                warn!("离线语音合成失败：{reason}");
                let _ = events.send(WorkerEvent::ClipFailed { id, reason });
            }
        }
    }
}

fn synthesize(tts: &OfflineTts, text: &str, rate: SpeechRate) -> Result<(Vec<u8>, f32), String> {
    let generation = GenerationConfig {
        sid: SPEAKER_ID,
        speed: rate.speed_factor(),
        silence_scale: 0.2,
        ..Default::default()
    };
    let audio = tts
        .generate_with_config(text, &generation, None::<fn(&[f32], f32) -> bool>)
        .ok_or_else(|| "模型没有返回音频".to_string())?;
    if audio.samples().is_empty() {
        return Err("模型返回了空音频".to_string());
    }
    Ok(pcm::wav_from_model(
        audio.samples(),
        audio.sample_rate().max(1) as u32,
    ))
}

fn build_tts(model_dir: &Path) -> Result<OfflineTts, String> {
    let path = |name: &str| Some(model_dir.join(name).to_string_lossy().into_owned());
    let rule_fsts = ["phone.fst", "date.fst", "number.fst", "new_heteronym.fst"]
        .into_iter()
        .map(|name| model_dir.join(name).to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(",");

    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: path("model.onnx"),
                lexicon: path("lexicon.txt"),
                tokens: path("tokens.txt"),
                ..Default::default()
            },
            num_threads: NUM_THREADS,
            debug: false,
            ..Default::default()
        },
        rule_fsts: Some(rule_fsts),
        max_num_sentences: 1,
        silence_scale: 0.2,
        ..Default::default()
    };

    OfflineTts::create(&config).ok_or_else(|| "无法创建 sherpa-onnx TTS 引擎".to_string())
}

struct CachedClip {
    wav: Arc<[u8]>,
    duration_seconds: f32,
}
