use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use companion_protocol::TtsConfig;
use serde_json::json;

use crate::providers::audio_codec::decode_wav_pcm16;

#[derive(Debug, Clone)]
pub struct TtsAudio {
    pub sample_rate: u32,
    pub pcm16: Vec<i16>,
}

/// 语音合成抽象（默认本地 sherpa-onnx Matcha-TTS zh-en / Kokoro / VITS，可随时热切云端 OpenAI 兼容 TTS）
#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn synthesize(&self, text: &str) -> Result<TtsAudio>;
}

pub fn build_tts_provider(cfg: &TtsConfig) -> Arc<dyn TtsProvider> {
    match cfg.kind.trim().to_ascii_lowercase().as_str() {
        "disabled" => Arc::new(StubTtsProvider::new("disabled")),
        "cloud_openai_compat" | "cloud" | "openai" => {
            match CloudOpenAiTtsProvider::from_config(cfg) {
                Ok(p) => {
                    tracing::info!(endpoint = %p.endpoint, "initialized CloudOpenAiTtsProvider");
                    Arc::new(p)
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to init cloud TTS; falling back to stub");
                    Arc::new(StubTtsProvider::new("cloud_unconfigured"))
                }
            }
        }
        "local_sherpa" | "local" | "" => {
            #[cfg(feature = "local-sherpa")]
            {
                match local_sherpa::LocalSherpaTtsProvider::from_config(cfg) {
                    Ok(p) => {
                        tracing::info!("initialized local sherpa-onnx TTS");
                        return Arc::new(p);
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "local sherpa-onnx TTS model unavailable; falling back to stub"
                        );
                    }
                }
            }
            #[cfg(not(feature = "local-sherpa"))]
            {
                tracing::info!(
                    model_dir = ?cfg.model_dir,
                    "binary built without 'local-sherpa' feature; TTS using stub (rebuild with --features local-sherpa or switch to cloud_openai_compat)"
                );
            }
            Arc::new(StubTtsProvider::new("local_sherpa_pending_model"))
        }
        other => {
            tracing::warn!(kind = other, "unknown TTS provider kind; falling back to stub");
            Arc::new(StubTtsProvider::new("unknown"))
        }
    }
}

pub struct StubTtsProvider {
    label: &'static str,
}

impl Default for StubTtsProvider {
    fn default() -> Self {
        Self { label: "stub_tts" }
    }
}

impl StubTtsProvider {
    pub fn new(label: &'static str) -> Self {
        Self { label }
    }
}

#[async_trait]
impl TtsProvider for StubTtsProvider {
    fn name(&self) -> &'static str {
        self.label
    }

    async fn synthesize(&self, _text: &str) -> Result<TtsAudio> {
        Ok(TtsAudio {
            sample_rate: 16_000,
            pcm16: Vec::new(),
        })
    }
}

/// 兼容所有 OpenAI `/v1/audio/speech` 协议的云端/自建 TTS（支持返回 wav 或裸 pcm）
pub struct CloudOpenAiTtsProvider {
    client: reqwest::Client,
    endpoint: String,
    model: String,
    voice: String,
    speed: f32,
    api_key: Option<String>,
}

impl CloudOpenAiTtsProvider {
    pub fn from_config(cfg: &TtsConfig) -> Result<Self> {
        let base = cfg
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("cloud TTS requires endpoint URL")?;
        let endpoint = if base.ends_with("/audio/speech") {
            base.to_string()
        } else {
            format!("{}/audio/speech", base.trim_end_matches('/'))
        };
        let voice = cfg
            .voice
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("alloy")
            .to_string();
        let model = cfg
            .cloud_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                cfg.model_dir
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.starts_with('~') && !s.starts_with('/'))
            })
            .unwrap_or("tts-1")
            .to_string();

        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref());
        let speed = if cfg.speed.is_finite() && cfg.speed > 0.0 {
            cfg.speed.clamp(0.6, 2.0)
        } else {
            1.25
        };

        Ok(Self {
            client: reqwest::Client::new(),
            endpoint,
            model,
            voice,
            speed,
            api_key,
        })
    }
}

