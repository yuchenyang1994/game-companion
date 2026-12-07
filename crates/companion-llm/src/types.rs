use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 模型接入点配置：支持 genai 原生多供应商自动识别 + 自定义 OpenAI 兼容端点热覆盖
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelEndpoint {
    /// 模型标识，如:
    /// - "gemini-2.5-flash" / "openai::gpt-4o-mini" / "anthropic::claude-3-5-haiku-latest"
    /// - "deepseek::deepseek-chat" / "aliyun::qwen-vl-plus" / "ollama::qwen2.5vl:7b"
    pub model: String,
    /// 可选显式指定协议适配器（如 "openai", "gemini", "anthropic", "ollama", "deepseek", "aliyun", "qwen_cloud"）
    pub adapter: Option<String>,
    /// 可选自定义 Base URL（用于豆包 / OpenRouter / 中转站 / 局域网 vLLM·Ollama）
    pub base_url: Option<String>,
    /// API Key 所在的环境变量名（优先于默认环境变量）
    pub api_key_env: Option<String>,
    /// 可选直接明文传入的 API Key（仅建议运行期内存配置，不建议提交仓库）
    #[serde(skip_serializing)]
    pub api_key: Option<String>,
    /// 可选思考深度（"none" | "minimal" | "low" | "medium" | "high"）
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

impl Default for ModelEndpoint {
    fn default() -> Self {
        Self {
            model: "gemini-2.5-flash".to_string(),
            adapter: None,
            base_url: None,
            api_key_env: Some("COMPANION_VLM_API_KEY".to_string()),
            api_key: None,
            reasoning_effort: None,
        }
    }
}

impl ModelEndpoint {
    /// 解析当前端点是否配置了可用的认证信息（Ollama 本地模型无需 API Key）
    pub fn resolve_api_key(&self) -> Option<String> {
        if let Some(key) = &self.api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Some(env_name) = &self.api_key_env {
            if let Ok(val) = std::env::var(env_name) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    }

    pub fn is_local_no_auth(&self) -> bool {
        self.adapter
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("ollama"))
            || self.model.starts_with("ollama::")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    Image {
        mime_type: String,
        data_b64: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought_signatures: Option<Vec<String>>,
    },
    ToolResult {
        call_id: String,
        name: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<ContentPart>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            parts: vec![ContentPart::Text { text: text.into() }],
        }
    }

    pub fn user_parts(parts: Vec<ContentPart>) -> Self {
        Self {
            role: Role::User,
            parts,
        }
    }

    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            parts: vec![ContentPart::Text { text: text.into() }],
        }
    }

    pub fn assistant_parts(parts: Vec<ContentPart>) -> Self {
        Self {
            role: Role::Assistant,
            parts,
        }
    }

    pub fn tool_result(
        call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self {
            role: Role::Tool,
            parts: vec![ContentPart::ToolResult {
                call_id: call_id.into(),
                name: name.into(),
                content: content.into(),
                is_error,
            }],
        }
    }

    pub fn joined_text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn has_images(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, ContentPart::Image { .. }))
    }

    pub fn has_tool_calls(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, ContentPart::ToolCall { .. }))
    }

    pub fn has_tool_results(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, ContentPart::ToolResult { .. }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
}

#[derive(Debug, Clone, Default)]
pub struct LlmRequest {
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub total_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Completed,
    ToolUse,
    MaxTokens,
    ContentFilter,
    Cancelled,
    Other(String),
}

#[derive(Debug, Clone)]
pub enum LlmStreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallComplete {
        id: String,
        name: String,
        arguments: Value,
        thought_signatures: Option<Vec<String>>,
    },
    Usage(TokenUsage),
    Done {
        stop_reason: StopReason,
    },
}
