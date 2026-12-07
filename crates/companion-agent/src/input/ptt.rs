use std::time::{Duration, Instant};

use companion_protocol::{HotkeyBinding, PttConfig, PttMode};

/// 将 Linux 手柄的 EV_ABS 扳机 (LT/RT) 与十字键 (HAT0X/HAT0Y) 转为虚拟按键按下/松开事件
#[derive(Debug, Default)]
pub struct AbsButtonTracker {
    lt_pressed: bool,
    rt_pressed: bool,
    hat_x: i32,
    hat_y: i32,
}

impl AbsButtonTracker {
    pub fn on_abs(&mut self, code: u16, value: i32) -> Vec<(u16, bool)> {
        let mut events = Vec::new();
        match code {
            // ABS_Z -> PadLT (0x138)
            2 => {
                if !self.lt_pressed && value >= 120 {
                    self.lt_pressed = true;
                    events.push((0x138, true));
                } else if self.lt_pressed && value <= 50 {
                    self.lt_pressed = false;
                    events.push((0x138, false));
                }
            }
            // ABS_RZ -> PadRT (0x139)
            5 => {
                if !self.rt_pressed && value >= 120 {
                    self.rt_pressed = true;
                    events.push((0x139, true));
                } else if self.rt_pressed && value <= 50 {
                    self.rt_pressed = false;
                    events.push((0x139, false));
                }
            }
            // ABS_HAT0X -> DPadLeft (0x222) / DPadRight (0x223)
            16 => {
                let dir = value.signum();
                if dir != self.hat_x {
                    if self.hat_x < 0 {
                        events.push((0x222, false));
                    } else if self.hat_x > 0 {
                        events.push((0x223, false));
                    }
                    if dir < 0 {
                        events.push((0x222, true));
                    } else if dir > 0 {
                        events.push((0x223, true));
                    }
                    self.hat_x = dir;
                }
            }
            // ABS_HAT0Y -> DPadUp (0x220) / DPadDown (0x221)
            17 => {
                let dir = value.signum();
                if dir != self.hat_y {
                    if self.hat_y < 0 {
                        events.push((0x220, false));
                    } else if self.hat_y > 0 {
                        events.push((0x221, false));
                    }
                    if dir < 0 {
                        events.push((0x220, true));
                    } else if dir > 0 {
                        events.push((0x221, true));
                    }
                    self.hat_y = dir;
                }
            }
            _ => {}
        }
        events
    }
}

