use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    ChatMessage, Chattiness, CompanionState, FsmState, GameProfile, HotkeyBinding, PttConfig,
    SummaryEntry,
};

/// 屏幕局部裁剪区域（无需全局鼠标坐标，Wayland/Steam Deck/Windows 全平台通用）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CropRegion {
    #[default]
    Full,
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// 归一化坐标 [0.0..1.0]
    Custom { x: f32, y: f32, w: f32, h: f32 },
}

/// 本地 2x2 物理节奏状态（不硬猜具体游戏语义，仅描述物理节奏）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LocalPaceState {
    #[default]
    Static,
    Active,
    CombatMuted,
    CutsceneMuted,
    MenuThinking,
    Afk,
}

/// 近 N 秒（默认 10 秒）类屏幕键盘/手柄操作统计摘要（仅白名单游戏按键计数，绝不记录打字序列）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InputWindowSummary {
    pub window_secs: u32,
    /// 按秒统计的操作次数曲线（从旧到新，例如 [4, 7, 9, 8, 6, 10, 2, 0, 0, 0]）
    #[serde(default)]
    pub per_second_counts: Vec<u32>,
    /// 游戏白名单按键/摇杆/鼠标次数统计（如 WASD: 24, Space: 6, MouseL: 12, PadB: 5, LStick: 18）
    #[serde(default)]
    pub key_counts: BTreeMap<String, u32>,
}

impl InputWindowSummary {
    pub fn total_events(&self) -> u32 {
        self.per_second_counts.iter().sum()
    }

    /// 格式化为紧凑的 ~40-60 Token 文本，直接随截图喂给 VLM
    pub fn format_for_llm(&self) -> String {
        let mut pairs: Vec<(&String, &u32)> = self
            .key_counts
            .iter()
            .filter(|&(_, &c)| c > 0)
            .collect();
        pairs.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));

        let breakdown = if pairs.is_empty() {
            "无操作".to_string()
        } else {
            pairs
                .into_iter()
                .take(14)
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join(", ")
        };

        let curve: Vec<String> = self
            .per_second_counts
            .iter()
            .map(|c| c.to_string())
            .collect();

        format!(
            "[近{}秒操作统计(屏幕键盘/手柄摘要)]\n- 每秒节奏曲线(旧→新): [{}]\n- 按键/摇杆次数: {}",
            self.window_secs,
            curve.join(", "),
            breakdown
        )
    }
}

/// 零按键记录（Zero-Keylog）的输入活动指标与近 10 秒游戏操作统计
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InputMetrics {
    pub available: bool,
    pub device_count: u32,
    pub events_per_sec: f32,
    pub idle_secs: f32,
    pub status_hint: String,
    #[serde(default)]
    pub privileged_helper_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portal_shortcut_trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_summary: Option<InputWindowSummary>,
}

/// Agent 上报的实时视觉与输入遥测（供 UI 调试预览）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VisionMetrics {
    pub capturing: bool,
    pub backend: String,
    pub width: u32,
    pub height: u32,
    pub motion_score: f32,
    pub mean_luma: f32,
    pub red_tint_ratio: f32,
    pub stagnation_secs: u32,
    pub local_pace_state: LocalPaceState,
    pub input: InputMetrics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Agent -> Server over WebSocket (or in-process channel)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentToServer {
    Hello {
        agent_id: String,
        hostname: String,
        platform: String,
    },
    TriggerFrameBatch {
        reason: String,
        /// 物理节奏上下文提示（如"激战骤停：操作高->0，画面突变"）
        #[serde(default)]
        context_hint: String,
        /// 近 10 秒屏幕键盘/手柄操作统计（直接随截图发给 VLM 辅助判断）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_summary: Option<InputWindowSummary>,
        /// Base64-encoded JPEG frames (按触发场景动态选 1-3 帧)
        frames_b64: Vec<String>,
        captured_at: DateTime<Utc>,
    },
    HighResFrameResponse {
        request_id: String,
        frame_b64: Option<String>,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_summary: Option<InputWindowSummary>,
        error: Option<String>,
    },
    VisionStatus {
        metrics: VisionMetrics,
    },
    UserSpeechAudio {
        sample_rate: u32,
        /// "ptt" | "vad"
        #[serde(default)]
        source: String,
        /// Base64-encoded PCM16 mono audio slice from PTT or VAD
        pcm16_b64: String,
        frames_b64: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_summary: Option<InputWindowSummary>,
    },
    BargeIn {
        turn_id: u64,
    },
    /// 自定义键盘/手柄直接说话按键触发状态变化（按下开始听 / 松开结束）
    PttStateChanged {
        active: bool,
        trigger_label: String,
    },
    /// 录制快捷键完成后回传捕获到的单个键码与名称
    HotkeyCaptured {
        /// "keyboard" | "gamepad"
        target: String,
        binding: HotkeyBinding,
    },
    /// 上报本机可用麦克风输入设备列表与当前选中项
    AudioInputDevices {
        devices: Vec<crate::AudioInputDevice>,
        selected_device: Option<String>,
    },
    Heartbeat {
        timestamp: DateTime<Utc>,
    },
}

