use companion_protocol::{InputMetrics, PttConfig};

use crate::input::InputMonitor;

/// Windows 输入监控占位（未来通过 Raw Input RIDEV_INPUTSINK + XInput 只读实现）
pub struct WindowsInputMonitorStub;

impl WindowsInputMonitorStub {
    pub fn new() -> Self {
        Self
    }
}

impl InputMonitor for WindowsInputMonitorStub {
    fn snapshot(&self) -> InputMetrics {
        InputMetrics {
            available: false,
            device_count: 0,
            events_per_sec: 0.0,
            idle_secs: 0.0,
            status_hint: "Windows RawInput/XInput 适配器尚未接入，当前降级为纯视觉".to_string(),
            ..InputMetrics::default()
        }
    }

    fn update_ptt_config(&self, _ptt: PttConfig) {}
    fn start_hotkey_capture(&self, _target: String) {}
}