pub fn is_gamepad_code(code: u16) -> bool {
    matches!(
        code,
        0x120..=0x13f | 0x220..=0x223 | 0x2c0..=0x2c9
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PttAction {
    StateChanged { active: bool, trigger_label: String },
    Captured { target: String, binding: HotkeyBinding },
}

/// 跨平台自定义“直接说话”按键状态机（支持键盘/鼠标侧键 + 手柄双绑定、Hold/Toggle 模式与 5 秒单键录制）
pub struct PttController {
    config: PttConfig,
    active: bool,
    capture_target: Option<(String, Instant)>,
}

impl PttController {
    pub fn new(config: PttConfig) -> Self {
        Self {
            config,
            active: false,
            capture_target: None,
        }
    }

    pub fn update_config(&mut self, config: PttConfig) {
        self.config = config;
        if !self.config.enabled {
            self.active = false;
        }
    }

    pub fn start_capture(&mut self, target: String, now: Instant) {
        self.capture_target = Some((target, now + Duration::from_secs(6)));
    }

    pub fn config(&self) -> &PttConfig {
        &self.config
    }

    pub fn is_capturing(&self, now: Instant) -> bool {
        self.capture_target
            .as_ref()
            .is_some_and(|(_, deadline)| now <= *deadline)
    }

    /// 处理来自 Wayland GlobalShortcuts Portal 的零权限全局快捷键激活/释放事件
    pub fn on_portal_shortcut_event(&mut self, pressed: bool, label: String) -> Option<PttAction> {
        if !self.config.enabled {
            return None;
        }
        match self.config.mode {
            PttMode::Hold => {
                if pressed && !self.active {
                    self.active = true;
                    return Some(PttAction::StateChanged {
                        active: true,
                        trigger_label: label,
                    });
                }
                if !pressed && self.active {
                    self.active = false;
                    return Some(PttAction::StateChanged {
                        active: false,
                        trigger_label: label,
                    });
                }
            }
            PttMode::Toggle => {
                if pressed {
                    self.active = !self.active;
                    return Some(PttAction::StateChanged {
                        active: self.active,
                        trigger_label: label,
                    });
                }
            }
        }
        None
    }

    /// 处理一次按键按下(pressed=true)或松开(pressed=false)
    pub fn on_linux_key_event(
        &mut self,
        code: u16,
        pressed: bool,
        now: Instant,
    ) -> Option<PttAction> {
        // 1. 若处于 6 秒单键录制模式，仅在按下瞬间捕获该键并立刻退出录制
        if let Some((target, deadline)) = self.capture_target.clone() {
            if now > deadline {
                self.capture_target = None;
            } else if pressed {
                // 忽略鼠标左/右键，防止点击界面按钮时误录成 MouseL / MouseR
                if code == 0x110 || code == 0x111 {
                    return None;
                }
                // 录制目标隔离：录手柄时忽略键盘/鼠标杂讯，录键鼠时忽略手柄键
                if target == "gamepad" && !is_gamepad_code(code) {
                    return None;
                }
                if target == "keyboard" && is_gamepad_code(code) {
                    return None;
                }
                self.capture_target = None;
                let label = linux_code_display_name(code);
                return Some(PttAction::Captured {
                    target,
                    binding: HotkeyBinding {
                        label,
                        linux_code: Some(code),
                    },
                });
            } else {
                return None;
            }
        }

        if !self.config.enabled {
            return None;
        }

        let matched_label = self.match_binding(code)?.to_string();

        match self.config.mode {
            PttMode::Hold => {
                if pressed && !self.active {
                    self.active = true;
                    return Some(PttAction::StateChanged {
                        active: true,
                        trigger_label: matched_label,
                    });
                }
                if !pressed && self.active {
                    self.active = false;
                    return Some(PttAction::StateChanged {
                        active: false,
                        trigger_label: matched_label,
                    });
                }
            }
            PttMode::Toggle => {
                if pressed {
                    self.active = !self.active;
                    return Some(PttAction::StateChanged {
                        active: self.active,
                        trigger_label: matched_label,
                    });
                }
            }
        }
        None
    }

    fn match_binding(&self, code: u16) -> Option<&str> {
        if let Some(kb) = &self.config.keyboard_key {
            if kb.linux_code == Some(code) {
                return Some(kb.label.as_str());
            }
        }
        if let Some(gp) = &self.config.gamepad_button {
            if gp.linux_code == Some(code) {
                return Some(gp.label.as_str());
            }
        }
        None
    }
}

/// 将 Linux evdev 键码转为人类可读名称（用于按键录制回显）
pub fn linux_code_display_name(code: u16) -> String {
    match code {
        1 => "Esc".into(),
        15 => "Tab".into(),
        29 => "LeftCtrl".into(),
        41 => "Grave(`)".into(),
        42 => "LeftShift".into(),
        46 => "C".into(),
        47 => "V".into(),
        48 => "B".into(),
        54 => "RightShift".into(),
        56 => "LeftAlt".into(),
        57 => "Space".into(),
        58 => "CapsLock".into(),
        59 => "F1".into(),
        60 => "F2".into(),
        61 => "F3".into(),
        62 => "F4".into(),
        63 => "F5".into(),
        64 => "F6".into(),
        65 => "F7".into(),
        66 => "F8".into(),
        67 => "F9".into(),
        68 => "F10".into(),
        87 => "F11".into(),
        88 => "F12".into(),
        97 => "RightCtrl".into(),
        100 => "RightAlt".into(),
        0x110 => "MouseL".into(),
        0x111 => "MouseR".into(),
        0x112 => "MouseMid".into(),
        0x113 => "MouseSide1".into(),
        0x114 => "MouseSide2".into(),
        0x115 => "MouseForward".into(),
        0x116 => "MouseBack".into(),
        0x117 => "MouseTask".into(),
        0x130 => "PadA".into(),
        0x131 => "PadB".into(),
        0x133 => "PadX".into(),
        0x134 => "PadY".into(),
        0x136 => "PadLB".into(),
        0x137 => "PadRB".into(),
        0x138 => "PadLT".into(),
        0x139 => "PadRT".into(),
        0x13a => "PadSelect".into(),
        0x13b => "PadStart".into(),
        0x13c => "PadGuide".into(),
        0x13d => "L3".into(),
        0x13e => "R3".into(),
        0x220 => "DPadUp".into(),
        0x221 => "DPadDown".into(),
        0x222 => "DPadLeft".into(),
        0x223 => "DPadRight".into(),
        0x2c0 => "BackPaddle1".into(),
        0x2c1 => "BackPaddle2".into(),
        0x2c2 => "BackPaddle3".into(),
        0x2c3 => "BackPaddle4".into(),
        0x120..=0x12f => format!("JoyBtn{}", code - 0x120 + 1),
        other => format!("Key({other})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_and_toggle_work_for_both_keyboard_and_gamepad() {
        let t0 = Instant::now();
        let mut ptt = PttController::new(PttConfig::default());

        // 默认键盘键 RightAlt (100) Hold 模式
        assert_eq!(
            ptt.on_linux_key_event(100, true, t0),
            Some(PttAction::StateChanged {
                active: true,
                trigger_label: "RightAlt".into()
            })
        );
        assert_eq!(
            ptt.on_linux_key_event(100, false, t0),
            Some(PttAction::StateChanged {
                active: false,
                trigger_label: "RightAlt".into()
            })
        );

        // 切 Toggle 模式测手柄 Select (0x13a)
        let mut cfg = PttConfig::default();
        cfg.mode = PttMode::Toggle;
        ptt.update_config(cfg);

        assert_eq!(
            ptt.on_linux_key_event(0x13a, true, t0),
            Some(PttAction::StateChanged {
                active: true,
                trigger_label: "PadSelect".into()
            })
        );
        assert_eq!(ptt.on_linux_key_event(0x13a, false, t0), None);
        assert_eq!(
            ptt.on_linux_key_event(0x13a, true, t0),
            Some(PttAction::StateChanged {
                active: false,
                trigger_label: "PadSelect".into()
            })
        );
    }

    #[test]
    fn hotkey_capture_records_arbitrary_paddle_or_key_once() {
        let t0 = Instant::now();
        let mut ptt = PttController::new(PttConfig::default());
        ptt.start_capture("gamepad".into(), t0);

        let captured = ptt.on_linux_key_event(0x13d, true, t0 + Duration::from_secs(1));
        assert_eq!(
            captured,
            Some(PttAction::Captured {
                target: "gamepad".into(),
                binding: HotkeyBinding {
                    label: "L3".into(),
                    linux_code: Some(0x13d),
                }
            })
        );
        // 录完立刻退出录制态
        assert_eq!(ptt.on_linux_key_event(0x13d, true, t0 + Duration::from_secs(2)), None);
    }

    #[test]
    fn abs_button_tracker_handles_xbox_triggers_and_dpad() {
        let mut tracker = AbsButtonTracker::default();
        assert_eq!(tracker.on_abs(2, 200), vec![(0x138, true)]);
        assert_eq!(tracker.on_abs(2, 255), vec![]);
        assert_eq!(tracker.on_abs(2, 10), vec![(0x138, false)]);

        assert_eq!(tracker.on_abs(17, -1), vec![(0x220, true)]);
        assert_eq!(tracker.on_abs(17, 0), vec![(0x220, false)]);
        assert_eq!(tracker.on_abs(16, 1), vec![(0x223, true)]);
        assert_eq!(tracker.on_abs(16, -1), vec![(0x223, false), (0x222, true)]);
    }

    #[test]
    fn gamepad_capture_ignores_keyboard_and_accepts_dpad() {
        let t0 = Instant::now();
        let mut ptt = PttController::new(PttConfig::default());
        ptt.start_capture("gamepad".into(), t0);

        assert_eq!(ptt.on_linux_key_event(100, true, t0), None);
        assert_eq!(
            ptt.on_linux_key_event(0x220, true, t0),
            Some(PttAction::Captured {
                target: "gamepad".into(),
                binding: HotkeyBinding {
                    label: "DPadUp".into(),
                    linux_code: Some(0x220),
                }
            })
        );
    }
}
