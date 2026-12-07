use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use companion_protocol::{InputMetrics, PttConfig};
use tokio::sync::mpsc;

use crate::input::InputMonitor;
use crate::input::ptt::{AbsButtonTracker, PttAction, PttController};
use crate::input::window::{
    InputWindowTracker, map_linux_abs_code, map_linux_key_code, map_linux_rel_code,
};

#[cfg(feature = "pipewire-capture")]
use crate::input::backends::linux_portal_ptt::PortalShortcutHandle;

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

struct PrivilegedHelperProcess {
    child: Child,
    stdin: ChildStdin,
}

impl PrivilegedHelperProcess {
    fn send_line(&mut self, line: &str) {
        let _ = writeln!(self.stdin, "{line}");
        let _ = self.stdin.flush();
    }

    fn stop(mut self) {
        self.send_line("QUIT");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct SharedCounter {
    window: InputWindowTracker,
    ptt: PttController,
    action_tx: mpsc::UnboundedSender<PttAction>,
    last_event: Instant,
    last_axis_tick: HashMap<String, Instant>,
    direct_paths: HashSet<PathBuf>,
    privileged_active: bool,
    privileged_device_count: u32,
    privileged_error: Option<String>,
    portal_trigger: Option<String>,
}

/// Linux 分层零权限 + 按需最小授权输入监控器：
/// 1. 零权限直连热插拔：自动发现并监听所有当前用户可读的 `/dev/input/event*`（如 uaccess 手柄，随时插拔即时生效）；
/// 2. 零权限 Wayland 全局快捷键：通过 XDG Desktop Portal GlobalShortcuts 支持键盘按住/切换说话；
/// 3. 可选 Polkit (`pkexec`) 极简只读 Helper：仅在用户点击启用时临时弹窗授权统计键鼠游戏白名单频率，退出自动销毁。
pub struct LinuxEvdevMonitor {
    shared: Arc<Mutex<SharedCounter>>,
    running: Arc<AtomicBool>,
    helper: Arc<Mutex<Option<PrivilegedHelperProcess>>>,
    #[cfg(feature = "pipewire-capture")]
    portal: Option<PortalShortcutHandle>,
}

impl Drop for LinuxEvdevMonitor {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(proc) = self.helper.lock().unwrap().take() {
            proc.stop();
        }
    }
}

impl LinuxEvdevMonitor {
    pub fn start(ptt_cfg: PttConfig, action_tx: mpsc::UnboundedSender<PttAction>) -> Self {
        let now = Instant::now();
        let running = Arc::new(AtomicBool::new(true));
        let shared = Arc::new(Mutex::new(SharedCounter {
            window: InputWindowTracker::new(now),
            ptt: PttController::new(ptt_cfg),
            action_tx,
            last_event: now,
            last_axis_tick: HashMap::new(),
            direct_paths: HashSet::new(),
            privileged_active: false,
            privileged_device_count: 0,
            privileged_error: None,
            portal_trigger: None,
        }));

        // 1. 立即执行一次零权限设备扫描（手柄 / 已有权限设备）并启动 2s 热插拔巡检线程
        scan_direct_devices(&shared, &running);
        {
            let count = shared.lock().unwrap().direct_paths.len();
            if count == 0 {
                tracing::info!(
                    "no directly readable /dev/input/event* devices yet; hotplug watcher + Wayland GlobalShortcuts active"
                );
            } else {
                tracing::info!(
                    device_count = count,
                    "started linux zero-privilege evdev input monitor with hotplug"
                );
            }
        }

        let shared_hotplug = Arc::clone(&shared);
        let running_hotplug = Arc::clone(&running);
        std::thread::Builder::new()
            .name("evdev-hotplug".to_string())
            .spawn(move || {
                while running_hotplug.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(2));
                    if !running_hotplug.load(Ordering::Relaxed) {
                        break;
                    }
                    scan_direct_devices(&shared_hotplug, &running_hotplug);
                }
            })
            .ok();

