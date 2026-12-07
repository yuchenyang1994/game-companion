use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Chattiness, RunMode};

pub const DEFAULT_GAME_ID: &str = "default";
pub const GLOBAL_GAME_ID: &str = "global";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FsmState {
    #[default]
    Idle,
    Observing,
    CombatMuted,
    CutsceneMuted,
    Listening,
    Thinking,
    Speaking,
}

/// 游戏档案：底层只以不可变 id 为主键；display_name 可留空并由 AI 根据画面/对话自动生成
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameProfile {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub notes: String,
    pub last_played_at: DateTime<Utc>,
}

impl Default for GameProfile {
    fn default() -> Self {
        Self {
            id: DEFAULT_GAME_ID.to_string(),
            display_name: None,
            notes: String::new(),
            last_played_at: Utc::now(),
        }
    }
}

impl GameProfile {
    pub fn effective_name(&self) -> &str {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryEntry {
    pub id: String,
    pub game_id: String,
    /// 1 = L1 段落摘要；2 = L2 游戏滚动总览
    pub level: u8,
    pub content: String,
    pub source_count: u32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub game_id: String,
    pub title: String,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioInputDevice {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub timestamp: DateTime<Utc>,
    pub guide_markdown: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanionState {
    pub run_mode: RunMode,
    pub fsm_state: FsmState,
    pub agent_connected: bool,
    pub muted: bool,
    pub chattiness: Chattiness,
    pub active_game: GameProfile,
    pub games: Vec<GameProfile>,
    pub active_session_id: Option<String>,
    pub session_input_tokens: u64,
    pub session_output_tokens: u64,
    pub turn_id: u64,
    /// 当前游戏的 L2 滚动总览（由多条 L1 逐层向上合并）
    pub game_overview: Option<String>,
    /// 当前游戏的活跃 L1 段落摘要
    pub recent_summaries: Vec<SummaryEntry>,
    pub recent_messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<crate::VisionMetrics>,
    #[serde(default)]
    pub ptt_active: bool,
    #[serde(default)]
    pub vad_enabled: bool,
    #[serde(default)]
    pub ptt_config: crate::PttConfig,
    #[serde(default)]
    pub audio_input_devices: Vec<AudioInputDevice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_audio_input: Option<String>,
}

impl Default for CompanionState {
    fn default() -> Self {
        Self {
            run_mode: RunMode::All,
            fsm_state: FsmState::Idle,
            agent_connected: false,
            muted: false,
            chattiness: Chattiness::Normal,
            active_game: GameProfile::default(),
            games: vec![GameProfile::default()],
            active_session_id: None,
            session_input_tokens: 0,
            session_output_tokens: 0,
            turn_id: 0,
            game_overview: None,
            recent_summaries: Vec::new(),
            recent_messages: Vec::new(),
            vision: None,
            ptt_active: false,
            vad_enabled: false,
            ptt_config: crate::PttConfig::default(),
            audio_input_devices: Vec::new(),
            selected_audio_input: None,
        }
    }
}
