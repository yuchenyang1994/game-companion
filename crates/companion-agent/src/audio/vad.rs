use std::collections::VecDeque;

/// 16 kHz 单声道 VAD 参数（针对游戏聊天“短停顿 + 快速打断”调优）
#[derive(Debug, Clone)]
pub struct VadConfig {
    /// 语音起始判定时长（毫秒，默认 220ms，快速触发 Barge-in 打断）
    pub min_speech_ms: u32,
    /// 尾静音收尾时长（毫秒，默认 750ms，容忍打游戏躲招时的半秒停顿）
    pub end_silence_ms: u32,
    /// Pre-roll 缓冲时长（毫秒，默认 300ms，防吞开头第一个字）
    pub pre_roll_ms: u32,
    /// 最长单段说话时长（秒，默认 20s 防止长麦卡死）
    pub max_speech_secs: u32,
    /// 最低 RMS 能量门限
    pub min_rms_threshold: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            min_speech_ms: 220,
            end_silence_ms: 750,
            pre_roll_ms: 300,
            max_speech_secs: 20,
            min_rms_threshold: 0.018,
        }
    }
}

#[derive(Debug, Clone)]
pub enum VadEvent {
    /// 确认玩家开始说话（可立即触发 <50ms Barge-in 打断 TTS）
    SpeechStart,
    /// 完整一段人声结束，附带 16 kHz f32 采样（含 pre-roll）
    SpeechEnd(Vec<f32>),
}

/// 跨平台零依赖自适应能量 VAD（自动跟踪底噪 + Pre-roll + 尾静音防切碎；
/// 当本地下载了 silero_vad.onnx 且启用 local-sherpa feature 时可切换为 Silero VAD）
pub struct AdaptiveEnergyVad {
    cfg: VadConfig,
    noise_floor: f32,
    pre_roll: VecDeque<f32>,
    pre_roll_cap: usize,
    in_speech: bool,
    speech_ms: u32,
    silence_ms: u32,
    speech_started_emitted: bool,
    current_segment: Vec<f32>,
}

impl AdaptiveEnergyVad {
    pub fn new(cfg: VadConfig) -> Self {
        let pre_roll_cap = (16 * cfg.pre_roll_ms) as usize;
        Self {
            cfg,
            noise_floor: 0.008,
            pre_roll: VecDeque::with_capacity(pre_roll_cap + 512),
            pre_roll_cap,
            in_speech: false,
            speech_ms: 0,
            silence_ms: 0,
            speech_started_emitted: false,
            current_segment: Vec::new(),
        }
    }

    /// 喂入一段 16 kHz 单声道 f32 音频块（建议 20-50ms），返回可能触发的 VAD 事件
    pub fn process_16k(&mut self, samples: &[f32], extra_threshold_boost: f32) -> Vec<VadEvent> {
        let mut events = Vec::new();
        if samples.is_empty() {
            return events;
        }

        let chunk_ms = ((samples.len() as u64 * 1000) / 16_000).max(1) as u32;
        let rms = compute_rms(samples);
        let threshold = (self.noise_floor * 2.6)
            .max(self.cfg.min_rms_threshold)
            * (1.0 + extra_threshold_boost.max(0.0));
        let is_voice = rms >= threshold;

        if !self.in_speech {
            // 仅在静默期缓慢跟踪环境底噪（防止风扇/空调底噪误触发）
            if !is_voice {
                self.noise_floor = self.noise_floor * 0.96 + rms * 0.04;
            }
            for &s in samples {
                if self.pre_roll.len() >= self.pre_roll_cap {
                    self.pre_roll.pop_front();
                }
                self.pre_roll.push_back(s);
            }

            if is_voice {
                self.speech_ms = self.speech_ms.saturating_add(chunk_ms);
                self.current_segment.extend_from_slice(samples);
                if self.speech_ms >= self.cfg.min_speech_ms {
                    self.in_speech = true;
                    self.silence_ms = 0;
                    // 把 pre-roll 拼到人声段开头，防吃第一字
                    let mut combined =
                        Vec::with_capacity(self.pre_roll.len() + self.current_segment.len());
                    combined.extend(self.pre_roll.iter().copied());
                    combined.extend_from_slice(&self.current_segment);
                    self.current_segment = combined;
                    self.pre_roll.clear();

                    if !self.speech_started_emitted {
                        self.speech_started_emitted = true;
                        events.push(VadEvent::SpeechStart);
                    }
                }
            } else {
                self.speech_ms = 0;
                self.current_segment.clear();
            }
        } else {
            self.current_segment.extend_from_slice(samples);
            if is_voice {
                self.silence_ms = 0;
            } else {
                self.silence_ms = self.silence_ms.saturating_add(chunk_ms);
            }

            let max_samples = (self.cfg.max_speech_secs as usize) * 16_000;
            if self.silence_ms >= self.cfg.end_silence_ms
                || self.current_segment.len() >= max_samples
            {
                let finished = std::mem::take(&mut self.current_segment);
                self.reset_state();
                events.push(VadEvent::SpeechEnd(finished));
            }
        }

        events
    }

    pub fn reset_state(&mut self) {
        self.in_speech = false;
        self.speech_ms = 0;
        self.silence_ms = 0;
        self.speech_started_emitted = false;
        self.current_segment.clear();
    }
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_vad_emits_speech_start_and_end_with_preroll() {
        let mut vad = AdaptiveEnergyVad::new(VadConfig {
            min_speech_ms: 100,
            end_silence_ms: 200,
            pre_roll_ms: 100,
            max_speech_secs: 10,
            min_rms_threshold: 0.02,
        });

        let quiet_50ms = vec![0.001f32; 800];
        let loud_50ms = vec![0.15f32; 800];

        // 先喂 150ms 静音建立 pre-roll
        for _ in 0..3 {
            assert!(vad.process_16k(&quiet_50ms, 0.0).is_empty());
        }

        // 连续 150ms 人声 -> 触发 SpeechStart
        let mut saw_start = false;
        for _ in 0..3 {
            for ev in vad.process_16k(&loud_50ms, 0.0) {
                if matches!(ev, VadEvent::SpeechStart) {
                    saw_start = true;
                }
            }
        }
        assert!(saw_start);

        // 随后 250ms 静音 -> 触发 SpeechEnd 且包含 pre-roll
        let mut segment = None;
        for _ in 0..5 {
            for ev in vad.process_16k(&quiet_50ms, 0.0) {
                if let VadEvent::SpeechEnd(samples) = ev {
                    segment = Some(samples);
                }
            }
        }
        let seg = segment.expect("should emit completed speech segment");
        assert!(seg.len() > 2400, "segment should preserve pre-roll + speech");
    }
}