#[async_trait]
impl TtsProvider for CloudOpenAiTtsProvider {
    fn name(&self) -> &'static str {
        "cloud_openai_compat"
    }

    async fn synthesize(&self, text: &str) -> Result<TtsAudio> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(TtsAudio {
                sample_rate: 24_000,
                pcm16: Vec::new(),
            });
        }

        let mut req = self.client.post(&self.endpoint).json(&json!({
            "model": self.model,
            "voice": self.voice,
            "input": trimmed,
            "speed": self.speed,
            "response_format": "wav"
        }));
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }

        let resp = req.send().await.context("cloud TTS HTTP request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("cloud TTS HTTP {status}: {body}");
        }

        let bytes = resp.bytes().await?;
        let (sample_rate, pcm16) = decode_wav_pcm16(&bytes)?;
        Ok(TtsAudio { sample_rate, pcm16 })
    }
}

fn resolve_secret(stored: Option<&str>, env_name: Option<&str>) -> Option<String> {
    if let Some(k) = stored.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(k.to_string());
    }
    if let Some(name) = env_name.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(val) = std::env::var(name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(feature = "local-sherpa")]
mod local_sherpa {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use anyhow::{Context, Result, bail};
    use async_trait::async_trait;
    use companion_protocol::TtsConfig;
    use sherpa_onnx::{
        GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig,
        OfflineTtsMatchaModelConfig, OfflineTtsModelConfig, OfflineTtsVitsModelConfig,
    };

    use crate::providers::audio_codec::{expand_tilde, f32_to_pcm16};
    use crate::providers::tts::{TtsAudio, TtsProvider};

    pub struct LocalSherpaTtsProvider {
        tts: Mutex<OfflineTts>,
        speaker_id: i32,
        speed: f32,
    }

    // SAFETY: access to OfflineTts is serialized behind Mutex
    unsafe impl Send for LocalSherpaTtsProvider {}
    unsafe impl Sync for LocalSherpaTtsProvider {}

    impl LocalSherpaTtsProvider {
        pub fn from_config(cfg: &TtsConfig) -> Result<Self> {
            let raw_dir = cfg
                .model_dir
                .as_deref()
                .context("local_sherpa TTS requires model_dir")?;
            let dir = expand_tilde(raw_dir);
            if !dir.is_dir() {
                bail!("TTS model_dir does not exist: {}", dir.display());
            }

            let tokens = dir.join("tokens.txt");
            if !tokens.is_file() {
                bail!("missing tokens.txt in {}", dir.display());
            }
            let lexicon = dir.join("lexicon.txt");
            let dict_dir = dir.join("dict");

            let mut model_cfg = OfflineTtsModelConfig {
                num_threads: cfg.num_threads.clamp(1, 8) as i32,
                provider: Some("cpu".to_string()),
                ..OfflineTtsModelConfig::default()
            };

            let voices_bin = dir.join("voices.bin");
            if voices_bin.is_file() {
                // Kokoro 模型布局
                let model = find_first_onnx(&dir, &["model.int8.onnx", "model.onnx"])?;
                model_cfg.kokoro = OfflineTtsKokoroModelConfig {
                    model: Some(path_str(&model)),
                    voices: Some(path_str(&voices_bin)),
                    tokens: Some(path_str(&tokens)),
                    dict_dir: dict_dir.is_dir().then(|| path_str(&dict_dir)),
                    lexicon: lexicon.is_file().then(|| path_str(&lexicon)),
                    ..OfflineTtsKokoroModelConfig::default()
                };
            } else if let Some(vocoder) = find_matching_file(&dir, "vocos", ".onnx") {
                // Matcha-TTS (如 matcha-icefall-zh-en) 布局（sherpa-onnx v2 已弃用 data_dir）
                let acoustic = find_matching_file(&dir, "model-steps", ".onnx")
                    .or_else(|| find_matching_file(&dir, "acoustic", ".onnx"))
                    .context("missing matcha acoustic onnx file")?;
                model_cfg.matcha = OfflineTtsMatchaModelConfig {
                    acoustic_model: Some(path_str(&acoustic)),
                    vocoder: Some(path_str(&vocoder)),
                    lexicon: lexicon.is_file().then(|| path_str(&lexicon)),
                    tokens: Some(path_str(&tokens)),
                    dict_dir: dict_dir.is_dir().then(|| path_str(&dict_dir)),
                    ..OfflineTtsMatchaModelConfig::default()
                };
            } else {
                // VITS / Piper / Melo 通用布局
                let model = find_first_onnx(&dir, &["model.int8.onnx", "model.onnx"])?;
                model_cfg.vits = OfflineTtsVitsModelConfig {
                    model: Some(path_str(&model)),
                    lexicon: lexicon.is_file().then(|| path_str(&lexicon)),
                    tokens: Some(path_str(&tokens)),
                    dict_dir: dict_dir.is_dir().then(|| path_str(&dict_dir)),
                    ..OfflineTtsVitsModelConfig::default()
                };
            }

            let rule_fsts = collect_rule_fsts(&dir);
            let tts_cfg = OfflineTtsConfig {
                model: model_cfg,
                rule_fsts,
                ..OfflineTtsConfig::default()
            };
            let tts = OfflineTts::create(&tts_cfg)
                .context("sherpa-onnx OfflineTts::create failed")?;
            let speaker_id = cfg
                .voice
                .as_deref()
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            let speed = if cfg.speed.is_finite() && cfg.speed > 0.0 {
                cfg.speed.clamp(0.6, 2.0)
            } else {
                1.25
            };

            Ok(Self {
                tts: Mutex::new(tts),
                speaker_id,
                speed,
            })
        }
    }

