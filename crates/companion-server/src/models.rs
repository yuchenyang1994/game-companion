use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub const MODEL_ID_SENSEVOICE: &str = "sense-voice-int8";
pub const MODEL_ID_MATCHA_ZH_EN: &str = "matcha-icefall-zh-en";

const SENSEVOICE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2";
const MATCHA_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/matcha-icefall-zh-en.tar.bz2";
const VOCOS_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/vocoder-models/vocos-16khz-univ.onnx";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalModelInfo {
    pub id: String,
    /// "stt" | "tts"
    pub kind: String,
    pub name: String,
    pub description: String,
    pub size_hint: String,
    /// "not_downloaded" | "downloading" | "extracting" | "ready" | "error"
    pub status: String,
    pub progress: f32,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub stage: Option<String>,
    pub error: Option<String>,
    pub local_runtime_enabled: bool,
}

#[derive(Debug, Clone)]
struct DownloadProgress {
    status: String,
    progress: f32,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    stage: Option<String>,
    error: Option<String>,
}

struct ModelCatalogEntry {
    id: &'static str,
    kind: &'static str,
    name: &'static str,
    description: &'static str,
    size_hint: &'static str,
}

const CATALOG: &[ModelCatalogEntry] = &[
    ModelCatalogEntry {
        id: MODEL_ID_SENSEVOICE,
        kind: "stt",
        name: "SenseVoice-Small (推荐)",
        description: "离线中/英/日/韩/粤语音识别 + 情绪标签，CPU 极速推理",
        size_hint: "~230 MB",
    },
    ModelCatalogEntry {
        id: MODEL_ID_MATCHA_ZH_EN,
        kind: "tts",
        name: "Matcha-TTS 中文语音 (推荐)",
        description: "离线极速自然语音合成（含 Vocos 声码器），支持 <10ms 打断",
        size_hint: "~125 MB",
    },
];

pub struct ModelManager {
    models_dir: PathBuf,
    tasks: Arc<Mutex<HashMap<String, DownloadProgress>>>,
}

