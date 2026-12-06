use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use tokio::sync::mpsc;

use crate::audio::pcm::{f32_to_pcm16, mix_to_mono, resample_mono_f32};
use crate::audio::player::AudioPlayer;
use crate::audio::vad::{AdaptiveEnergyVad, VadConfig, VadEvent};

#[derive(Debug, Clone)]
pub struct CapturedSpeech {
    pub sample_rate: u32,
    pub pcm16: Vec<i16>,
    /// "ptt" | "vad"
    pub source: String,
}

#[derive(Debug, Clone)]
pub enum MicEvent {
    /// VAD 检测到玩家开口插话（立刻触发打断）
    VadSpeechStart,
    /// 一段完整人声录音完成（来自自定义 PTT 松开 或 VAD 收尾）
    SpeechCaptured(CapturedSpeech),
}

struct RecorderState {
    ptt_active: bool,
    vad_enabled: bool,
    pre_roll: VecDeque<f32>,
    ptt_buffer: Vec<f32>,
    vad: AdaptiveEnergyVad,
}

/// 跨平台麦克风采集器（cpal：Linux PipeWire/ALSA + Windows WASAPI）：
/// - 同时支持自定义键盘/手柄 PTT 录制（含 250ms pre-roll）与可选常开麦 VAD 自动切片；
/// - AI 播放 TTS 期间自动提高 VAD 门限，降低外放残余回声误打断概率。
pub struct VoiceRecorder {
    state: Arc<Mutex<RecorderState>>,
    event_tx: mpsc::UnboundedSender<MicEvent>,
    available: Arc<AtomicBool>,
}

impl VoiceRecorder {
    pub fn start(
        vad_enabled: bool,
        player: Arc<dyn AudioPlayer>,
        event_tx: mpsc::UnboundedSender<MicEvent>,
    ) -> Self {
        let state = Arc::new(Mutex::new(RecorderState {
            ptt_active: false,
            vad_enabled,
            pre_roll: VecDeque::with_capacity(4800),
            ptt_buffer: Vec::new(),
            vad: AdaptiveEnergyVad::new(VadConfig::default()),
        }));
        let available = Arc::new(AtomicBool::new(false));

        let state_thread = Arc::clone(&state);
        let available_thread = Arc::clone(&available);
        let tx_thread = event_tx.clone();

        std::thread::Builder::new()
            .name("audio-input".to_string())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_input_device() else {
                    tracing::warn!("no default microphone input device found; voice input disabled");
                    return;
                };
                let Ok(config) = device.default_input_config() else {
                    tracing::warn!("failed to query default microphone input config");
                    return;
                };

                let src_rate = config.sample_rate().0;
                let channels = config.channels() as usize;
                let stream_cfg: cpal::StreamConfig = config.into();
                tracing::info!(src_rate, channels, "opened cpal microphone input stream");

                let stream_res = device.build_input_stream(
                    &stream_cfg,
                    move |data: &[f32], _| {
                        let mono = mix_to_mono(data, channels);
                        let samples_16k = resample_mono_f32(&mono, src_rate, 16_000);
                        if samples_16k.is_empty() {
                            return;
                        }

                        let mut st = state_thread.lock().unwrap();
                        if st.ptt_active {
                            // 最多保留 25 秒单次 PTT 录音
                            if st.ptt_buffer.len() < 16_000 * 25 {
                                st.ptt_buffer.extend_from_slice(&samples_16k);
                            }
                            return;
                        }

                        // 维护 250ms pre-roll，让按下 PTT 瞬间不丢开头半个字
                        for &s in &samples_16k {
                            if st.pre_roll.len() >= 4000 {
                                st.pre_roll.pop_front();
                            }
                            st.pre_roll.push_back(s);
                        }

                        if st.vad_enabled {
                            // AI 播放语音期间适当抬高 VAD 阈值防轻回声误打断
                            let boost = if player.is_playing() { 0.85 } else { 0.0 };
                            for ev in st.vad.process_16k(&samples_16k, boost) {
                                match ev {
                                    VadEvent::SpeechStart => {
                                        let _ = tx_thread.send(MicEvent::VadSpeechStart);
                                    }
                                    VadEvent::SpeechEnd(seg) => {
                                        if seg.len() >= 3200 {
                                            let _ = tx_thread.send(MicEvent::SpeechCaptured(
                                                CapturedSpeech {
                                                    sample_rate: 16_000,
                                                    pcm16: f32_to_pcm16(&seg),
                                                    source: "vad".to_string(),
                                                },
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    },
                    |err| tracing::warn!(error = %err, "microphone stream error"),
                    None,
                );

                match stream_res {
                    Ok(stream) => {
                        if let Err(err) = stream.play() {
                            tracing::warn!(error = %err, "failed to start microphone stream");
                            return;
                        }
                        available_thread.store(true, Ordering::SeqCst);
                        loop {
                            std::thread::sleep(Duration::from_secs(60));
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to build microphone stream");
                    }
                }
            })
            .ok();

        Self {
            state,
            event_tx,
            available,
        }
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    pub fn set_vad_enabled(&self, enabled: bool) {
        let mut st = self.state.lock().unwrap();
        st.vad_enabled = enabled;
        if !enabled {
            st.vad.reset_state();
        }
    }

    /// 响应自定义键盘/手柄 PTT 状态切换：按下开始收音，松开立刻吐出完整 16kHz PCM16 片段
    pub fn set_ptt_active(&self, active: bool) {
        let finished = {
            let mut guard = self.state.lock().unwrap();
            let st = &mut *guard;
            if active && !st.ptt_active {
                st.ptt_active = true;
                st.vad.reset_state();
                st.ptt_buffer.clear();
                st.ptt_buffer.extend(st.pre_roll.iter().copied());
                None
            } else if !active && st.ptt_active {
                st.ptt_active = false;
                let samples = std::mem::take(&mut st.ptt_buffer);
                // 过滤极短误触 (<250ms)
                if samples.len() >= 4000 {
                    Some(CapturedSpeech {
                        sample_rate: 16_000,
                        pcm16: f32_to_pcm16(&samples),
                        source: "ptt".to_string(),
                    })
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(clip) = finished {
            let _ = self.event_tx.send(MicEvent::SpeechCaptured(clip));
        }
    }
}
