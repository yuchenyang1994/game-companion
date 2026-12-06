use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use base64::Engine;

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
        .context("failed to decode pcm16 base64")?;
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    Ok(out)
}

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

/// 打包标准单声道 16-bit PCM WAV（供云端 OpenAI 兼容 STT 接口上传）
pub fn encode_wav_pcm16(sample_rate: u32, pcm16: &[i16]) -> Vec<u8> {
    let data_bytes = (pcm16.len() * 2) as u32;
    let byte_rate = sample_rate * 2;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in pcm16 {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

/// 解析标准 PCM16 WAV 或裸 PCM16（云端 TTS 返回）
pub fn decode_wav_pcm16(wav: &[u8]) -> Result<(u32, Vec<i16>)> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        bail!("invalid WAV header");
    }
    let mut sample_rate = 24_000u32;
    let mut channels = 1u16;
    let mut offset = 12usize;

    while offset + 8 <= wav.len() {
        let tag = &wav[offset..offset + 4];
        let size = u32::from_le_bytes([
            wav[offset + 4],
            wav[offset + 5],
            wav[offset + 6],
            wav[offset + 7],
        ]) as usize;
        let body_start = offset + 8;
        let body_end = (body_start + size).min(wav.len());

        if tag == b"fmt " && body_end - body_start >= 16 {
            channels = u16::from_le_bytes([wav[body_start + 2], wav[body_start + 3]]);
            sample_rate = u32::from_le_bytes([
                wav[body_start + 4],
                wav[body_start + 5],
                wav[body_start + 6],
                wav[body_start + 7],
            ]);
        } else if tag == b"data" {
            let data = &wav[body_start..body_end];
            let mut raw = Vec::with_capacity(data.len() / 2);
            for chunk in data.chunks_exact(2) {
                raw.push(i16::from_le_bytes([chunk[0], chunk[1]]));
            }
            if channels <= 1 {
                return Ok((sample_rate, raw));
            }
            let ch = channels as usize;
            let mono: Vec<i16> = raw
                .chunks_exact(ch)
                .map(|frame| {
                    let sum: i32 = frame.iter().map(|&s| s as i32).sum();
                    (sum / ch as i32) as i16
                })
                .collect();
            return Ok((sample_rate, mono));
        }

        offset = body_start + size + (size % 2);
    }

    bail!("WAV missing data chunk")
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_pcm16_round_trip() {
        let samples = vec![0i16, 1200, -1200, 16000, -16000];
        let wav = encode_wav_pcm16(16_000, &samples);
        let (rate, decoded) = decode_wav_pcm16(&wav).unwrap();
        assert_eq!(rate, 16_000);
        assert_eq!(decoded, samples);
    }
}
