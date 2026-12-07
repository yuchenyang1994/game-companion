//! 极简只读 Linux 输入统计辅助进程（仅在用户主动点击「临时授权键鼠统计」时由 pkexec 拉起）：
//! - 无网络、无写盘、无日志落盘，纯只读打开 /dev/input/event*；
//! - 绝不在管道上输出连续打字字符或密码：除用户显式配置的 PTT 触发键与 6 秒录键窗口外，
//!   仅向 stdout 输出游戏白名单计数类别（W WASD / W Space / W MouseL / W Other 等）；
//! - 绑定 PR_SET_PDEATHSIG + stdin EOF 自动退出：主程序关闭或崩溃时由内核立即终止，绝不驻留。

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("companion-input-helper is only supported on Linux");
}

#[cfg(target_os = "linux")]
fn main() {
    linux_impl::run();
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::collections::HashSet;
    use std::fs::OpenOptions;
    use std::io::{self, BufRead, Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use companion_agent::input::ptt::AbsButtonTracker;
    use companion_agent::input::window::{
        map_linux_abs_code, map_linux_key_code, map_linux_rel_code,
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

    struct FilterState {
        ptt_codes: [Option<u16>; 2],
        capture_until: Option<Instant>,
    }

    impl FilterState {
        fn is_capturing(&self, now: Instant) -> bool {
            self.capture_until.is_some_and(|deadline| now <= deadline)
        }
    }

    pub fn run() {
        // 确保父进程退出时由内核立即向本进程发送 SIGTERM
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        }

        let running = Arc::new(AtomicBool::new(true));
        let filter = Arc::new(Mutex::new(FilterState {
            ptt_codes: [None, None],
            capture_until: None,
        }));
        let active_paths: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
        let stdout_lock: Arc<Mutex<io::Stdout>> = Arc::new(Mutex::new(io::stdout()));

        // 后台热插拔扫描线程（每 2 秒自动发现新插入的键鼠/手柄）
        let running_scan = Arc::clone(&running);
        let filter_scan = Arc::clone(&filter);
        let paths_scan = Arc::clone(&active_paths);
        let out_scan = Arc::clone(&stdout_lock);
        std::thread::spawn(move || {
            let mut last_count = usize::MAX;
            while running_scan.load(Ordering::Relaxed) {
                scan_and_spawn(&running_scan, &filter_scan, &paths_scan, &out_scan);
                let count = paths_scan.lock().unwrap().len();
                if count != last_count {
                    last_count = count;
                    emit_line(&out_scan, &format!("D {count}"));
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });

        // 主线程阻塞读 stdin 指令：主进程关闭管道时立即退出
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else {
                break;
            };
            let parts: Vec<&str> = line.split_whitespace().collect();
            match parts.as_slice() {
                ["QUIT"] => break,
                ["PTT", kb, gp] => {
                    let mut st = filter.lock().unwrap();
                    st.ptt_codes[0] = kb.parse::<u16>().ok().filter(|&c| c > 0);
                    st.ptt_codes[1] = gp.parse::<u16>().ok().filter(|&c| c > 0);
                }
                ["CAPTURE", flag] => {
                    filter.lock().unwrap().capture_until = if *flag == "1" {
                        Some(Instant::now() + Duration::from_secs(6))
                    } else {
                        None
                    };
                }
                _ => {}
            }
        }

        running.store(false, Ordering::SeqCst);
    }

    fn scan_and_spawn(
        running: &Arc<AtomicBool>,
        filter: &Arc<Mutex<FilterState>>,
        active_paths: &Arc<Mutex<HashSet<PathBuf>>>,
        stdout_lock: &Arc<Mutex<io::Stdout>>,
    ) {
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
            if active_paths.lock().unwrap().contains(&path) {
                continue;
            }
            let Ok(file) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };

            active_paths.lock().unwrap().insert(path.clone());
            let running_c = Arc::clone(running);
            let filter_c = Arc::clone(filter);
            let paths_c = Arc::clone(active_paths);
            let out_c = Arc::clone(stdout_lock);
            std::thread::spawn(move || {
                monitor_device(file, &path, &running_c, &filter_c, &out_c);
                let remaining = {
                    let mut guard = paths_c.lock().unwrap();
                    guard.remove(&path);
                    guard.len()
                };
                emit_line(&out_c, &format!("D {remaining}"));
            });
        }
    }

    fn monitor_device(
        mut file: std::fs::File,
        _path: &PathBuf,
        running: &Arc<AtomicBool>,
        filter: &Arc<Mutex<FilterState>>,
        stdout_lock: &Arc<Mutex<io::Stdout>>,
    ) {
        let event_size = std::mem::size_of::<RawInputEvent>();
        let mut buf = vec![0u8; event_size * 16];
        let mut abs_tracker = AbsButtonTracker::default();

        while running.load(Ordering::Relaxed) {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let count = n / event_size;
                    for i in 0..count {
                        let offset = i * event_size;
                        // SAFETY: RawInputEvent is #[repr(C)] POD matching Linux input_event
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
                                    emit_line(stdout_lock, &format!("W {label}"));
                                }
                                let should_forward_ptt = {
                                    let now = Instant::now();
                                    let mut st = filter.lock().unwrap();
                                    let capturing = st.is_capturing(now);
                                    if !capturing && st.capture_until.is_some() {
                                        st.capture_until = None;
                                    }
                                    capturing || st.ptt_codes.iter().any(|c| *c == Some(ev.code))
                                };
                                if should_forward_ptt {
                                    emit_line(
                                        stdout_lock,
                                        &format!("K {} {}", ev.code, if pressed { 1 } else { 0 }),
                                    );
                                }
                            }
                            EV_REL => {
                                if let Some(label) = map_linux_rel_code(ev.code) {
                                    emit_line(stdout_lock, &format!("A {label}"));
                                }
                            }
                            EV_ABS => {
                                if let Some(label) = map_linux_abs_code(ev.code) {
                                    if !(label == "DPad" && ev.value == 0) {
                                        emit_line(stdout_lock, &format!("A {label}"));
                                    }
                                }
                                for (vcode, pressed) in abs_tracker.on_abs(ev.code, ev.value) {
                                    let should_forward_ptt = {
                                        let now = Instant::now();
                                        let mut st = filter.lock().unwrap();
                                        let capturing = st.is_capturing(now);
                                        if !capturing && st.capture_until.is_some() {
                                            st.capture_until = None;
                                        }
                                        capturing || st.ptt_codes.iter().any(|c| *c == Some(vcode))
                                    };
                                    if should_forward_ptt {
                                        emit_line(
                                            stdout_lock,
                                            &format!("K {} {}", vcode, if pressed { 1 } else { 0 }),
                                        );
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }

    fn emit_line(stdout_lock: &Arc<Mutex<io::Stdout>>, line: &str) {
        let mut out = stdout_lock.lock().unwrap();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}
