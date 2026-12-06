use std::time::{Duration, Instant};

use companion_protocol::{Chattiness, InputMetrics, LocalPaceState};

use crate::vision::signals::FrameSignals;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerDecision {
    pub reason: String,
    pub context_hint: String,
    pub desired_frames: usize,
}

#[derive(Debug, Clone)]
pub struct FsmSettings {
    pub chattiness: Chattiness,
    pub muted: bool,
    pub idle_heartbeat_secs: u64,
    pub afk_idle_secs: f32,
}

impl Default for FsmSettings {
    fn default() -> Self {
        Self {
            chattiness: Chattiness::Normal,
            muted: false,
            idle_heartbeat_secs: 180,
            afk_idle_secs: 90.0,
        }
    }
}

/// 画面 × 操作输入 2×2 物理节奏融合状态机（零平台依赖、不硬猜具体游戏语义）
pub struct FusionTriggerFsm {
    pub settings: FsmSettings,
    pub pace_state: LocalPaceState,
    high_motion_ticks: u32,
    high_input_ticks: u32,
    stagnation_anchor_dhash: Option<u64>,
    stagnation_since: Option<Instant>,
    last_trigger_at: Option<Instant>,
    last_combat_at: Option<Instant>,
    last_cutscene_at: Option<Instant>,
}

impl FusionTriggerFsm {
    pub fn new(settings: FsmSettings) -> Self {
        Self {
            settings,
            pace_state: LocalPaceState::Static,
            high_motion_ticks: 0,
            high_input_ticks: 0,
            stagnation_anchor_dhash: None,
            stagnation_since: None,
            last_trigger_at: None,
            last_combat_at: None,
            last_cutscene_at: None,
        }
    }

    pub fn stagnation_secs(&self, now: Instant) -> u32 {
        self.stagnation_since
            .map(|t| now.saturating_duration_since(t).as_secs() as u32)
            .unwrap_or(0)
    }

    /// 每次有新帧信号（默认 2 FPS）时调用，返回本帧是否应当编码高清关键帧以及是否触发主动观察
    pub fn tick(
        &mut self,
        now: Instant,
        signals: &FrameSignals,
        input: &InputMetrics,
    ) -> (bool, Option<TriggerDecision>) {
        let high_motion = signals.motion_score >= 0.085;
        let low_motion = signals.motion_score < 0.025;
        let scene_jump = signals.dhash_distance >= 18
            || signals.mean_luma < 0.06
            || signals.red_tint_ratio > 0.25;

        let high_input = input.available && input.events_per_sec >= 2.0;
        let some_input = input.available && input.events_per_sec >= 0.3;
        let is_afk = input.available && input.idle_secs >= self.settings.afk_idle_secs;

        if high_motion {
            self.high_motion_ticks = self.high_motion_ticks.saturating_add(1);
        } else {
            self.high_motion_ticks = 0;
        }
        if high_input {
            self.high_input_ticks = self.high_input_ticks.saturating_add(1);
        } else {
            self.high_input_ticks = 0;
        }

        // 更新停滞锚点（dHash 汉明距离 <= 6 视为仍在相似画面）
        match self.stagnation_anchor_dhash {
            Some(anchor) if (anchor ^ signals.dhash).count_ones() <= 6 && low_motion => {}
            _ => {
                self.stagnation_anchor_dhash = Some(signals.dhash);
                self.stagnation_since = Some(now);
            }
        }

        let prev_state = self.pace_state;

        // 2×2 物理节奏分类（输入不可用时平滑退化为纯视觉节奏）
        self.pace_state = if is_afk && low_motion {
            LocalPaceState::Afk
        } else if self.high_motion_ticks >= 4 {
            if input.available {
                if self.high_input_ticks >= 2 || some_input {
                    self.last_combat_at = Some(now);
                    LocalPaceState::CombatMuted
                } else {
                    self.last_cutscene_at = Some(now);
                    LocalPaceState::CutsceneMuted
                }
            } else {
                // 纯视觉降级：持续高动作统一视为高强度静音保护
                self.last_combat_at = Some(now);
                LocalPaceState::CombatMuted
            }
        } else if low_motion && some_input {
            LocalPaceState::MenuThinking
        } else if low_motion {
            LocalPaceState::Static
        } else {
            LocalPaceState::Active
        };

        // 激战、播片、或瞬间切场时以 2 FPS 编码留存高潮关键帧
        let encode_keyframe = matches!(
            self.pace_state,
            LocalPaceState::CombatMuted | LocalPaceState::CutsceneMuted
        ) || scene_jump;

        // 硬静音拦截：手动静音、激战中、播片中、或离席挂机一律不主动触发
        if self.settings.muted
            || matches!(
                self.pace_state,
                LocalPaceState::CombatMuted | LocalPaceState::CutsceneMuted | LocalPaceState::Afk
            )
        {
            return (encode_keyframe, None);
        }

        let cooldown = self.base_cooldown();
        let in_cooldown = self
            .last_trigger_at
            .is_some_and(|t| now.saturating_duration_since(t) < cooldown);
        if in_cooldown {
            return (encode_keyframe, None);
        }

        // 黄金窗口 1：刚从激战骤停（战后喘气 / 暴毙松手），3 帧讲清来龙去脉
        let just_left_combat = prev_state == LocalPaceState::CombatMuted
            || self
                .last_combat_at
                .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(4));
        if just_left_combat && (low_motion || scene_jump) && !high_input {
            self.last_combat_at = None;
            self.last_trigger_at = Some(now);
            let hint = if input.available {
                format!(
                    "激战骤停（操作从高强度回落至 {:.1}/s，画面帧差 {:.2}，亮度 {:.2}）",
                    input.events_per_sec, signals.motion_score, signals.mean_luma
                )
            } else {
                format!(
                    "高强度画面骤停（纯视觉模式，画面帧差 {:.2}，亮度 {:.2}）",
                    signals.motion_score, signals.mean_luma
                )
            };
            return (
                true,
                Some(TriggerDecision {
                    reason: "post_combat_drop".to_string(),
                    context_hint: hint,
                    desired_frames: 3,
                }),
            );
        }

