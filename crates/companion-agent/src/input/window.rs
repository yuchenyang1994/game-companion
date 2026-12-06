use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use companion_protocol::InputWindowSummary;

const WINDOW_SECS: usize = 10;

/// 跨平台 10 秒滑动窗口按键/摇杆计数器（每秒一个桶，仅存白名单统计次数，绝不存输入顺序）
pub struct InputWindowTracker {
    buckets: VecDeque<(u64, u32, BTreeMap<&'static str, u32>)>,
    origin: Instant,
}

impl Default for InputWindowTracker {
    fn default() -> Self {
        Self::new(Instant::now())
    }
}

impl InputWindowTracker {
    pub fn new(origin: Instant) -> Self {
        Self {
            buckets: VecDeque::with_capacity(WINDOW_SECS + 2),
            origin,
        }
    }

    pub fn record(&mut self, now: Instant, label: &'static str) {
        let sec = now.saturating_duration_since(self.origin).as_secs();
        self.prune(sec);

        if let Some(back) = self.buckets.back_mut() {
            if back.0 == sec {
                back.1 += 1;
                *back.2.entry(label).or_insert(0) += 1;
                return;
            }
        }

        let mut map = BTreeMap::new();
        map.insert(label, 1);
        self.buckets.push_back((sec, 1, map));
    }

    pub fn snapshot(&mut self, now: Instant) -> InputWindowSummary {
        let current_sec = now.saturating_duration_since(self.origin).as_secs();
        self.prune(current_sec);

        let start_sec = current_sec.saturating_sub((WINDOW_SECS - 1) as u64);
        let mut per_second = vec![0u32; WINDOW_SECS];
        let mut key_counts: BTreeMap<String, u32> = BTreeMap::new();

        for (sec, total, map) in &self.buckets {
            if *sec >= start_sec && *sec <= current_sec {
                let idx = (*sec - start_sec) as usize;
                if idx < WINDOW_SECS {
                    per_second[idx] = *total;
                }
                for (k, v) in map {
                    *key_counts.entry((*k).to_string()).or_insert(0) += *v;
                }
            }
        }

        InputWindowSummary {
            window_secs: WINDOW_SECS as u32,
            per_second_counts: per_second,
            key_counts,
        }
    }

    /// 计算最近 3 秒的平均操作频次（供本地 FSM 使用）
    pub fn recent_rate_3s(&mut self, now: Instant) -> f32 {
        let current_sec = now.saturating_duration_since(self.origin).as_secs();
        self.prune(current_sec);
        let cutoff = current_sec.saturating_sub(2);
        let sum: u32 = self
            .buckets
            .iter()
            .filter(|(sec, _, _)| *sec >= cutoff)
            .map(|(_, total, _)| *total)
            .sum();
        sum as f32 / 3.0
    }

    fn prune(&mut self, current_sec: u64) {
        let min_sec = current_sec.saturating_sub((WINDOW_SECS - 1) as u64);
        while self.buckets.front().is_some_and(|(sec, _, _)| *sec < min_sec) {
            self.buckets.pop_front();
        }
    }
}

/// 将 Linux evdev 按键码映射为游戏白名单标签（非游戏文字输入键一律归为 "OtherKey"，不记录明文）
pub fn map_linux_key_code(code: u16) -> &'static str {
    match code {
        // 移动与常用动作键
        17 | 30 | 31 | 32 => "WASD", // W, A, S, D
        103 | 105 | 106 | 108 => "Arrows",
        57 => "Space",
        42 | 54 => "Shift",
        29 | 97 => "Ctrl",
        56 | 100 => "Alt",
        16 => "Q",
        18 => "E",
        19 => "R",
        33 => "F",
        34 => "G",
        46 => "C",
        47 => "V",
        2 => "1",
        3 => "2",
        4 => "3",
        5 => "4",
        15 => "Tab",
        1 => "Esc",
        50 => "M",
        23 => "I",
        28 => "Enter",
        // 鼠标按键
        0x110 => "MouseL",
        0x111 => "MouseR",
        0x112 => "MouseMid",
        0x113 | 0x114 => "MouseSide",
        // 标准手柄按键 (Xbox / Steam Deck / DualSense)
        0x130 => "PadA",
        0x131 => "PadB",
        0x133 => "PadX",
        0x134 => "PadY",
        0x136 => "PadLB",
        0x137 => "PadRB",
        0x138 => "PadLT",
        0x139 => "PadRT",
        0x13a => "PadSelect",
        0x13b => "PadStart",
        0x13d => "L3",
        0x13e => "R3",
        _ => "OtherKey",
    }
}

/// 将 Linux evdev 相对轴（鼠标移动/滚轮）映射为统计标签
pub fn map_linux_rel_code(code: u16) -> Option<&'static str> {
    match code {
        0 | 1 => Some("MouseMove"), // REL_X, REL_Y
        8 | 11 => Some("Wheel"),    // REL_WHEEL, REL_WHEEL_HI_RES
        _ => None,
    }
}

/// 将 Linux evdev 绝对轴（手柄摇杆/扳机/十字键）映射为统计标签
pub fn map_linux_abs_code(code: u16) -> Option<&'static str> {
    match code {
        0 | 1 => Some("LStick"),   // ABS_X, ABS_Y
        3 | 4 => Some("RStick"),   // ABS_RX, ABS_RY
        2 => Some("PadLT"),        // ABS_Z
        5 => Some("PadRT"),        // ABS_RZ
        16 | 17 => Some("DPad"),   // ABS_HAT0X, ABS_HAT0Y
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sliding_window_tracks_gaming_keys_and_per_second_curve() {
        let t0 = Instant::now();
        let mut tracker = InputWindowTracker::new(t0);

        tracker.record(t0, map_linux_key_code(17)); // W -> WASD
        tracker.record(t0, map_linux_key_code(30)); // A -> WASD
        tracker.record(t0 + Duration::from_secs(2), map_linux_key_code(57)); // Space
        tracker.record(t0 + Duration::from_secs(2), map_linux_key_code(0x131)); // PadB
        tracker.record(t0 + Duration::from_secs(2), map_linux_key_code(35)); // H -> OtherKey
        tracker.record(t0 + Duration::from_secs(4), map_linux_abs_code(0).unwrap()); // LStick

        let summary = tracker.snapshot(t0 + Duration::from_secs(4));
        assert_eq!(summary.per_second_counts.len(), 10);
        assert_eq!(summary.key_counts.get("WASD"), Some(&2));
        assert_eq!(summary.key_counts.get("Space"), Some(&1));
        assert_eq!(summary.key_counts.get("PadB"), Some(&1));
        assert_eq!(summary.key_counts.get("LStick"), Some(&1));
        assert_eq!(summary.key_counts.get("OtherKey"), Some(&1));

        let formatted = summary.format_for_llm();
        assert!(formatted.contains("WASD: 2"));
        assert!(formatted.contains("PadB: 1"));
        assert!(formatted.contains("LStick: 1"));
    }
}
