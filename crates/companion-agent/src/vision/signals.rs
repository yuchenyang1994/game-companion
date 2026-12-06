/// 纯 CPU 极轻视觉信号分析（全部在 64x36 缩图上计算，耗时 <1ms/帧，零平台耦合）
pub const TINY_W: u32 = 64;
pub const TINY_H: u32 = 36;

#[derive(Debug, Clone)]
pub struct FrameSignals {
    /// 与上一帧的归一化平均像素变化 (0.0..1.0)
    pub motion_score: f32,
    /// 平均亮度 (0.0..1.0)
    pub mean_luma: f32,
    /// 偏红像素占比 (0.0..1.0，辅助识别受击泛红)
    pub red_tint_ratio: f32,
    /// 低饱和像素占比 (0.0..1.0，辅助识别灰屏/黑白定格)
    pub low_sat_ratio: f32,
    /// 8x8 感知差分哈希（用于检测切场与长时间停滞）
    pub dhash: u64,
    /// 与上一帧 dHash 的汉明距离 (0..64)
    pub dhash_distance: u32,
}

/// 用快速最近邻采样将任意 RGB24 帧降采样到 64x36（避免为信号分析额外做重型滤波）
pub fn downsample_to_tiny_rgb(rgb24: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (TINY_W * TINY_H * 3) as usize];
    if width == 0 || height == 0 || rgb24.len() < (width as usize * height as usize * 3) {
        return out;
    }

    for ty in 0..TINY_H {
        let sy = ((ty as u64 * height as u64) / TINY_H as u64).min((height - 1) as u64) as usize;
        for tx in 0..TINY_W {
            let sx = ((tx as u64 * width as u64) / TINY_W as u64).min((width - 1) as u64) as usize;
            let src_idx = (sy * width as usize + sx) * 3;
            let dst_idx = (ty as usize * TINY_W as usize + tx as usize) * 3;
            out[dst_idx] = rgb24[src_idx];
            out[dst_idx + 1] = rgb24[src_idx + 1];
            out[dst_idx + 2] = rgb24[src_idx + 2];
        }
    }
    out
}

pub fn analyze_tiny_frame(
    curr_tiny: &[u8],
    prev_tiny: Option<&[u8]>,
    prev_dhash: Option<u64>,
) -> FrameSignals {
    let pixel_count = (TINY_W * TINY_H) as usize;
    let mut luma_sum = 0.0f64;
    let mut red_pixels = 0usize;
    let mut low_sat_pixels = 0usize;

    for i in 0..pixel_count {
        let idx = i * 3;
        let r = curr_tiny[idx] as f32;
        let g = curr_tiny[idx + 1] as f32;
        let b = curr_tiny[idx + 2] as f32;

        let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        luma_sum += luma as f64;

        if r > 110.0 && r > g * 1.45 && r > b * 1.45 {
            red_pixels += 1;
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        if max_c > 20.0 && (max_c - min_c) < 18.0 {
            low_sat_pixels += 1;
        }
    }

    let motion_score = if let Some(prev) = prev_tiny {
        if prev.len() == curr_tiny.len() {
            let total_diff: u64 = curr_tiny
                .iter()
                .zip(prev.iter())
                .map(|(&a, &b)| (a as i32 - b as i32).unsigned_abs() as u64)
                .sum();
            (total_diff as f64 / (curr_tiny.len() as f64 * 255.0)) as f32
        } else {
            0.0
        }
    } else {
        0.0
    };

    let dhash = compute_dhash_64(curr_tiny);
    let dhash_distance = prev_dhash.map(|p| (p ^ dhash).count_ones()).unwrap_or(0);

    FrameSignals {
        motion_score,
        mean_luma: (luma_sum / pixel_count as f64) as f32,
        red_tint_ratio: red_pixels as f32 / pixel_count as f32,
        low_sat_ratio: low_sat_pixels as f32 / pixel_count as f32,
        dhash,
        dhash_distance,
    }
}

/// 9x8 灰度水平差分哈希（64-bit dHash）
pub fn compute_dhash_64(tiny_rgb: &[u8]) -> u64 {
    let mut grid = [0u8; 9 * 8];
    for gy in 0..8 {
        let sy = (gy * TINY_H as usize) / 8;
        for gx in 0..9 {
            let sx = (gx * TINY_W as usize) / 9;
            let idx = (sy * TINY_W as usize + sx) * 3;
            let r = tiny_rgb[idx] as u32;
            let g = tiny_rgb[idx + 1] as u32;
            let b = tiny_rgb[idx + 2] as u32;
            grid[gy * 9 + gx] = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
        }
    }

    let mut hash = 0u64;
    let mut bit = 0u32;
    for gy in 0..8 {
        for gx in 0..8 {
            if grid[gy * 9 + gx] > grid[gy * 9 + gx + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}