        // 黄金窗口 2：刚看完过场播片 CG（画面切回游戏且零操作结束）
        let just_left_cutscene = prev_state == LocalPaceState::CutsceneMuted
            || self
                .last_cutscene_at
                .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(4));
        if just_left_cutscene && (low_motion || scene_jump) {
            self.last_cutscene_at = None;
            self.last_trigger_at = Some(now);
            return (
                true,
                Some(TriggerDecision {
                    reason: "post_cutscene".to_string(),
                    context_hint: format!(
                        "过场动画刚结束（播片期间低操作，当前帧差 {:.2}）",
                        signals.motion_score
                    ),
                    desired_frames: 2,
                }),
            );
        }

        // 窗口 3：画面长时间停滞（卡解谜 / 菜单配装纠结，非离席挂机）
        let stag_secs = self.stagnation_secs(now);
        if stag_secs >= 35 {
            self.stagnation_since = Some(now);
            self.last_trigger_at = Some(now);
            let hint = if self.pace_state == LocalPaceState::MenuThinking {
                format!(
                    "玩家持续有操作（{:.1}/s）但主画面已停滞 {stag_secs} 秒（可能在纠结配装/菜单/回合制思考）",
                    input.events_per_sec
                )
            } else {
                format!("画面结构相似且低动作已持续 {stag_secs} 秒（可能卡关或思考中）")
            };
            return (
                true,
                Some(TriggerDecision {
                    reason: "stagnation".to_string(),
                    context_hint: hint,
                    desired_frames: 2,
                }),
            );
        }

        // 窗口 4：冷场心跳（长时间未触发，且确认玩家未挂机）
        let heartbeat = Duration::from_secs(self.settings.idle_heartbeat_secs.max(30));
        let due_heartbeat = self
            .last_trigger_at
            .is_some_and(|t| now.saturating_duration_since(t) >= heartbeat);
        if due_heartbeat {
            self.last_trigger_at = Some(now);
            return (
                false,
                Some(TriggerDecision {
                    reason: "idle_heartbeat".to_string(),
                    context_hint: "冷场轻量巡检（1 帧低清图）".to_string(),
                    desired_frames: 1,
                }),
            );
        }

        (encode_keyframe, None)
    }

    fn base_cooldown(&self) -> Duration {
        match self.settings.chattiness {
            Chattiness::Quiet => Duration::from_secs(120),
            Chattiness::Normal => Duration::from_secs(45),
            Chattiness::Chatty => Duration::from_secs(20),
        }
    }
}