        // 2. 启动零权限 Wayland GlobalShortcuts Portal 监听（仅静默恢复已有绑定，不主动弹窗）
        #[cfg(feature = "pipewire-capture")]
        let portal = {
            let shared_ev = Arc::clone(&shared);
            let shared_trig = Arc::clone(&shared);
            PortalShortcutHandle::start(
                move |pressed, label| {
                    let mut guard = shared_ev.lock().unwrap();
                    if let Some(action) = guard.ptt.on_portal_shortcut_event(pressed, label) {
                        let _ = guard.action_tx.send(action);
                    }
                },
                move |trigger| {
                    shared_trig.lock().unwrap().portal_trigger = trigger;
                },
            )
        };

        Self {
            shared,
            running,
            helper: Arc::new(Mutex::new(None)),
            #[cfg(feature = "pipewire-capture")]
            portal,
        }
    }

    fn sync_ptt_to_helper(&self) {
        let (kb, gp, capturing) = {
            let guard = self.shared.lock().unwrap();
            let cfg = guard.ptt.config();
            (
                cfg.keyboard_key.as_ref().and_then(|k| k.linux_code).unwrap_or(0),
                cfg.gamepad_button.as_ref().and_then(|g| g.linux_code).unwrap_or(0),
                guard.ptt.is_capturing(Instant::now()),
            )
        };
        if let Some(ref mut proc) = *self.helper.lock().unwrap() {
            proc.send_line(&format!("PTT {kb} {gp}"));
            proc.send_line(if capturing { "CAPTURE 1" } else { "CAPTURE 0" });
        }
    }
}

impl InputMonitor for LinuxEvdevMonitor {
    fn snapshot(&self) -> InputMetrics {
        let now = Instant::now();
        let mut guard = self.shared.lock().unwrap();

        let direct_count = guard.direct_paths.len() as u32;
        let device_count = if guard.privileged_active {
            guard.privileged_device_count.max(direct_count)
        } else {
            direct_count
        };
        let portal_trigger = guard.portal_trigger.clone();

        if device_count == 0 {
            let mut hint = if let Some(ref err) = guard.privileged_error {
                format!("纯视觉降级（{err}）")
            } else {
                "纯视觉降级（插上手柄零权限自动热插拔，或点击开启 Polkit 临时键鼠统计）".to_string()
            };
            if let Some(ref trig) = portal_trigger {
                hint.push_str(&format!(" · Wayland PTT: {trig}"));
            }
            return InputMetrics {
                available: false,
                device_count: 0,
                events_per_sec: 0.0,
                idle_secs: 0.0,
                status_hint: hint,
                privileged_helper_active: guard.privileged_active,
                portal_shortcut_trigger: portal_trigger,
                window_summary: None,
            };
        }

        let rate = guard.window.recent_rate_3s(now);
        let idle = now.duration_since(guard.last_event).as_secs_f32();
        let summary = guard.window.snapshot(now);

        let mut hint = if guard.privileged_active {
            format!("Polkit 临时只读统计中（{device_count} 个设备，仅白名单计数）")
        } else {
            format!("零权限直连统计 {device_count} 个设备（手柄热插拔/白名单计数）")
        };
        if let Some(ref trig) = portal_trigger {
            hint.push_str(&format!(" · Wayland PTT: {trig}"));
        }

        InputMetrics {
            available: true,
            device_count,
            events_per_sec: (rate * 10.0).round() / 10.0,
            idle_secs: (idle * 10.0).round() / 10.0,
            status_hint: hint,
            privileged_helper_active: guard.privileged_active,
            portal_shortcut_trigger: portal_trigger,
            window_summary: Some(summary),
        }
    }

    fn update_ptt_config(&self, ptt: PttConfig) {
        self.shared.lock().unwrap().ptt.update_config(ptt);
        self.sync_ptt_to_helper();
    }

    fn start_hotkey_capture(&self, target: String) {
        self.shared
            .lock()
            .unwrap()
            .ptt
            .start_capture(target, Instant::now());
        self.sync_ptt_to_helper();
    }

    fn bind_portal_shortcut(&self) {
        #[cfg(feature = "pipewire-capture")]
        if let Some(ref portal) = self.portal {
            tracing::info!("opening Wayland GlobalShortcuts portal bind dialog");
            portal.request_bind();
        } else {
            tracing::warn!("Wayland GlobalShortcuts portal is not active in this session");
        }
    }

