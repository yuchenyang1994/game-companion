use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::Utc;

use crate::vision::backends::{FrameSource, RawRgbFrame};

/// 跨平台离线截图回放源（方便无游戏时反复调试视觉信号、FSM 阈值与 VLM 读图）
pub struct FolderReplaySource {
    files: Vec<PathBuf>,
    cursor: usize,
    interval: Duration,
}

impl FolderReplaySource {
    pub fn open(dir: impl AsRef<Path>, fps: u32) -> Result<Self> {
        let dir = dir.as_ref();
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("failed to read replay_dir {}", dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
            })
            .collect();
        files.sort();
        if files.is_empty() {
            bail!("no .png/.jpg/.jpeg files found in {}", dir.display());
        }
        let interval = Duration::from_millis((1000 / fps.max(1)) as u64);
        Ok(Self {
            files,
            cursor: 0,
            interval,
        })
    }
}

#[async_trait]
impl FrameSource for FolderReplaySource {
    fn backend_name(&self) -> &'static str {
        "folder_replay"
    }

    async fn next_frame(&mut self) -> Result<Option<RawRgbFrame>> {
        tokio::time::sleep(self.interval).await;
        let path = &self.files[self.cursor];
        self.cursor = (self.cursor + 1) % self.files.len();

        let img = image::open(path)
            .with_context(|| format!("failed to decode replay image {}", path.display()))?
            .to_rgb8();
        let (width, height) = img.dimensions();
        Ok(Some(RawRgbFrame {
            width,
            height,
            rgb24: img.into_raw(),
            captured_at: Utc::now(),
        }))
    }
}
