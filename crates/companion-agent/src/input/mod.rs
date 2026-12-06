pub mod backends;
pub mod ptt;
pub mod window;

use companion_protocol::{InputMetrics, InputMonitorConfig, PttConfig};
use tokio::sync::mpsc;

pub use ptt::PttAction;

/// 跨平台操作节奏 + 自定义直接说话快捷键（键盘/鼠标/手柄）监控抽象
pub trait InputMonitor: Send + Sync {
    fn snapshot(&self) -> InputMetrics;
    fn update_ptt_config(&self, ptt: PttConfig);
    fn start_hotkey_capture(&self, target: String);
    /// 调起桌面原生零权限全局快捷键绑定（如 Linux Wayland XDG GlobalShortcuts Portal）
    fn bind_portal_shortcut(&self) {}
    /// 启停按需临时授权的键鼠节奏统计辅助进程（如 Linux Polkit/pkexec 只读 helper）
    fn set_privileged_helper_enabled(&self, _enabled: bool) {}
}

pub fn start_input_monitor(
    cfg: &InputMonitorConfig,
    ptt_cfg: PttConfig,
    action_tx: mpsc::UnboundedSender<PttAction>,
) -> Box<dyn InputMonitor> {
    if !cfg.enabled {
        return Box::new(DisabledInputMonitor::new("输入节奏感知已在配置中关闭"));
    }

    #[cfg(target_os = "linux")]
    {
        Box::new(backends::linux_evdev::LinuxEvdevMonitor::start(ptt_cfg, action_tx))
    }

    #[cfg(target_os = "windows")]
    {
        let _ = (ptt_cfg, action_tx);
        Box::new(backends::windows_stub::WindowsInputMonitorStub::new())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (ptt_cfg, action_tx);
        Box::new(DisabledInputMonitor::new("当前平台暂未接入输入监控，已降级为纯视觉"))
    }
}

pub struct DisabledInputMonitor {
    hint: String,
}

impl DisabledInputMonitor {
    pub fn new(hint: impl Into<String>) -> Self {
        Self { hint: hint.into() }
    }
}

impl InputMonitor for DisabledInputMonitor {
    fn snapshot(&self) -> InputMetrics {
        InputMetrics {
            available: false,
            device_count: 0,
            events_per_sec: 0.0,
            idle_secs: 0.0,
            status_hint: self.hint.clone(),
            ..InputMetrics::default()
        }
    }

    fn update_ptt_config(&self, _ptt: PttConfig) {}
    fn start_hotkey_capture(&self, _target: String) {}
}