    #[async_trait]
    impl TtsProvider for LocalSherpaTtsProvider {
        fn name(&self) -> &'static str {
            "local_sherpa_tts"
        }

        async fn synthesize(&self, text: &str) -> Result<TtsAudio> {
            let normalized = normalize_tts_text(text);
            let trimmed = normalized.trim();
            if trimmed.is_empty() {
                return Ok(TtsAudio {
                    sample_rate: 16_000,
                    pcm16: Vec::new(),
                });
            }
            let gen_cfg = GenerationConfig {
                sid: self.speaker_id,
                speed: self.speed,
                ..GenerationConfig::default()
            };
            let guard = self.tts.lock().unwrap();
            let audio = guard
                .generate_with_config(trimmed, &gen_cfg, None::<fn(&[f32], f32) -> bool>)
                .context("sherpa-onnx TTS generation returned None")?;
            Ok(TtsAudio {
                sample_rate: audio.sample_rate().max(8_000) as u32,
                pcm16: f32_to_pcm16(audio.samples()),
            })
        }
    }

    fn path_str(p: &Path) -> String {
        p.to_string_lossy().to_string()
    }

    fn find_first_onnx(dir: &Path, preferred: &[&str]) -> Result<PathBuf> {
        for name in preferred {
            let p = dir.join(name);
            if p.is_file() {
                return Ok(p);
            }
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("onnx") {
                    return Ok(p);
                }
            }
        }
        bail!("no .onnx model file found in {}", dir.display())
    }

    fn find_matching_file(dir: &Path, contains: &str, suffix: &str) -> Option<PathBuf> {
        let entries = std::fs::read_dir(dir).ok()?;
        for e in entries.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.contains(contains) && name.ends_with(suffix) && p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn collect_rule_fsts(dir: &Path) -> Option<String> {
        let mut fsts = Vec::new();
        for name in ["phone-zh.fst", "date-zh.fst", "number-zh.fst", "new_heteronym.fst"] {
            let p = dir.join(name);
            if p.is_file() {
                fsts.push(path_str(&p));
            }
        }
        if fsts.is_empty() {
            None
        } else {
            Some(fsts.join(","))
        }
    }

    /// 预处理口语文本：去除 Markdown 符号、将 "20%" 转为 "百分之20"，避免 sherpa-onnx 词典 OOV 跳过
    fn normalize_tts_text(input: &str) -> String {
        let chars: Vec<char> = input.chars().collect();
        let mut out = String::with_capacity(input.len() + 16);
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            if matches!(ch, '*' | '#' | '`' | '~' | '_') {
                i += 1;
                continue;
            }
            if ch.is_ascii_digit() {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                if i < chars.len() && (chars[i] == '%' || chars[i] == '％') {
                    out.push_str("百分之");
                    for &d in &chars[start..i] {
                        out.push(d);
                    }
                    i += 1;
                    continue;
                }
                for &d in &chars[start..i] {
                    out.push(d);
                }
                continue;
            }
            out.push(ch);
            i += 1;
        }
        out
    }
}
