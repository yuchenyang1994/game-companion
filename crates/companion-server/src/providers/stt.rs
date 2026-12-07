use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use companion_protocol::SttConfig;
use serde::Deserialize;

use crate::providers::audio_codec::encode_wav_pcm16;

#[derive(Debug, Clone)]
pub struct SttResult {
    pub text: String,
    pub emotion: Option<String>,
}

/// 语音转文字抽象（默认本地 sherpa-onnx SenseVoice-Small，可随时热切云端 OpenAI 兼容 ASR）
#[async_trait]
pub trait SttProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn transcribe(&self, sample_rate: u32, pcm16: &[i16]) -> Result<SttResult>;
}

pub fn build_stt_provider(cfg: &SttConfig) -> Arc<dyn SttProvider> {
    match cfg.kind.trim().to_ascii_lowercase().as_str() {
        "disabled" => Arc::new(StubSttProvider::new("disabled")),
        "cloud_openai_compat" | "cloud" | "openai" => {
            match CloudOpenAiSttProvider::from_config(cfg) {
                Ok(p) => {
                    tracing::info!(endpoint = %p.endpoint, "initialized CloudOpenAiSttProvider");
                    Arc::new(p)
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to init cloud STT; falling back to stub");
                    Arc::new(StubSttProvider::new("cloud_unconfigured"))
                }
            }
        }
        "local_sherpa" | "local" | "" => {
            #[cfg(feature = "local-sherpa")]
            {
                match local_sherpa::LocalSherpaSttProvider::from_config(cfg) {
                    Ok(p) => {
                        tracing::info!("initialized local sherpa-onnx SenseVoice STT");
                        return Arc::new(p);
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "local sherpa-onnx STT model unavailable; falling back to stub"
                        );
                    }
                }
            }
            #[cfg(not(feature = "local-sherpa"))]
            {
                tracing::info!(
                    model_dir = ?cfg.model_dir,
                    "binary built without 'local-sherpa' feature; STT using stub (rebuild with --features local-sherpa or switch to cloud_openai_compat)"
                );
            }
            Arc::new(StubSttProvider::new("local_sherpa_pending_model"))
        }
        other => {
            tracing::warn!(kind = other, "unknown STT provider kind; falling back to stub");
            Arc::new(StubSttProvider::new("unknown"))
        }
    }
}

pub struct StubSttProvider {
    label: &'static str,
}

impl Default for StubSttProvider {
    fn default() -> Self {
        Self { label: "stub_stt" }
    }
}

impl StubSttProvider {
    pub fn new(label: &'static str) -> Self {
        Self { label }
    }
}

#[async_trait]
impl SttProvider for StubSttProvider {
    fn name(&self) -> &'static str {
        self.label
    }

    async fn transcribe(&self, _sample_rate: u32, _pcm16: &[i16]) -> Result<SttResult> {
        Ok(SttResult {
            text: String::new(),
            emotion: None,
        })
    }
}

/// 兼容所有 OpenAI `/v1/audio/transcriptions` 协议的云端一句话 STT（Groq Whisper / 硅基流动 SenseVoice / OpenAI）
pub struct CloudOpenAiSttProvider {
    client: reqwest::Client,
    endpoint: String,
    model: String,
    api_key: String,
}

#[derive(Deserialize)]
struct OpenAiTranscriptionResp {
    text: String,
}

impl CloudOpenAiSttProvider {
    pub fn from_config(cfg: &SttConfig) -> Result<Self> {
        let base = cfg
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.siliconflow.cn/v1");
        let endpoint = if base.ends_with("/audio/transcriptions") {
            base.to_string()
        } else {
            format!("{}/audio/transcriptions", base.trim_end_matches('/'))
        };
        let api_key = resolve_secret(cfg.api_key.as_deref(), cfg.api_key_env.as_deref())
            .context("cloud STT requires api_key or api_key_env")?;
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
            .unwrap_or("FunAudioLLM/SenseVoiceSmall")
            .to_string();

        Ok(Self {
            client: reqwest::Client::new(),
            endpoint,
            model,
            api_key,
        })
    }
}

#[async_trait]
impl SttProvider for CloudOpenAiSttProvider {
    fn name(&self) -> &'static str {
        "cloud_openai_compat"
    }

    async fn transcribe(&self, sample_rate: u32, pcm16: &[i16]) -> Result<SttResult> {
        if pcm16.is_empty() {
            return Ok(SttResult {
                text: String::new(),
                emotion: None,
            });
        }
        let wav_bytes = encode_wav_pcm16(sample_rate, pcm16);
        let file_part = reqwest::multipart::Part::bytes(wav_bytes)
            .file_name("speech.wav")
            .mime_str("audio/wav")?;
        let form = reqwest::multipart::Form::new()
            .text("model", self.model.clone())
            .part("file", file_part);

        let resp = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .multipart(form)
            .send()
            .await
            .context("cloud STT HTTP request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("cloud STT HTTP {status}: {body}");
        }

        let parsed: OpenAiTranscriptionResp = resp.json().await?;
        let (clean, emotion) = parse_sensevoice_tags(&parsed.text);
        Ok(SttResult {
            text: clean,
            emotion,
        })
    }
}

