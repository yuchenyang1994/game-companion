use std::pin::Pin;

use anyhow::{Context, Result};
use async_trait::async_trait;
use futures_util::{Stream, StreamExt};
use genai::adapter::AdapterKind;
use genai::chat::{
    Binary, ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent,
    ContentPart as GenAiContentPart, MessageContent, ReasoningEffort,
    StopReason as GenAiStopReason, Tool as GenAiTool, ToolCall as GenAiToolCall,
    ToolResponse as GenAiToolResponse,
};
use genai::resolver::{AuthData, Endpoint};
use genai::{Client, ModelIden, ServiceTarget};

use crate::types::{
    ContentPart, LlmRequest, LlmStreamEvent, Message, ModelEndpoint, Role, StopReason, TokenUsage,
    ToolDefinition,
};

pub type LlmStream = Pin<Box<dyn Stream<Item = Result<LlmStreamEvent>> + Send>>;

/// 对标 pi-ai 的统一多供应商 LLM 客户端抽象
#[async_trait]
pub trait LlmClient: Send + Sync {
    async fn stream_chat(
        &self,
        endpoint: &ModelEndpoint,
        request: LlmRequest,
    ) -> Result<LlmStream>;
}

/// 基于 genai 0.7 的多供应商统一实现（覆盖 30+ 原生协议 + 任意自定义 OpenAI 兼容网关）
#[derive(Clone)]
pub struct GenAiClient {
    inner: Client,
}

impl GenAiClient {
    pub fn new() -> Result<Self> {
        let inner = Client::new().context("failed to initialize genai client")?;
        Ok(Self { inner })
    }

    async fn resolve_target(&self, endpoint: &ModelEndpoint) -> Result<ServiceTarget> {
        let adapter_override = endpoint
            .adapter
            .as_deref()
            .and_then(parse_adapter_kind);

        // 当用户显式配置了 base_url 时，直接构造 ServiceTarget 绕过默认端点映射
        if let Some(base_url) = endpoint
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let adapter = adapter_override.unwrap_or(AdapterKind::OpenAI);
            let normalized_url = ensure_trailing_slash(base_url);
            let auth = match endpoint.resolve_api_key() {
                Some(key) => AuthData::from_single(key),
                None if adapter == AdapterKind::Ollama => AuthData::None,
                None => match &endpoint.api_key_env {
                    Some(env_name) => AuthData::from_env(env_name.clone()),
                    None => AuthData::None,
                },
            };
            let clean_model = strip_namespace(&endpoint.model);
            return Ok(ServiceTarget {
                endpoint: Endpoint::from_owned(normalized_url),
                auth,
                model: ModelIden::new(adapter, clean_model),
            });
        }

        // 否则交由 genai 依据模型名/命名空间自动推断（如 gemini-2.5-flash / deepseek::deepseek-chat / ollama::...）
        let mut target = if let Some(adapter) = adapter_override {
            let model_iden = ModelIden::new(adapter, strip_namespace(&endpoint.model));
            self.inner
                .resolve_service_target(model_iden)
                .await
                .context("failed to resolve genai service target with explicit adapter")?
        } else {
            self.inner
                .resolve_service_target(endpoint.model.as_str())
                .await
                .context("failed to resolve genai service target from model name")?
        };

        if let Some(key) = endpoint.resolve_api_key() {
            target.auth = AuthData::from_single(key);
        }

        Ok(target)
    }
}

