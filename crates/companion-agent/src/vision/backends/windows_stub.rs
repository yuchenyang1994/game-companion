use anyhow::{Result, bail};
use async_trait::async_trait;

use crate::vision::backends::{FrameSource, RawRgbFrame};

/// Windows 抓屏后端占位（未来直接接入 Windows Graphics Capture / DXGI，实现 FrameSource 即可）
pub struct WindowsCaptureStub;

impl WindowsCaptureStub {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl FrameSource for WindowsCaptureStub {
    fn backend_name(&self) -> &'static str {
        "windows_wgc_stub"
    }

    async fn next_frame(&mut self) -> Result<Option<RawRgbFrame>> {
        bail!("Windows Graphics Capture (WGC) backend not yet implemented")
    }
}
