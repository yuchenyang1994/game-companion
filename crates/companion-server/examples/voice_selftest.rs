use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use companion_protocol::{SttConfig, TtsConfig};
use companion_server::providers::audio_codec::{decode_wav_pcm16, encode_wav_pcm16, expand_tilde};
use companion_server::providers::stt::build_stt_provider;
use companion_server::providers::tts::build_tts_provider;

#[tokio::main]
async fn main() -> Result<()> {
    let stt_cfg = SttConfig::default();
    let tts_cfg = TtsConfig::default();

    println!("=== 1. Loading Local STT (SenseVoice-Small int8) ===");
    let t0 = Instant::now();
    let stt = build_stt_provider(&stt_cfg);
    println!("STT provider = {} (loaded in {:.2}s)", stt.name(), t0.elapsed().as_secs_f32());
    anyhow::ensure!(
        stt.name() == "local_sherpa_sensevoice",
        "expected local_sherpa_sensevoice, got {} (build with --features local-sherpa)",
        stt.name()
    );

    let stt_dir = expand_tilde(stt_cfg.model_dir.as_deref().unwrap_or_default());
    for sample_name in ["zh.wav", "en.wav"] {
        let wav_path = stt_dir.join("test_wavs").join(sample_name);
        if wav_path.is_file() {
            let bytes = std::fs::read(&wav_path)
                .with_context(|| format!("failed to read {}", wav_path.display()))?;
            let (sr, pcm) = decode_wav_pcm16(&bytes)?;
            let audio_secs = pcm.len() as f32 / sr as f32;
            let start = Instant::now();
            let res = stt.transcribe(sr, &pcm).await?;
            let elapsed = start.elapsed().as_secs_f32();
            println!(
                "  [{sample_name}] sr={sr}Hz dur={audio_secs:.2}s -> {:.3}s (RTF={:.3}) | emotion={:?} | text=\"{}\"",
                elapsed,
                elapsed / audio_secs.max(0.01),
                res.emotion,
                res.text
            );
        }
    }

    println!("\n=== 2. Loading Local TTS (Matcha-TTS zh-en + Vocos 16kHz) ===");
    let t1 = Instant::now();
    let tts = build_tts_provider(&tts_cfg);
    println!("TTS provider = {} (loaded in {:.2}s)", tts.name(), t1.elapsed().as_secs_f32());
    anyhow::ensure!(
        tts.name() == "local_sherpa_tts",
        "expected local_sherpa_tts, got {} (build with --features local-sherpa)",
        tts.name()
    );

    let prompt = "漂亮！刚才这波躲得好极限，Boss血量只剩20%了，小心二阶段大招！";
    let start = Instant::now();
    let audio = tts.synthesize(prompt).await?;
    let elapsed = start.elapsed().as_secs_f32();
    let dur_secs = audio.pcm16.len() as f32 / audio.sample_rate as f32;
    println!(
        "  Synthesized: sr={}Hz samples={} dur={:.2}s in {:.3}s (RTF={:.3})",
        audio.sample_rate,
        audio.pcm16.len(),
        dur_secs,
        elapsed,
        elapsed / dur_secs.max(0.01)
    );
    anyhow::ensure!(!audio.pcm16.is_empty(), "TTS produced empty audio");

    let out_wav = PathBuf::from("/tmp/game-companion-tts-selftest.wav");
    std::fs::write(&out_wav, encode_wav_pcm16(audio.sample_rate, &audio.pcm16))?;
    println!("  Saved WAV to {}", out_wav.display());

    println!("\n=== 3. Round-trip Verification (Matcha TTS -> SenseVoice STT) ===");
    let rt_start = Instant::now();
    let rt = stt.transcribe(audio.sample_rate, &audio.pcm16).await?;
    println!(
        "  Original:   \"{prompt}\"\n  Recognized: \"{}\" (emotion={:?}, {:.3}s)",
        rt.text,
        rt.emotion,
        rt_start.elapsed().as_secs_f32()
    );

    Ok(())
}
