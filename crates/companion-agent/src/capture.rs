use std::collections::VecDeque;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub jpeg_bytes: Vec<u8>,
    pub captured_at: DateTime<Utc>,
}

/// 跨桌面(Wayland Portal + PipeWire) 与 Steam Deck(Gamescope PipeWire) 的统一抓屏抽象
#[async_trait]
pub trait FrameSource: Send + Sync {
    async fn next_frame(&mut self) -> Result<Option<CapturedFrame>>;
}

/// 本地环形帧缓冲（默认保留最近 10 秒低清帧）
pub struct FrameRingBuffer {
    capacity: usize,
    frames: VecDeque<CapturedFrame>,
}

impl FrameRingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            frames: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    pub fn push(&mut self, frame: CapturedFrame) {
        if self.frames.len() >= self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn latest(&self) -> Option<&CapturedFrame> {
        self.frames.back()
    }
}

/// 脚手架阶段的空实现，后续替换为 PipeWire FrameSource
pub struct StubFrameSource;

#[async_trait]
impl FrameSource for StubFrameSource {
    async fn next_frame(&mut self) -> Result<Option<CapturedFrame>> {
        Ok(None)
    }
}
