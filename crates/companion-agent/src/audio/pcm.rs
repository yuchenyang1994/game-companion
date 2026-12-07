use anyhow::{Context, Result};
use base64::Engine;

pub fn f32_to_pcm16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
        .collect()
}

pub fn pcm16_to_f32(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&s| s as f32 / i16::MAX as f32)
        .collect()
}

pub fn encode_pcm16_b64(samples: &[i16]) -> String {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(&bytes)
}

pub fn decode_pcm16_b64(b64: &str) -> Result<Vec<i16>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .context("failed to decode base64 pcm16 audio")?;
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    Ok(out)
}

/// 连续相位线性插值单声道重采样器（跨回调保持相位连续，消除 44.1kHz -> 16kHz 块边界咔哒噪声）
pub struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    step: f64,
    next_pos: f64,
    prev_sample: Option<f32>,
}

impl LinearResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let step = if src_rate > 0 && dst_rate > 0 {
            src_rate as f64 / dst_rate as f64
        } else {
            1.0
        };
        Self {
            src_rate,
            dst_rate,
            step,
            next_pos: 0.0,
            prev_sample: None,
        }
    }

    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() || self.src_rate == 0 || self.dst_rate == 0 {
            return Vec::new();
        }
        if self.src_rate == self.dst_rate {
            self.prev_sample = input.last().copied();
            return input.to_vec();
        }

        let mut out = Vec::with_capacity(((input.len() as f64) / self.step).ceil() as usize + 2);
        let n = input.len();
        let last_prev = self.prev_sample.unwrap_or(input[0]);

        while self.next_pos < (n as f64 - 1.0) {
            let sample = if self.next_pos < 0.0 {
                let frac = (self.next_pos + 1.0) as f32;
                last_prev + (input[0] - last_prev) * frac
            } else {
                let idx = self.next_pos.floor() as usize;
                let frac = (self.next_pos - idx as f64) as f32;
                let a = input[idx];
                let b = input[(idx + 1).min(n - 1)];
                a + (b - a) * frac
            };
            out.push(sample);
            self.next_pos += self.step;
        }

        self.next_pos -= n as f64;
        self.prev_sample = Some(input[n - 1]);
        out
    }
}

/// 将 16kHz PCM16 编码为标准 WAV（用于本机麦克风排查回放）
pub fn encode_wav_pcm16(sample_rate: u32, pcm16: &[i16]) -> Vec<u8> {
    let data_bytes = (pcm16.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in pcm16 {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// 轻量线性插值单声道重采样（纯 CPU、零外部依赖，适合语音 16kHz <-> 44.1/48kHz 实时转换）
pub fn resample_mono_f32(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return input.to_vec();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input.get(idx).copied().unwrap_or(0.0);
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// 将多声道交错采样混合为单声道 f32
pub fn mix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let frames = interleaved.len() / channels;
    let mut out = Vec::with_capacity(frames);
    let inv = 1.0 / channels as f32;
    for chunk in interleaved.chunks_exact(channels) {
        let sum: f32 = chunk.iter().copied().sum();
        out.push(sum * inv);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_b64_round_trip_and_resample_work() {
        let orig = vec![-16000i16, -1, 0, 1, 16000, 32767];
        let b64 = encode_pcm16_b64(&orig);
        let decoded = decode_pcm16_b64(&b64).unwrap();
        assert_eq!(orig, decoded);

        let sine_48k: Vec<f32> = (0..480)
            .map(|i| (i as f32 * 0.1).sin() * 0.5)
            .collect();
        let down_16k = resample_mono_f32(&sine_48k, 48_000, 16_000);
        assert_eq!(down_16k.len(), 160);

        // 连续分块重采样 44100 -> 16000（模拟 PipeWire 25ms 回调）
        let mut r = LinearResampler::new(44_100, 16_000);
        let mut total_out = 0usize;
        for _ in 0..40 {
            let chunk = vec![0.25f32; 1102];
            total_out += r.push(&chunk).len();
        }
        // 40 * 1102 = 44080 样本 ≈ 1 秒 -> 约 15992 个 16kHz 样本
        assert!((total_out as isize - 15_992).abs() <= 4);
    }
}