    fn set_privileged_helper_enabled(&self, enabled: bool) {
        if !enabled {
            if let Some(proc) = self.helper.lock().unwrap().take() {
                proc.stop();
            }
            let mut guard = self.shared.lock().unwrap();
            guard.privileged_active = false;
            guard.privileged_device_count = 0;
            guard.privileged_error = None;
            tracing::info!("stopped Polkit privileged input helper");
            return;
        }

        if self.helper.lock().unwrap().is_some() {
            return;
        }

        let Some(helper_bin) = locate_helper_binary() else {
            let msg = "未找到 companion-input-helper 可执行文件（请先编译 companion-agent）";
            tracing::warn!("{msg}");
            self.shared.lock().unwrap().privileged_error = Some(msg.to_string());
            return;
        };

        tracing::info!(helper = %helper_bin.display(), "launching Polkit pkexec read-only input helper");
        let spawn_res = Command::new("pkexec")
            .arg(&helper_bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();

        let mut child = match spawn_res {
            Ok(c) => c,
            Err(err) => {
                let msg = format!("拉起 pkexec 失败: {err}");
                tracing::warn!("{msg}");
                self.shared.lock().unwrap().privileged_error = Some(msg);
                return;
            }
        };

        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };

        {
            let mut guard = self.shared.lock().unwrap();
            guard.privileged_error = None;
        }

        *self.helper.lock().unwrap() = Some(PrivilegedHelperProcess { child, stdin });
        self.sync_ptt_to_helper();

        let shared_reader = Arc::clone(&self.shared);
        let helper_slot = Arc::clone(&self.helper);
        std::thread::Builder::new()
            .name("evdev-polkit-reader".to_string())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                let mut got_any_line = false;
                for line in reader.lines() {
                    let Ok(line) = line else {
                        break;
                    };
                    got_any_line = true;
                    let now = Instant::now();
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    let mut guard = shared_reader.lock().unwrap();
                    if !guard.privileged_active {
                        guard.privileged_active = true;
                        guard.privileged_error = None;
                    }
                    match parts.as_slice() {
                        ["D", cnt] => {
                            if let Ok(n) = cnt.parse::<u32>() {
                                guard.privileged_device_count = n;
                            }
                        }
                        ["W", label] => {
                            guard.window.record(now, static_or_owned_label(label));
                            guard.last_event = now;
                        }
                        ["A", label] => {
                            record_throttled_axis(&mut guard, now, label, 150);
                        }
                        ["K", code_str, val_str] => {
                            if let (Ok(code), Ok(val)) =
                                (code_str.parse::<u16>(), val_str.parse::<u8>())
                            {
                                let pressed = val == 1;
                                if let Some(action) =
                                    guard.ptt.on_linux_key_event(code, pressed, now)
                                {
                                    let _ = guard.action_tx.send(action);
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // Helper 退出（用户取消 Polkit 弹窗或手动停止）
                let _ = helper_slot.lock().unwrap().take();
                let mut guard = shared_reader.lock().unwrap();
                guard.privileged_active = false;
                guard.privileged_device_count = 0;
                if !got_any_line {
                    guard.privileged_error = Some("已取消或未通过 Polkit 授权".to_string());
                }
                tracing::info!(got_any_line, "Polkit privileged input helper exited");
            })
            .ok();
    }
}

fn locate_helper_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("companion-input-helper");
            if sibling.is_file() {
                return Some(sibling);
            }
            // 开发期兼容：例如在 target/debug/deps 或 examples 下运行时向上找一层
            if let Some(parent) = dir.parent() {
                let up = parent.join("companion-input-helper");
                if up.is_file() {
                    return Some(up);
                }
            }
        }
    }
    // 检查当前工作目录 target/debug 或 target/release
    for candidate in [
        "target/release/companion-input-helper",
        "target/debug/companion-input-helper",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p.canonicalize().unwrap_or(p));
        }
    }
    // 最后回退 PATH
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let p = dir.join("companion-input-helper");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn scan_direct_devices(shared: &Arc<Mutex<SharedCounter>>, running: &Arc<AtomicBool>) {
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        return;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("event") {
            continue;
        }
        let path = entry.path();
        if shared.lock().unwrap().direct_paths.contains(&path) {
            continue;
        }
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
        else {
            continue;
        };

        shared.lock().unwrap().direct_paths.insert(path.clone());
        tracing::info!(device = %path.display(), "attached readable input device (zero-privilege hotplug)");

        let shared_clone = Arc::clone(shared);
        let running_clone = Arc::clone(running);
        std::thread::Builder::new()
            .name("evdev-overlay".to_string())
            .spawn(move || {
                monitor_device_loop(file, &shared_clone, &running_clone);
                shared_clone.lock().unwrap().direct_paths.remove(&path);
                tracing::info!(device = %path.display(), "detached input device");
            })
            .ok();
    }
}