#[async_trait]
impl LlmClient for GenAiClient {
    async fn stream_chat(
        &self,
        endpoint: &ModelEndpoint,
        request: LlmRequest,
    ) -> Result<LlmStream> {
        let target = self.resolve_target(endpoint).await?;
        let chat_req = build_chat_request(request);

        let mut options = ChatOptions::default()
            .with_capture_usage(true)
            .with_capture_tool_calls(true);
        if let Some(effort) = endpoint
            .reasoning_effort
            .as_deref()
            .and_then(parse_reasoning_effort)
        {
            options = options.with_reasoning_effort(effort);
        }
        if let Some(temp) = request_temperature(&endpoint.model) {
            options = options.with_temperature(temp);
        }
        if let Some(temp) = chat_req.temperature {
            options = options.with_temperature(temp);
        }
        if let Some(max_tokens) = chat_req.max_tokens {
            options = options.with_max_tokens(max_tokens);
        }

        let stream_res = self
            .inner
            .exec_chat_stream(target, chat_req.request, Some(&options))
            .await
            .context("genai exec_chat_stream failed")?;

        let mut raw_stream = stream_res.stream;
        let output = async_stream_channel(move |tx| async move {
            let mut emitted_done = false;

            while let Some(item) = raw_stream.next().await {
                match item {
                    Ok(ChatStreamEvent::Chunk(chunk)) => {
                        if !chunk.content.is_empty()
                            && tx.send(Ok(LlmStreamEvent::TextDelta(chunk.content))).await.is_err()
                        {
                            return;
                        }
                    }
                    Ok(ChatStreamEvent::ReasoningChunk(chunk)) => {
                        if !chunk.content.is_empty()
                            && tx
                                .send(Ok(LlmStreamEvent::ReasoningDelta(chunk.content)))
                                .await
                                .is_err()
                        {
                            return;
                        }
                    }
                    Ok(ChatStreamEvent::End(end)) => {
                        if let Some(usage) = &end.captured_usage {
                            let input = usage.prompt_tokens.unwrap_or(0).max(0) as u32;
                            let output = usage.completion_tokens.unwrap_or(0).max(0) as u32;
                            let total = usage
                                .total_tokens
                                .unwrap_or((input + output) as i32)
                                .max(0) as u32;
                            let _ = tx
                                .send(Ok(LlmStreamEvent::Usage(TokenUsage {
                                    input_tokens: input,
                                    output_tokens: output,
                                    total_tokens: total,
                                })))
                                .await;
                        }

                        let mut has_tools = false;
                        if let Some(tool_calls) = end.captured_tool_calls() {
                            for tc in tool_calls {
                                has_tools = true;
                                if tx
                                    .send(Ok(LlmStreamEvent::ToolCallComplete {
                                        id: tc.call_id.clone(),
                                        name: tc.fn_name.clone(),
                                        arguments: tc.fn_arguments.clone(),
                                        thought_signatures: tc.thought_signatures.clone(),
                                    }))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            }
                        }

                        let stop_reason = match end.captured_stop_reason {
                            Some(GenAiStopReason::ToolCall(_)) => StopReason::ToolUse,
                            Some(GenAiStopReason::MaxTokens(_)) => StopReason::MaxTokens,
                            Some(GenAiStopReason::ContentFilter(_)) => StopReason::ContentFilter,
                            Some(GenAiStopReason::Completed(_)) => {
                                if has_tools {
                                    StopReason::ToolUse
                                } else {
                                    StopReason::Completed
                                }
                            }
                            Some(other) => StopReason::Other(other.raw().to_string()),
                            None => {
                                if has_tools {
                                    StopReason::ToolUse
                                } else {
                                    StopReason::Completed
                                }
                            }
                        };

                        let _ = tx.send(Ok(LlmStreamEvent::Done { stop_reason })).await;
                        emitted_done = true;
                        break;
                    }
                    Ok(
                        ChatStreamEvent::Start
                        | ChatStreamEvent::Heartbeat
                        | ChatStreamEvent::ToolCallChunk(_)
                        | ChatStreamEvent::ThoughtSignatureChunk(_),
                    ) => {
                        // ToolCall 完整体统一从 StreamEnd.captured_tool_calls() 提取，避免跨供应商分片拼接差异
                    }
                    Err(err) => {
                        let _ = tx.send(Err(anyhow::anyhow!("llm stream error: {err}"))).await;
                        return;
                    }
                }
            }

            if !emitted_done {
                let _ = tx
                    .send(Ok(LlmStreamEvent::Done {
                        stop_reason: StopReason::Completed,
                    }))
                    .await;
            }
        });

        Ok(output)
    }
}

struct BuiltChatRequest {
    request: ChatRequest,
    temperature: Option<f64>,
    max_tokens: Option<u32>,
}

fn build_chat_request(req: LlmRequest) -> BuiltChatRequest {
    let messages: Vec<ChatMessage> = req.messages.into_iter().map(convert_message).collect();
    let mut chat_req = ChatRequest::new(messages);
    if let Some(system) = req.system {
        chat_req = chat_req.with_system(system);
    }
    if !req.tools.is_empty() {
        let tools: Vec<GenAiTool> = req.tools.into_iter().map(convert_tool).collect();
        chat_req = chat_req.with_tools(tools);
    }
    BuiltChatRequest {
        request: chat_req,
        temperature: req.temperature,
        max_tokens: req.max_tokens,
    }
}