/// Server -> Agent over WebSocket
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerToAgent {
    PlayAudioChunk {
        turn_id: u64,
        sample_rate: u32,
        pcm16_b64: String,
        is_final: bool,
    },
    CancelPlayback {
        turn_id: u64,
    },
    SetCaptureEnabled {
        enabled: bool,
    },
    SetVadEnabled {
        enabled: bool,
    },
    RequestHighResFrame {
        request_id: String,
        region: CropRegion,
        max_width: u32,
    },
    UpdateAgentSettings {
        muted: bool,
        chattiness: Chattiness,
    },
    UpdatePttConfig {
        ptt: PttConfig,
    },
    /// 进入 5 秒单键录制模式，捕获用户按下的键盘/鼠标侧键或手柄键
    StartHotkeyCapture {
        /// "keyboard" | "gamepad"
        target: String,
    },
    /// 调起 Linux Wayland XDG Desktop Portal GlobalShortcuts 原生快捷键绑定窗（零权限）
    BindWaylandShortcut,
    /// 按需启停 Linux Polkit(pkexec) 临时只读键鼠统计辅助进程（免加 input 组、免注销）
    SetPrivilegedInputEnabled {
        enabled: bool,
    },
    /// 切换麦克风输入设备（None 表示跟随系统默认）
    SetAudioInputDevice {
        device_id: Option<String>,
    },
    /// 重新扫描本机可用麦克风设备
    RefreshAudioInputDevices,
}

/// UI (Tauri / Web / Decky) -> Server over WebSocket
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    SetMuted { muted: bool },
    SetChattiness { chattiness: Chattiness },
    SetCaptureEnabled { enabled: bool },
    SetVadEnabled { enabled: bool },
    UpdatePttConfig { ptt: PttConfig },
    StartHotkeyCapture { target: String },
    BindWaylandShortcut,
    SetPrivilegedInputEnabled { enabled: bool },
    SetAudioInputDevice { device_id: Option<String> },
    RefreshAudioInputDevices,
    SwitchGame { game_id: String },
    SendTextMessage { text: String },
    TriggerObservation,
    Interrupt,
}

/// Server -> UI (Tauri / Web / Decky) over WebSocket
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    StateSnapshot {
        state: CompanionState,
    },
    FsmChanged {
        fsm_state: FsmState,
    },
    GameChanged {
        game: GameProfile,
    },
    GamesUpdated {
        games: Vec<GameProfile>,
    },
    SummariesUpdated {
        game_overview: Option<String>,
        recent_summaries: Vec<SummaryEntry>,
    },
    VisionStatusUpdated {
        metrics: VisionMetrics,
    },
    PttStateUpdated {
        active: bool,
        trigger_label: String,
    },
    PttConfigUpdated {
        ptt: PttConfig,
    },
    HotkeyCaptured {
        target: String,
        binding: HotkeyBinding,
    },
    AudioInputDevicesUpdated {
        devices: Vec<crate::AudioInputDevice>,
        selected_device: Option<String>,
    },
    MessageAdded {
        message: ChatMessage,
    },
    MessageDelta {
        id: String,
        delta: String,
    },
    ToolCallStarted {
        name: String,
        arguments: serde_json::Value,
    },
    ToolCallFinished {
        name: String,
        summary: String,
        is_error: bool,
    },
    ContextCompacted {
        removed_messages: usize,
        summary: String,
    },
    Error {
        message: String,
    },
}