fn monitor_device_loop(
    mut file: std::fs::File,
    shared: &Arc<Mutex<SharedCounter>>,
    running: &Arc<AtomicBool>,
) {
    let event_size = std::mem::size_of::<RawInputEvent>();
    let mut buf = vec![0u8; event_size * 16];
    let mut abs_tracker = AbsButtonTracker::default();

    while running.load(Ordering::Relaxed) {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let count = n / event_size;
                let now = Instant::now();
                let mut guard = shared.lock().unwrap();
                // 若 Polkit helper 已接管全部 /dev/input/event*，直连线程跳过以避免手柄被双倍计数
                if guard.privileged_active {
                    continue;
                }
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
                            if let Some(action) = guard.ptt.on_linux_key_event(ev.code, pressed, now)
                            {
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
                                if !(label == "DPad" && ev.value == 0) {
                                    record_throttled_axis(&mut guard, now, label, 150);
                                }
                            }
                            for (vcode, pressed) in abs_tracker.on_abs(ev.code, ev.value) {
                                if let Some(action) =
                                    guard.ptt.on_linux_key_event(vcode, pressed, now)
                                {
                                    let _ = guard.action_tx.send(action);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn record_throttled_axis(
    guard: &mut SharedCounter,
    now: Instant,
    label: &str,
    interval_ms: u64,
) {
    let due = guard
        .last_axis_tick
        .get(label)
        .is_none_or(|t| now.duration_since(*t) >= Duration::from_millis(interval_ms));
    if due {
        guard.last_axis_tick.insert(label.to_string(), now);
        guard.window.record(now, static_or_owned_label(label));
        guard.last_event = now;
    }
}

fn static_or_owned_label(label: &str) -> &'static str {
    match label {
        "WASD" => "WASD",
        "Arrow" => "Arrow",
        "Space" => "Space",
        "Shift" => "Shift",
        "Ctrl" => "Ctrl",
        "Alt" => "Alt",
        "Esc" => "Esc",
        "Tab" => "Tab",
        "Enter" => "Enter",
        "E" => "E",
        "Q" => "Q",
        "R" => "R",
        "F" => "F",
        "C" => "C",
        "V" => "V",
        "G" => "G",
        "M" => "M",
        "I" => "I",
        "Num" => "Num",
        "FuncKey" => "FuncKey",
        "MouseL" => "MouseL",
        "MouseR" => "MouseR",
        "MouseMid" => "MouseMid",
        "MouseSide" => "MouseSide",
        "MouseMove" => "MouseMove",
        "Wheel" => "Wheel",
        "PadA" => "PadA",
        "PadB" => "PadB",
        "PadX" => "PadX",
        "PadY" => "PadY",
        "PadLB" => "PadLB",
        "PadRB" => "PadRB",
        "PadLT" => "PadLT",
        "PadRT" => "PadRT",
        "PadSelect" => "PadSelect",
        "PadStart" => "PadStart",
        "PadGuide" => "PadGuide",
        "L3" => "L3",
        "R3" => "R3",
        "LStick" => "LStick",
        "RStick" => "RStick",
        "Trigger" => "Trigger",
        "DPad" => "DPad",
        _ => "Other",
    }
}
