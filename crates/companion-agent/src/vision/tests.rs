use std::time::{Duration, Instant};

use chrono::Utc;
use companion_protocol::{Chattiness, CropRegion, InputMetrics, LocalPaceState};

use crate::vision::backends::RawRgbFrame;
use crate::vision::buffer::{BufferedJpegFrame, VisionRingBuffer, encode_rgb_region_jpeg_b64};
use crate::vision::fsm::{FsmSettings, FusionTriggerFsm};
use crate::vision::signals::{FrameSignals, analyze_tiny_frame, downsample_to_tiny_rgb};

fn solid_rgb(w: u32, h: u32, r: u8, g: u8, b: u8) -> RawRgbFrame {
    let mut rgb24 = Vec::with_capacity((w * h * 3) as usize);
    for _ in 0..(w * h) {
        rgb24.push(r);
        rgb24.push(g);
        rgb24.push(b);
    }
    RawRgbFrame {
        width: w,
        height: h,
        rgb24,
        captured_at: Utc::now(),
    }
}

#[test]
fn vision_signals_detect_motion_luma_and_red_tint() {
    let black = solid_rgb(128, 72, 0, 0, 0);
    let red = solid_rgb(128, 72, 220, 20, 20);

    let tiny_black = downsample_to_tiny_rgb(&black.rgb24, black.width, black.height);
    let tiny_red = downsample_to_tiny_rgb(&red.rgb24, red.width, red.height);

    let s1 = analyze_tiny_frame(&tiny_black, None, None);
    assert!(s1.mean_luma < 0.01);
    assert!(s1.red_tint_ratio < 0.01);

    let s2 = analyze_tiny_frame(&tiny_red, Some(&tiny_black), Some(s1.dhash));
    assert!(s2.motion_score > 0.25);
    assert!(s2.red_tint_ratio > 0.95);
}

#[test]
fn region_crop_extracts_exact_quadrant_color() {
    // 合成四象限不同颜色的 640x360 测试图：左上红、右上绿、左下蓝、右下白
    let w = 640u32;
    let h = 360u32;
    let mut rgb24 = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            let (r, g, b) = match (x < w / 2, y < h / 2) {
                (true, true) => (230, 15, 15),
                (false, true) => (15, 230, 15),
                (true, false) => (15, 15, 230),
                (false, false) => (240, 240, 240),
            };
            rgb24[idx] = r;
            rgb24[idx + 1] = g;
            rgb24[idx + 2] = b;
        }
    }
    let frame = RawRgbFrame {
        width: w,
        height: h,
        rgb24,
        captured_at: Utc::now(),
    };

    let (b64_br, cw, ch) =
        encode_rgb_region_jpeg_b64(&frame, &CropRegion::BottomRight, 1920, 90).unwrap();
    assert_eq!((cw, ch), (320, 180));
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64_br).unwrap();
    let decoded = image::load_from_memory(&bytes).unwrap().to_rgb8();
    let center_px = decoded.get_pixel(160, 90);
    assert!(center_px[0] > 210 && center_px[1] > 210 && center_px[2] > 210);

    let (b64_tl, _, _) =
        encode_rgb_region_jpeg_b64(&frame, &CropRegion::TopLeft, 1920, 90).unwrap();
    let bytes_tl =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64_tl).unwrap();
    let decoded_tl = image::load_from_memory(&bytes_tl).unwrap().to_rgb8();
    let px_tl = decoded_tl.get_pixel(160, 90);
    assert!(px_tl[0] > 180 && px_tl[1] < 60 && px_tl[2] < 60);
}

#[test]
fn ring_buffer_samples_early_peak_and_latest_frames() {
    let mut buf = VisionRingBuffer::new(10);
    for i in 0..8 {
        buf.push_encoded(BufferedJpegFrame {
            width: 1280,
            height: 720,
            jpeg_b64: format!("frame_{i}"),
            motion_score: if i == 5 { 0.42 } else { 0.05 },
            captured_at: Utc::now(),
        });
    }

    let three = buf.sample_for_trigger(3);
    assert_eq!(three.len(), 3);
    assert_eq!(three[1], "frame_5");
    assert_eq!(three[2], "frame_7");

    let one = buf.sample_for_trigger(1);
    assert_eq!(one, vec!["frame_7"]);
}

#[test]
fn fusion_fsm_distinguishes_combat_cutscene_drop_and_afk() {
    let mut fsm = FusionTriggerFsm::new(FsmSettings {
        chattiness: Chattiness::Chatty,
        muted: false,
        idle_heartbeat_secs: 60,
        afk_idle_secs: 90.0,
    });

    let t0 = Instant::now();
    let high_motion = FrameSignals {
        motion_score: 0.25,
        mean_luma: 0.45,
        red_tint_ratio: 0.05,
        low_sat_ratio: 0.1,
        dhash: 0x1111,
        dhash_distance: 10,
    };
    let low_motion = FrameSignals {
        motion_score: 0.005,
        mean_luma: 0.15,
        red_tint_ratio: 0.01,
        low_sat_ratio: 0.85,
        dhash: 0x9999,
        dhash_distance: 24,
    };

    // 1. 高帧差 + 零操作 => 过场播片 CG（硬静音）
    let zero_input = InputMetrics {
        available: true,
        device_count: 1,
        events_per_sec: 0.0,
        idle_secs: 5.0,
        status_hint: String::new(),
        window_summary: None,
    };
    for i in 0..5 {
        let (_, trigger) = fsm.tick(t0 + Duration::from_millis(i * 500), &high_motion, &zero_input);
        assert!(trigger.is_none());
    }
    assert_eq!(fsm.pace_state, LocalPaceState::CutsceneMuted);

    // 2. 高帧差 + 高操作 => 激战（硬静音）
    let high_input = InputMetrics {
        available: true,
        device_count: 1,
        events_per_sec: 5.5,
        idle_secs: 0.1,
        status_hint: String::new(),
        window_summary: None,
    };
    for i in 5..10 {
        let (_, trigger) = fsm.tick(t0 + Duration::from_millis(i * 500), &high_motion, &high_input);
        assert!(trigger.is_none());
    }
    assert_eq!(fsm.pace_state, LocalPaceState::CombatMuted);

    // 3. 激战骤停（操作归零 + 画面突变）=> 黄金 3 帧触发！
    let (_, trigger) = fsm.tick(t0 + Duration::from_secs(6), &low_motion, &zero_input);
    let decision = trigger.expect("post_combat_drop should fire right after combat ends");
    assert_eq!(decision.reason, "post_combat_drop");
    assert_eq!(decision.desired_frames, 3);

    // 4. 离席挂机 >90s => Afk 且绝不触发冷场心跳
    let afk_input = InputMetrics {
        available: true,
        device_count: 1,
        events_per_sec: 0.0,
        idle_secs: 120.0,
        status_hint: String::new(),
        window_summary: None,
    };
    let (_, trigger_afk) = fsm.tick(t0 + Duration::from_secs(200), &low_motion, &afk_input);
    assert_eq!(fsm.pace_state, LocalPaceState::Afk);
    assert!(trigger_afk.is_none());
}