/// 剥离 SenseVoice 输出中的 <|HAPPY|> / <|ANGRY|> / <|Sigh|> 等标签并提取情绪；
/// 若包含 <|NOSPEECH|> 或仅剩纯标点（如 "!" / "."），则过滤为空串防幻觉。
pub fn parse_sensevoice_tags(raw: &str) -> (String, Option<String>) {
    if raw.contains("<|NOSPEECH|>") {
        return (String::new(), None);
    }

    let mut emotion = None;
    for tag in ["HAPPY", "ANGRY", "SAD", "FEARFUL", "SURPRISED", "Sigh", "Laughter"] {
        let needle = format!("<|{tag}|>");
        if raw.contains(&needle) {
            emotion = Some(tag.to_ascii_lowercase());
            break;
        }
    }

    let mut clean = String::with_capacity(raw.len());
    let mut in_tag = false;
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '<' && chars[i + 1] == '|' {
            in_tag = true;
            i += 2;
            continue;
        }
        if in_tag && i + 1 < chars.len() && chars[i] == '|' && chars[i + 1] == '>' {
            in_tag = false;
            i += 2;
            continue;
        }
        if !in_tag {
            clean.push(chars[i]);
        }
        i += 1;
    }

    let trimmed = clean.trim();
    let has_content = trimmed.chars().any(|c| c.is_alphanumeric());
    if !has_content {
        return (String::new(), None);
    }

    (trimmed.to_string(), emotion)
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
    use std::sync::Mutex;

    use anyhow::{Context, Result, bail};
    use async_trait::async_trait;
    use companion_protocol::SttConfig;
    use sherpa_onnx::{OfflineModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};

    use crate::providers::audio_codec::{expand_tilde, pcm16_to_f32};
    use crate::providers::stt::{SttProvider, SttResult, parse_sensevoice_tags};

    pub struct LocalSherpaSttProvider {
        recognizer: Mutex<OfflineRecognizer>,
    }

    // SAFETY: access to OfflineRecognizer is serialized behind Mutex
    unsafe impl Send for LocalSherpaSttProvider {}
    unsafe impl Sync for LocalSherpaSttProvider {}

    impl LocalSherpaSttProvider {
        pub fn from_config(cfg: &SttConfig) -> Result<Self> {
            let raw_dir = cfg
                .model_dir
                .as_deref()
                .context("local_sherpa STT requires model_dir")?;
            let dir = expand_tilde(raw_dir);
            if !dir.is_dir() {
                bail!("STT model_dir does not exist: {}", dir.display());
            }

            let model_path = ["model.int8.onnx", "model.onnx"]
                .iter()
                .map(|name| dir.join(name))
                .find(|p| p.is_file())
                .with_context(|| format!("missing model.int8.onnx or model.onnx in {}", dir.display()))?;
            let tokens_path = dir.join("tokens.txt");
            if !tokens_path.is_file() {
                bail!("missing tokens.txt in {}", dir.display());
            }

            let mut rec_cfg = OfflineRecognizerConfig::default();
            rec_cfg.model_config = OfflineModelConfig {
                sense_voice: OfflineSenseVoiceModelConfig {
                    model: Some(model_path.to_string_lossy().to_string()),
                    language: Some("auto".to_string()),
                    use_itn: true,
                },
                tokens: Some(tokens_path.to_string_lossy().to_string()),
                num_threads: cfg.num_threads.clamp(1, 8) as i32,
                provider: Some("cpu".to_string()),
                ..OfflineModelConfig::default()
            };

            let recognizer = OfflineRecognizer::create(&rec_cfg)
                .context("sherpa-onnx OfflineRecognizer::create failed")?;
            Ok(Self {
                recognizer: Mutex::new(recognizer),
            })
        }
    }

    #[async_trait]
    impl SttProvider for LocalSherpaSttProvider {
        fn name(&self) -> &'static str {
            "local_sherpa_sensevoice"
        }

        async fn transcribe(&self, sample_rate: u32, pcm16: &[i16]) -> Result<SttResult> {
            if pcm16.is_empty() {
                return Ok(SttResult {
                    text: String::new(),
                    emotion: None,
                });
            }
            let samples = pcm16_to_f32(pcm16);
            let guard = self.recognizer.lock().unwrap();
            let stream = guard.create_stream();
            stream.accept_waveform(sample_rate as i32, &samples);
            guard.decode(&stream);
            let raw_text = stream.get_result().map(|r| r.text).unwrap_or_default();
            let (text, emotion) = parse_sensevoice_tags(&raw_text);
            tracing::info!(
                samples = pcm16.len(),
                %raw_text,
                %text,
                ?emotion,
                "SenseVoice STT decoded audio"
            );
            Ok(SttResult { text, emotion })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensevoice_tag_parser_extracts_emotion_and_cleans_text() {
        let (text, emotion) = parse_sensevoice_tags("<|zh|><|ANGRY|><|Speech|>这什么离谱判定啊！");
        assert_eq!(text, "这什么离谱判定啊！");
        assert_eq!(emotion.as_deref(), Some("angry"));
    }
}