fn convert_tool(tool: ToolDefinition) -> GenAiTool {
    GenAiTool::new(tool.name)
        .with_description(tool.description)
        .with_schema(tool.parameters_schema)
}

fn convert_message(msg: Message) -> ChatMessage {
    let mut parts = Vec::with_capacity(msg.parts.len());

    for part in msg.parts {
        match part {
            ContentPart::Text { text } => {
                parts.push(GenAiContentPart::Text(text));
            }
            ContentPart::Image {
                mime_type,
                data_b64,
                label,
            } => {
                parts.push(GenAiContentPart::Binary(Binary::from_base64(
                    mime_type, data_b64, label,
                )));
            }
            ContentPart::ToolCall {
                id,
                name,
                arguments,
                thought_signatures,
            } => {
                parts.push(GenAiContentPart::ToolCall(GenAiToolCall {
                    call_id: id,
                    fn_name: name,
                    fn_arguments: arguments,
                    thought_signatures,
                }));
            }
            ContentPart::ToolResult {
                call_id,
                name,
                content,
                is_error,
            } => {
                let payload = if is_error {
                    format!("[TOOL_ERROR] {content}")
                } else {
                    content
                };
                // 显式保留 fn_name 以兼容 Gemini functionResponse.name 要求
                parts.push(GenAiContentPart::ToolResponse(
                    GenAiToolResponse::new(call_id, payload).with_fn_name(name),
                ));
            }
        }
    }

    let content = MessageContent::from_parts(parts);
    match msg.role {
        Role::System => ChatMessage::system(content),
        Role::User => ChatMessage::user(content),
        Role::Assistant => ChatMessage::assistant(content),
        Role::Tool => ChatMessage::tool(content),
    }
}

fn parse_reasoning_effort(raw: &str) -> Option<ReasoningEffort> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "none" | "zero" | "off" => Some(ReasoningEffort::Zero),
        "minimal" => Some(ReasoningEffort::Minimal),
        "low" => Some(ReasoningEffort::Low),
        "medium" => Some(ReasoningEffort::Medium),
        "high" => Some(ReasoningEffort::High),
        "xhigh" | "max" => Some(ReasoningEffort::Max),
        _ => None,
    }
}

fn parse_adapter_kind(name: &str) -> Option<AdapterKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "openai" | "openai_compat" | "openrouter" => Some(AdapterKind::OpenAI),
        "openai_resp" => Some(AdapterKind::OpenAIResp),
        "gemini" => Some(AdapterKind::Gemini),
        "gemini_ix" => Some(AdapterKind::GeminiIx),
        "anthropic" | "claude" => Some(AdapterKind::Anthropic),
        "deepseek" => Some(AdapterKind::DeepSeek),
        "aliyun" | "dashscope" => Some(AdapterKind::Aliyun),
        "qwen" | "qwen_cloud" => Some(AdapterKind::QwenCloud),
        "kimi" => Some(AdapterKind::Kimi),
        "moonshot" => Some(AdapterKind::Moonshot),
        "groq" => Some(AdapterKind::Groq),
        "xai" | "grok" => Some(AdapterKind::Xai),
        "mistral" => Some(AdapterKind::Mistral),
        "ollama" => Some(AdapterKind::Ollama),
        "vertex" => Some(AdapterKind::Vertex),
        _ => None,
    }
}

fn ensure_trailing_slash(url: &str) -> String {
    if url.ends_with('/') {
        url.to_string()
    } else {
        format!("{url}/")
    }
}

fn strip_namespace(model: &str) -> String {
    if let Some((_, rest)) = model.split_once("::") {
        rest.to_string()
    } else {
        model.to_string()
    }
}

fn request_temperature(_model: &str) -> Option<f64> {
    None
}

fn async_stream_channel<F, Fut>(producer: F) -> LlmStream
where
    F: FnOnce(tokio::sync::mpsc::Sender<Result<LlmStreamEvent>>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(producer(tx));
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Box::pin(stream)
}
