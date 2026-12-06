use std::collections::VecDeque;

use anyhow::{Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use companion_protocol::CropRegion;
use fast_image_resize::images::Image;
use fast_image_resize::{PixelType, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

use crate::vision::backends::RawRgbFrame;

#[derive(Debug, Clone)]
pub struct BufferedJpegFrame {
    pub width: u32,
    pub height: u32,
    pub jpeg_b64: String,
    pub motion_score: f32,
    pub captured_at: DateTime<Utc>,
}

/// 本地环形帧缓冲：
/// - 保留最近 N 秒的 720p 压缩 JPEG（总内存 <600KB），支持按触发场景精准抽 1-3 帧；
/// - 保留最新 1 帧原始 RGB24 用于毫秒级响应 1080p 高清/区域裁剪请求。
pub struct VisionRingBuffer {
    max_frames: usize,
    frames: VecDeque<BufferedJpegFrame>,
    latest_raw: Option<RawRgbFrame>,
}

impl VisionRingBuffer {
    pub fn new(max_frames: usize) -> Self {
        let cap = max_frames.max(4);
        Self {
            max_frames: cap,
            frames: VecDeque::with_capacity(cap),
            latest_raw: None,
        }
    }

    pub fn update_latest_raw(&mut self, frame: RawRgbFrame) {
        self.latest_raw = Some(frame);
    }

    pub fn push_encoded(&mut self, entry: BufferedJpegFrame) {
        if self.frames.len() >= self.max_frames {
            self.frames.pop_front();
        }
        self.frames.push_back(entry);
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// 按触发场景动态选帧（最多 1-3 帧，平衡动态理解与 Token 成本）
    pub fn sample_for_trigger(&self, max_count: usize) -> Vec<String> {
        let total = self.frames.len();
        if total == 0 || max_count == 0 {
            return Vec::new();
        }
        if max_count == 1 || total == 1 {
            return vec![self.frames.back().unwrap().jpeg_b64.clone()];
        }
        if max_count == 2 || total == 2 {
            let first = &self.frames[0];
            let last = self.frames.back().unwrap();
            return vec![first.jpeg_b64.clone(), last.jpeg_b64.clone()];
        }

        // 3 帧模式：[较早上下文帧, 期间动作峰值帧, 最新结果帧]
        let latest_idx = total - 1;
        let early_idx = total.saturating_sub(6).min(latest_idx.saturating_sub(2));
        let peak_idx = ((early_idx + 1)..latest_idx)
            .max_by(|&a, &b| {
                self.frames[a]
                    .motion_score
                    .total_cmp(&self.frames[b].motion_score)
            })
            .unwrap_or(latest_idx.saturating_sub(1));

        let mut indices = vec![early_idx, peak_idx, latest_idx];
        indices.dedup();
        indices
            .into_iter()
            .map(|i| self.frames[i].jpeg_b64.clone())
            .collect()
    }

    /// 响应 Server 的按需高清 / 局部裁剪请求
    pub fn encode_latest_region(
        &self,
        region: &CropRegion,
        max_width: u32,
        jpeg_quality: u8,
    ) -> Result<(String, u32, u32)> {
        let raw = self
            .latest_raw
            .as_ref()
            .context("no captured frame available yet")?;
        encode_rgb_region_jpeg_b64(raw, region, max_width, jpeg_quality)
    }
}

/// 裁剪 + 高速 SIMD 等比缩放 + JPEG Base64 编码
pub fn encode_rgb_region_jpeg_b64(
    frame: &RawRgbFrame,
    region: &CropRegion,
    max_width: u32,
    jpeg_quality: u8,
) -> Result<(String, u32, u32)> {
    let (cx, cy, cw, ch) = resolve_crop_rect(frame.width, frame.height, region);
    let mut cropped = crop_rgb24(&frame.rgb24, frame.width, cx, cy, cw, ch);

    let (dst_w, dst_h, final_rgb) = if max_width > 0 && cw > max_width {
        let target_w = max_width;
        let target_h = ((ch as u64 * target_w as u64) / cw as u64).max(1) as u32;
        let resized = resize_rgb24(&mut cropped, cw, ch, target_w, target_h)?;
        (target_w, target_h, resized)
    } else {
        (cw, ch, cropped)
    };

    let mut jpeg_buf = Vec::with_capacity((dst_w * dst_h / 6) as usize);
    let encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, jpeg_quality.clamp(40, 95));
    encoder
        .write_image(&final_rgb, dst_w, dst_h, ExtendedColorType::Rgb8)
        .context("jpeg encode failed")?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_buf);
    Ok((b64, dst_w, dst_h))
}

pub fn resolve_crop_rect(width: u32, height: u32, region: &CropRegion) -> (u32, u32, u32, u32) {
    let w = width.max(1);
    let h = height.max(1);
    match *region {
        CropRegion::Full => (0, 0, w, h),
        CropRegion::Center => (w / 4, h / 4, (w / 2).max(1), (h / 2).max(1)),
        CropRegion::TopLeft => (0, 0, (w / 2).max(1), (h / 2).max(1)),
        CropRegion::TopRight => (w / 2, 0, (w - w / 2).max(1), (h / 2).max(1)),
        CropRegion::BottomLeft => (0, h / 2, (w / 2).max(1), (h - h / 2).max(1)),
        CropRegion::BottomRight => (w / 2, h / 2, (w - w / 2).max(1), (h - h / 2).max(1)),
        CropRegion::Custom { x, y, w: nw, h: nh } => {
            let rx = ((x.clamp(0.0, 0.99)) * w as f32) as u32;
            let ry = ((y.clamp(0.0, 0.99)) * h as f32) as u32;
            let rw = ((nw.clamp(0.05, 1.0)) * w as f32) as u32;
            let rh = ((nh.clamp(0.05, 1.0)) * h as f32) as u32;
            let rw = rw.min(w.saturating_sub(rx)).max(1);
            let rh = rh.min(h.saturating_sub(ry)).max(1);
            (rx, ry, rw, rh)
        }
    }
}

fn crop_rgb24(src: &[u8], src_w: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    if x == 0 && y == 0 && w == src_w && src.len() >= (w * h * 3) as usize {
        return src[..(w * h * 3) as usize].to_vec();
    }
    let mut out = vec![0u8; (w * h * 3) as usize];
    let src_stride = (src_w * 3) as usize;
    let row_bytes = (w * 3) as usize;
    for row in 0..h as usize {
        let src_start = (y as usize + row) * src_stride + (x as usize * 3);
        let dst_start = row * row_bytes;
        if src_start + row_bytes <= src.len() {
            out[dst_start..dst_start + row_bytes]
                .copy_from_slice(&src[src_start..src_start + row_bytes]);
        }
    }
    out
}

fn resize_rgb24(src: &mut [u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Result<Vec<u8>> {
    let src_img = Image::from_slice_u8(src_w, src_h, src, PixelType::U8x3)
        .context("failed to build source resize image")?;
    let mut dst_img = Image::new(dst_w, dst_h, PixelType::U8x3);
    let mut resizer = Resizer::new();
    resizer
        .resize(&src_img, &mut dst_img, None)
        .context("simd resize failed")?;
    Ok(dst_img.into_vec())
}