impl ModelManager {
    pub fn new(models_dir: PathBuf) -> Self {
        Self {
            models_dir,
            tasks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn model_dir(&self, id: &str) -> Option<PathBuf> {
        CATALOG
            .iter()
            .find(|e| e.id == id)
            .map(|e| self.models_dir.join(e.id))
    }

    pub fn default_dir_for_kind(&self, kind: &str) -> PathBuf {
        match kind {
            "tts" => self.models_dir.join(MODEL_ID_MATCHA_ZH_EN),
            _ => self.models_dir.join(MODEL_ID_SENSEVOICE),
        }
    }

    pub fn is_model_ready(&self, id: &str) -> bool {
        let dir = self.models_dir.join(id);
        match id {
            MODEL_ID_SENSEVOICE => {
                dir.join("model.int8.onnx").is_file() && dir.join("tokens.txt").is_file()
            }
            MODEL_ID_MATCHA_ZH_EN => {
                dir.join("tokens.txt").is_file()
                    && dir.join("vocos-16khz-univ.onnx").is_file()
                    && has_matcha_acoustic(&dir)
            }
            _ => false,
        }
    }

    pub fn list_models(&self) -> Vec<LocalModelInfo> {
        let tasks = self.tasks.lock().unwrap();
        let runtime_enabled = cfg!(feature = "local-sherpa");

        CATALOG
            .iter()
            .map(|entry| {
                if let Some(prog) = tasks.get(entry.id) {
                    LocalModelInfo {
                        id: entry.id.to_string(),
                        kind: entry.kind.to_string(),
                        name: entry.name.to_string(),
                        description: entry.description.to_string(),
                        size_hint: entry.size_hint.to_string(),
                        status: prog.status.clone(),
                        progress: prog.progress,
                        downloaded_bytes: prog.downloaded_bytes,
                        total_bytes: prog.total_bytes,
                        stage: prog.stage.clone(),
                        error: prog.error.clone(),
                        local_runtime_enabled: runtime_enabled,
                    }
                } else if self.is_model_ready(entry.id) {
                    LocalModelInfo {
                        id: entry.id.to_string(),
                        kind: entry.kind.to_string(),
                        name: entry.name.to_string(),
                        description: entry.description.to_string(),
                        size_hint: entry.size_hint.to_string(),
                        status: "ready".to_string(),
                        progress: 100.0,
                        downloaded_bytes: 0,
                        total_bytes: None,
                        stage: None,
                        error: None,
                        local_runtime_enabled: runtime_enabled,
                    }
                } else {
                    LocalModelInfo {
                        id: entry.id.to_string(),
                        kind: entry.kind.to_string(),
                        name: entry.name.to_string(),
                        description: entry.description.to_string(),
                        size_hint: entry.size_hint.to_string(),
                        status: "not_downloaded".to_string(),
                        progress: 0.0,
                        downloaded_bytes: 0,
                        total_bytes: None,
                        stage: None,
                        error: None,
                        local_runtime_enabled: runtime_enabled,
                    }
                }
            })
            .collect()
    }

    pub fn start_download<F, Fut>(self: &Arc<Self>, id: &str, on_ready: F) -> Result<LocalModelInfo>
    where
        F: FnOnce(String, PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let entry = CATALOG
            .iter()
            .find(|e| e.id == id)
            .with_context(|| format!("unknown model id: {id}"))?;

        {
            let mut tasks = self.tasks.lock().unwrap();
            if let Some(existing) = tasks.get(id) {
                if existing.status == "downloading" || existing.status == "extracting" {
                    drop(tasks);
                    return self
                        .list_models()
                        .into_iter()
                        .find(|m| m.id == id)
                        .context("model missing");
                }
            }
            tasks.insert(
                id.to_string(),
                DownloadProgress {
                    status: "downloading".to_string(),
                    progress: 0.0,
                    downloaded_bytes: 0,
                    total_bytes: None,
                    stage: Some("连接下载源...".to_string()),
                    error: None,
                },
            );
        }

        let manager = Arc::clone(self);
        let model_id = entry.id.to_string();
        let kind = entry.kind.to_string();
        let target_dir = self.models_dir.join(entry.id);

        tokio::spawn(async move {
            let res = match model_id.as_str() {
                MODEL_ID_SENSEVOICE => manager.download_sensevoice(&target_dir).await,
                MODEL_ID_MATCHA_ZH_EN => manager.download_matcha(&target_dir).await,
                _ => Err(anyhow::anyhow!("unsupported model id: {model_id}")),
            };

            match res {
                Ok(()) => {
                    tracing::info!(model = %model_id, dir = %target_dir.display(), "local model downloaded and ready");
                    manager.tasks.lock().unwrap().remove(&model_id);
                    on_ready(kind, target_dir).await;
                }
                Err(err) => {
                    tracing::warn!(model = %model_id, error = %err, "local model download failed");
                    manager.tasks.lock().unwrap().insert(
                        model_id,
                        DownloadProgress {
                            status: "error".to_string(),
                            progress: 0.0,
                            downloaded_bytes: 0,
                            total_bytes: None,
                            stage: None,
                            error: Some(err.to_string()),
                        },
                    );
                }
            }
        });

        self.list_models()
            .into_iter()
            .find(|m| m.id == id)
            .context("model missing")
    }

    pub fn delete_model(&self, id: &str) -> Result<()> {
        let Some(target_dir) = self.model_dir(id) else {
            bail!("unknown model id: {id}");
        };
        {
            let tasks = self.tasks.lock().unwrap();
            if let Some(p) = tasks.get(id) {
                if p.status == "downloading" || p.status == "extracting" {
                    bail!("模型正在下载中，请稍后再删除");
                }
            }
        }
        self.tasks.lock().unwrap().remove(id);
        if target_dir.exists() {
            std::fs::remove_dir_all(&target_dir)
                .with_context(|| format!("failed to remove {}", target_dir.display()))?;
        }
        Ok(())
    }

    async fn download_sensevoice(&self, target_dir: &Path) -> Result<()> {
        tokio::fs::create_dir_all(&self.models_dir).await?;
        let archive_path = self.models_dir.join(".sense-voice-int8.tar.bz2.part");
        let staging_dir = self.models_dir.join(".sense-voice-int8.staging");

        self.download_file_with_progress(
            MODEL_ID_SENSEVOICE,
            SENSEVOICE_URL,
            &archive_path,
            "下载 SenseVoice 语音识别模型...",
            0.0,
            0.90,
        )
        .await?;

        self.set_stage(MODEL_ID_SENSEVOICE, "extracting", 92.0, "正在解压模型文件...");
        extract_tar_bz2_strip1(&archive_path, &staging_dir).await?;
        let _ = tokio::fs::remove_file(&archive_path).await;

        swap_dir(&staging_dir, target_dir).await?;
        if !self.is_model_ready(MODEL_ID_SENSEVOICE) {
            bail!("解压完成后缺少必要模型文件");
        }
        Ok(())
    }

    async fn download_matcha(&self, target_dir: &Path) -> Result<()> {
        tokio::fs::create_dir_all(&self.models_dir).await?;
        let archive_path = self.models_dir.join(".matcha-icefall-zh-en.tar.bz2.part");
        let staging_dir = self.models_dir.join(".matcha-icefall-zh-en.staging");

        self.download_file_with_progress(
            MODEL_ID_MATCHA_ZH_EN,
            MATCHA_URL,
            &archive_path,
            "下载 Matcha 声学模型 (1/2)...",
            0.0,
            0.55,
        )
        .await?;

        self.set_stage(MODEL_ID_MATCHA_ZH_EN, "extracting", 58.0, "正在解压声学模型...");
        extract_tar_bz2_strip1(&archive_path, &staging_dir).await?;
        let _ = tokio::fs::remove_file(&archive_path).await;

        let vocos_path = staging_dir.join("vocos-16khz-univ.onnx");
        self.download_file_with_progress(
            MODEL_ID_MATCHA_ZH_EN,
            VOCOS_URL,
            &vocos_path,
            "下载 Vocos 声码器 (2/2)...",
            0.60,
            0.98,
        )
        .await?;

        swap_dir(&staging_dir, target_dir).await?;
        if !self.is_model_ready(MODEL_ID_MATCHA_ZH_EN) {
            bail!("下载完成后缺少必要 TTS 模型文件");
        }
        Ok(())
    }

    async fn download_file_with_progress(
        &self,
        model_id: &str,
        url: &str,
        dest: &Path,
        stage_label: &str,
        progress_start: f32,
        progress_end: f32,
    ) -> Result<()> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()?;
        let mut resp = client
            .get(url)
            .send()
            .await
            .with_context(|| format!("连接下载源失败: {url}"))?;
        if !resp.status().is_success() {
            bail!("下载返回 HTTP {}", resp.status());
        }

        let total = resp.content_length();
        let mut file = tokio::fs::File::create(dest)
            .await
            .with_context(|| format!("创建临时文件失败: {}", dest.display()))?;

        let mut downloaded: u64 = 0;
        let span = (progress_end - progress_start).max(0.01);

        while let Some(chunk) = resp.chunk().await.context("下载流中断")? {
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;

            let pct = match total {
                Some(t) if t > 0 => {
                    (progress_start + span * (downloaded as f32 / t as f32).clamp(0.0, 1.0)) * 100.0
                }
                _ => progress_start * 100.0,
            };

            if let Ok(mut tasks) = self.tasks.lock() {
                if let Some(st) = tasks.get_mut(model_id) {
                    st.status = "downloading".to_string();
                    st.progress = (pct * 10.0).round() / 10.0;
                    st.downloaded_bytes = downloaded;
                    st.total_bytes = total;
                    st.stage = Some(stage_label.to_string());
                    st.error = None;
                }
            }
        }
        file.flush().await?;
        Ok(())
    }

    fn set_stage(&self, model_id: &str, status: &str, progress: f32, stage: &str) {
        if let Ok(mut tasks) = self.tasks.lock() {
            if let Some(st) = tasks.get_mut(model_id) {
                st.status = status.to_string();
                st.progress = progress;
                st.stage = Some(stage.to_string());
            }
        }
    }
}

fn has_matcha_acoustic(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        name.contains("model-steps") && name.ends_with(".onnx") && e.path().is_file()
    })
}

async fn extract_tar_bz2_strip1(archive: &Path, dest_dir: &Path) -> Result<()> {
    if dest_dir.exists() {
        tokio::fs::remove_dir_all(dest_dir).await?;
    }
    tokio::fs::create_dir_all(dest_dir).await?;

    let output = Command::new("tar")
        .arg("-xjf")
        .arg(archive)
        .arg("--strip-components=1")
        .arg("-C")
        .arg(dest_dir)
        .output()
        .await
        .context("无法调用系统 tar 解压模型包")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("解压失败: {}", stderr.trim());
    }
    Ok(())
}

async fn swap_dir(staging: &Path, target: &Path) -> Result<()> {
    if target.exists() {
        tokio::fs::remove_dir_all(target).await?;
    }
    tokio::fs::rename(staging, target)
        .await
        .with_context(|| format!("移动模型目录失败: {}", target.display()))?;
    Ok(())
}
