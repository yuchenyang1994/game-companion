use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use companion_protocol::{InputMetrics, PttConfig};
use tokio::sync::mpsc;

use crate::input::InputMonitor;
use crate::input::ptt::{PttAction, PttController};
use crate::input::window::{
    InputWindowTracker, map_linux_abs_code, map_linux_key_code, map_linux_rel_code,
};

const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;
const EV_ABS: u16 = 0x03;

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputEvent {
    tv_sec: libc::time_t,
    tv_usec: libc::suseconds_t,
    type_: u16,
    code: u16,
    value: i32,
}

struct SharedCounter {
    window: InputWindowTracker,
    ptt: PttController,
    action_tx: mpsc::UnboundedSender<PttAction>,
    last_event: Instant,
    last_axis_tick: HashMap<&'static str, Instant>,
    device_count: u32,
}

/// Linux 只读非独占 /dev/input/event* 类屏幕键盘/手柄统计 + 自定义 PTT 快捷键监控器：
/// - 仅按白名单统计游戏按键/摇杆/鼠标次数与 10 秒节奏曲线，绝不记录顺序打字内容；
/// - 实时比对自定义键盘/鼠标/手柄直接说话键码（含 6 秒单键录制模式）；
/// - 无任何可读设备时自动标记 available = false，平滑降级为纯视觉模式。
pub struct LinuxEvdevMonitor {
    shared: Arc<Mutex<SharedCounter>>,
}

impl LinuxEvdevMonitor {
    pub fn start(ptt_cfg: PttConfig, action_tx: mpsc::UnboundedSender<PttAction>) -> Self {
        let now = Instant::now();
        let shared = Arc::new(Mutex::new(SharedCounter {
            window: InputWindowTracker::new(now),
            ptt: PttController::new(ptt_cfg),
            action_tx,
            last_event: now,
            last_axis_tick: HashMap::new(),
            device_count: 0,
        }));

        let readable_files = discover_readable_event_devices();
        let device_count = readable_files.len() as u32;
        shared.lock().unwrap().device_count = device_count;

        if device_count == 0 {
            tracing::info!(
                "no readable /dev/input/event* devices found; degrading gracefully to vision-only mode"
            );
        } else {
            tracing::info!(device_count, "started linux evdev gaming input window monitor");
            for file in readable_files {
                let shared_clone = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name("evdev-overlay".to_string())
                    .spawn(move || monitor_device_loop(file, shared_clone))
                    .ok();
            }
        }

        Self { shared }
    }
}

impl InputMonitor for LinuxEvdevMonitor {
    fn snapshot(&self) -> InputMetrics {
        let now = Instant::now();
        let mut guard = self.shared.lock().unwrap();

        if guard.device_count == 0 {
            return InputMetrics {
                available: false,
                device_count: 0,
                events_per_sec: 0.0,
                idle_secs: 0.0,
                status_hint: "降级为纯视觉（连接手柄或加入 input 组可开启屏幕键盘/摇杆统计）".to_string(),
                window_summary: None,
            };
        }

        let rate = guard.window.recent_rate_3s(now);
        let idle = now.duration_since(guard.last_event).as_secs_f32();
        let summary = guard.window.snapshot(now);

        InputMetrics {
            available: true,
            device_count: guard.device_count,
            events_per_sec: (rate * 10.0).round() / 10.0,
            idle_secs: (idle * 10.0).round() / 10.0,
            status_hint: format!("已统计 {} 个输入设备（游戏白名单计数，不记文本序列）", guard.device_count),
            window_summary: Some(summary),
        }
    }

    fn update_ptt_config(&self, ptt: PttConfig) {
        self.shared.lock().unwrap().ptt.update_config(ptt);
    }

    fn start_hotkey_capture(&self, target: String) {
        self.shared
            .lock()
            .unwrap()
            .ptt
            .start_capture(target, Instant::now());
    }
}

fn discover_readable_event_devices() -> Vec<std::fs::File> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        return files;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("event") {
            continue;
        }
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(entry.path())
        {
            files.push(file);
        }
    }
    files
}

fn monitor_device_loop(mut file: std::fs::File, shared: Arc<Mutex<SharedCounter>>) {
    let event_size = std::mem::size_of::<RawInputEvent>();
    let mut buf = vec![0u8; event_size * 16];

    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let count = n / event_size;
                let now = Instant::now();
                let mut guard = shared.lock().unwrap();
                for i in 0..count {
                    let offset = i * event_size;
                    // SAFETY: RawInputEvent is #[repr(C)] POD matching Linux input_event layout
                    let ev = unsafe {
                        std::ptr::read_unaligned(
                            buf.as_ptr().add(offset) as *const RawInputEvent,
                        )
                    };
                    match ev.type_ {
                        EV_KEY if ev.value == 1 || ev.value == 0 => {
                            let pressed = ev.value == 1;
                            if pressed {
                                let label = map_linux_key_code(ev.code);
                                guard.window.record(now, label);
                                guard.last_event = now;
                            }
                            if let Some(action) = guard.ptt.on_linux_key_event(ev.code, pressed, now) {
                                let _ = guard.action_tx.send(action);
                            }
                        }
                        EV_REL => {
                            if let Some(label) = map_linux_rel_code(ev.code) {
                                record_throttled_axis(&mut guard, now, label, 150);
                            }
                        }
                        EV_ABS => {
                            if let Some(label) = map_linux_abs_code(ev.code) {
                                // 忽略十字键回中 (0)
                                if label == "DPad" && ev.value == 0 {
                                    continue;
                                }
                                record_throttled_axis(&mut guard, now, label, 150);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(_) => break,
        }
    }
}

fn record_throttled_axis(
    guard: &mut SharedCounter,
    now: Instant,
    label: &'static str,
    interval_ms: u64,
) {
    let due = guard
        .last_axis_tick
        .get(label)
        .is_none_or(|t| now.duration_since(*t) >= Duration::from_millis(interval_ms));
    if due {
        guard.last_axis_tick.insert(label, now);
        guard.window.record(now, label);
        guard.last_event = now;
    }
}
