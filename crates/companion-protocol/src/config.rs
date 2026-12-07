use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    #[default]
    All,
    Agent,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Chattiness {
    Quiet,
    #[default]
    Normal,
    Chatty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub mode: RunMode,
    pub server: ServerConfig,
    pub agent: AgentConfig,
    pub providers: ProvidersConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mode: RunMode::All,
            server: ServerConfig::default(),
            agent: AgentConfig::default(),
            providers: ProvidersConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub static_dir: Option<String>,
    /// 可选覆盖数据目录（优先级次于 --db-path；兼容 Docker / NAS 挂载如 /data）
    pub data_dir: Option<String>,
    /// 可选直接指定 SQLite 数据库文件路径
    pub db_path: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:38420".to_string(),
            static_dir: None,
            data_dir: None,
            db_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionConfig {
    /// "auto" | "portal_pipewire" | "gamescope_pipewire" | "folder_replay" | "disabled"
    pub capture_backend: String,
    /// 信号采样 FPS（默认 2 FPS）
    pub signal_fps: u32,
    /// 本地环形缓冲保留秒数（默认 12 秒）
    pub buffer_seconds: u32,
    /// 冷场心跳间隔秒数（默认 180 秒）
    pub idle_heartbeat_secs: u32,
    /// 离线回放截图目录（capture_backend = "folder_replay" 时生效）
    pub replay_dir: Option<String>,
    /// 启动时是否自动开始抓屏（默认 false，通过 UI 按钮显式触发）
    pub auto_start_capture: bool,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            capture_backend: "auto".to_string(),
            signal_fps: 2,
            buffer_seconds: 12,
            idle_heartbeat_secs: 180,
            replay_dir: None,
            auto_start_capture: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InputMonitorConfig {
    /// 是否启用只读操作节奏统计（绝不记录键码内容，无权限自动降级纯视觉）
    pub enabled: bool,
    /// 超过该秒数零输入视为离席挂机
    pub afk_idle_secs: u32,
}

impl Default for InputMonitorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            afk_idle_secs: 90,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PttMode {
    /// 按住说话，松开结束（推荐，类似 Discord / 团队语音）
    #[default]
    Hold,
    /// 按一下开始听，再按一下结束
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    /// 逻辑显示名称（如 "RightAlt", "F8", "MouseSide", "PadSelect", "L3", "R3"）
    pub label: String,
    /// Linux evdev 键码（支持任意键盘键、鼠标侧键与手柄/Steam Deck 背键）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux_code: Option<u16>,
}

/// 自定义“直接对我说”按键配置（同时支持键盘/鼠标 + 手柄双绑定）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PttConfig {
    pub enabled: bool,
    pub mode: PttMode,
    pub keyboard_key: Option<HotkeyBinding>,
    pub gamepad_button: Option<HotkeyBinding>,
}

impl Default for PttConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: PttMode::Hold,
            keyboard_key: Some(HotkeyBinding {
                label: "RightAlt".to_string(),
                linux_code: Some(100), // KEY_RIGHTALT
            }),
            gamepad_button: Some(HotkeyBinding {
                label: "PadSelect".to_string(),
                linux_code: Some(0x13a), // BTN_SELECT
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub server_url: String,
    pub enable_aec: bool,
    pub chattiness: Chattiness,
    pub vision: VisionConfig,
    pub input: InputMonitorConfig,
    pub ptt: PttConfig,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            server_url: "ws://127.0.0.1:38420/ws/agent".to_string(),
            enable_aec: true,
            chattiness: Chattiness::Normal,
            vision: VisionConfig::default(),
            input: InputMonitorConfig::default(),
            ptt: PttConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProvidersConfig {
    pub stt: SttConfig,
    pub tts: TtsConfig,
    pub vlm: VlmConfig,
    pub search: SearchConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SttConfig {
    pub kind: String,
    pub model_dir: Option<String>,
    pub cloud_model: Option<String>,
    pub endpoint: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub num_threads: usize,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            kind: "local_sherpa".to_string(),
            model_dir: Some("~/.local/share/game-companion/models/sense-voice-int8".to_string()),
            cloud_model: None,
            endpoint: None,
            api_key_env: None,
            api_key: None,
            num_threads: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TtsConfig {
    pub kind: String,
    pub model_dir: Option<String>,
    pub cloud_model: Option<String>,
    pub voice: Option<String>,
    pub speed: f32,
    pub endpoint: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub num_threads: usize,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            kind: "local_sherpa".to_string(),
            model_dir: Some("~/.local/share/game-companion/models/matcha-icefall-zh-en".to_string()),
            cloud_model: None,
            voice: None,
            speed: 1.25,
            endpoint: None,
            api_key_env: None,
            api_key: None,
            num_threads: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VlmConfig {
    /// 可选前端供应商预设 ID（如 "gemini", "openai", "anthropic", "opencode_go", "kimi", "minimax", "glm" 等）
    pub provider: Option<String>,
    /// genai 模型名或命名空间（如 "gemini-2.5-flash", "deepseek::deepseek-chat", "ollama::qwen2.5vl:7b"）
    pub model: String,
    /// 可选显式协议适配器（openai / gemini / anthropic / deepseek / aliyun / ollama 等）
    pub adapter: Option<String>,
    /// 可选自定义 Base URL（OpenAI 兼容网关 / 局域网 Ollama·vLLM）
    pub base_url: Option<String>,
    /// API Key 对应的环境变量名（当 SQLite 未保存明文 Key 时作为回退）
    pub api_key_env: Option<String>,
    /// 持久化在本地 SQLite (0600) 中的 API Key（非空时优先生效）
    pub api_key: Option<String>,
    /// 可选思考深度（"none" | "minimal" | "low" | "medium" | "high" | None=模型默认）
    pub reasoning_effort: Option<String>,
    /// 可选独立摘要压缩模型
    pub compaction_model: Option<String>,
    /// 保留最近 N 轮真实图片，旧轮图片自动剥离为文字占位
    pub keep_recent_image_turns: usize,
    /// 触发 L0->L1 自动摘要压缩的消息数阈值
    pub max_messages_before_compact: usize,
    /// 触发 L1->L2 向上合并的活跃 L1 摘要阈值
    pub max_l1_summaries_before_rollup: usize,
}

impl Default for VlmConfig {
    fn default() -> Self {
        Self {
            provider: Some("gemini".to_string()),
            model: "gemini-2.5-flash".to_string(),
            adapter: None,
            base_url: None,
            api_key_env: Some("COMPANION_VLM_API_KEY".to_string()),
            api_key: None,
            reasoning_effort: None,
            compaction_model: None,
            keep_recent_image_turns: 1,
            max_messages_before_compact: 16,
            max_l1_summaries_before_rollup: 6,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchConfig {
    pub kind: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            kind: "disabled".to_string(),
            base_url: None,
            api_key_env: None,
            api_key: None,
        }
    }
}

/// API Key 来源状态（对外脱敏展示）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretStatus {
    pub has_key: bool,
    /// "sqlite" | "env" | "none"
    pub source: String,
    pub masked: Option<String>,
}

impl SecretStatus {
    pub fn inspect(stored_key: Option<&str>, env_name: Option<&str>) -> Self {
        if let Some(k) = stored_key.map(str::trim).filter(|s| !s.is_empty()) {
            return Self {
                has_key: true,
                source: "sqlite".to_string(),
                masked: Some(mask_secret(k)),
            };
        }
        if let Some(name) = env_name.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(val) = std::env::var(name) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Self {
                        has_key: true,
                        source: "env".to_string(),
                        masked: Some(mask_secret(trimmed)),
                    };
                }
            }
        }
        Self {
            has_key: false,
            source: "none".to_string(),
            masked: None,
        }
    }
}

pub fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let prefix: String = chars[..3].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}****{suffix}")
}

/// 脱敏后的配置响应（严禁通过 GET /api/config 返回明文 API Key）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedAppConfig {
    pub mode: RunMode,
    pub server: ServerConfig,
    pub agent: AgentConfig,
    pub providers: RedactedProvidersConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedProvidersConfig {
    pub stt: RedactedSttConfig,
    pub tts: RedactedTtsConfig,
    pub vlm: RedactedVlmConfig,
    pub search: RedactedSearchConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedSttConfig {
    pub kind: String,
    pub model_dir: Option<String>,
    pub cloud_model: Option<String>,
    pub endpoint: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key_status: SecretStatus,
    pub num_threads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedTtsConfig {
    pub kind: String,
    pub model_dir: Option<String>,
    pub cloud_model: Option<String>,
    pub voice: Option<String>,
    pub speed: f32,
    pub endpoint: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key_status: SecretStatus,
    pub num_threads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedVlmConfig {
    pub provider: Option<String>,
    pub model: String,
    pub adapter: Option<String>,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key_status: SecretStatus,
    pub reasoning_effort: Option<String>,
    pub compaction_model: Option<String>,
    pub keep_recent_image_turns: usize,
    pub max_messages_before_compact: usize,
    pub max_l1_summaries_before_rollup: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactedSearchConfig {
    pub kind: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key_status: SecretStatus,
}

impl AppConfig {
    pub fn redacted(&self) -> RedactedAppConfig {
        RedactedAppConfig {
            mode: self.mode,
            server: self.server.clone(),
            agent: self.agent.clone(),
            providers: RedactedProvidersConfig {
                stt: RedactedSttConfig {
                    kind: self.providers.stt.kind.clone(),
                    model_dir: self.providers.stt.model_dir.clone(),
                    cloud_model: self.providers.stt.cloud_model.clone(),
                    endpoint: self.providers.stt.endpoint.clone(),
                    api_key_env: self.providers.stt.api_key_env.clone(),
                    api_key_status: SecretStatus::inspect(
                        self.providers.stt.api_key.as_deref(),
                        self.providers.stt.api_key_env.as_deref(),
                    ),
                    num_threads: self.providers.stt.num_threads,
                },
                tts: RedactedTtsConfig {
                    kind: self.providers.tts.kind.clone(),
                    model_dir: self.providers.tts.model_dir.clone(),
                    cloud_model: self.providers.tts.cloud_model.clone(),
                    voice: self.providers.tts.voice.clone(),
                    speed: self.providers.tts.speed,
                    endpoint: self.providers.tts.endpoint.clone(),
                    api_key_env: self.providers.tts.api_key_env.clone(),
                    api_key_status: SecretStatus::inspect(
                        self.providers.tts.api_key.as_deref(),
                        self.providers.tts.api_key_env.as_deref(),
                    ),
                    num_threads: self.providers.tts.num_threads,
                },
                vlm: RedactedVlmConfig {
                    provider: self.providers.vlm.provider.clone(),
                    model: self.providers.vlm.model.clone(),
                    adapter: self.providers.vlm.adapter.clone(),
                    base_url: self.providers.vlm.base_url.clone(),
                    api_key_env: self.providers.vlm.api_key_env.clone(),
                    api_key_status: SecretStatus::inspect(
                        self.providers.vlm.api_key.as_deref(),
                        self.providers.vlm.api_key_env.as_deref(),
                    ),
                    reasoning_effort: self.providers.vlm.reasoning_effort.clone(),
                    compaction_model: self.providers.vlm.compaction_model.clone(),
                    keep_recent_image_turns: self.providers.vlm.keep_recent_image_turns,
                    max_messages_before_compact: self.providers.vlm.max_messages_before_compact,
                    max_l1_summaries_before_rollup: self.providers.vlm.max_l1_summaries_before_rollup,
                },
                search: RedactedSearchConfig {
                    kind: self.providers.search.kind.clone(),
                    base_url: self.providers.search.base_url.clone(),
                    api_key_env: self.providers.search.api_key_env.clone(),
                    api_key_status: SecretStatus::inspect(
                        self.providers.search.api_key.as_deref(),
                        self.providers.search.api_key_env.as_deref(),
                    ),
                },
            },
        }
    }
}
