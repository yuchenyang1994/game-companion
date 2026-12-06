use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;

use crate::client::{LlmClient, LlmStream};
use crate::types::{LlmRequest, LlmStreamEvent, ModelEndpoint, StopReason, TokenUsage};

#[derive(Debug, Clone)]
pub struct MockTurn {
    pub events: Vec<LlmStreamEvent>,
    pub delay_per_event: Duration,
}

impl MockTurn {
    pub fn text(chunks: Vec<&str>) -> Self {
        let mut events: Vec<LlmStreamEvent> = chunks
            .into_iter()
            .map(|c| LlmStreamEvent::TextDelta(c.to_string()))
            .collect();
        events.push(LlmStreamEvent::Usage(TokenUsage {
            input_tokens: 120,
            output_tokens: 32,
            total_tokens: 152,
        }));
        events.push(LlmStreamEvent::Done {
            stop_reason: StopReason::Completed,
        });
        Self {
            events,
            delay_per_event: Duration::ZERO,
        }
    }

    pub fn tool_call(id: &str, name: &str, arguments: serde_json::Value) -> Self {
        Self {
            events: vec![
                LlmStreamEvent::ToolCallComplete {
                    id: id.to_string(),
                    name: name.to_string(),
                    arguments,
                    thought_signatures: None,
                },
                LlmStreamEvent::Done {
                    stop_reason: StopReason::ToolUse,
                },
            ],
            delay_per_event: Duration::ZERO,
        }
    }

    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay_per_event = delay;
        self
    }
}

/// 确定性测试 / 无 API Key 兜底用 Mock LLM 客户端（同时记录收到的所有 LlmRequest 便于断言上下文压缩效果）
pub struct MockLlmClient {
    turns: Mutex<VecDeque<MockTurn>>,
    recorded_requests: Mutex<Vec<LlmRequest>>,
}

impl MockLlmClient {
    pub fn new(turns: Vec<MockTurn>) -> Self {
        Self {
            turns: Mutex::new(turns.into()),
            recorded_requests: Mutex::new(Vec::new()),
        }
    }

    /// 无 API Key 时的本地演示回退模式
    pub fn demo_fallback() -> Self {
        Self::new(Vec::new())
    }

    pub fn recorded_requests(&self) -> Vec<LlmRequest> {
        self.recorded_requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmClient for MockLlmClient {
    async fn stream_chat(
        &self,
        _endpoint: &ModelEndpoint,
        request: LlmRequest,
    ) -> Result<LlmStream> {
        let last_user_text = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == crate::Role::User)
            .map(|m| m.joined_text())
            .unwrap_or_default();

        self.recorded_requests.lock().unwrap().push(request);

        let next_turn = self.turns.lock().unwrap().pop_front().unwrap_or_else(|| {
            MockTurn::text(vec![
                "（当前未配置真实 VLM API Key，已自动启用本地 Mock 模式）",
                &format!("收到：{last_user_text}。配置环境变量 COMPANION_VLM_API_KEY 或切换到本地 Ollama 即可激活真实多模态大脑。"),
            ])
            .with_delay(Duration::from_millis(25))
        });

        let (tx, rx) = tokio::sync::mpsc::channel(32);
        tokio::spawn(async move {
            for evt in next_turn.events {
                if !next_turn.delay_per_event.is_zero() {
                    tokio::time::sleep(next_turn.delay_per_event).await;
                }
                if tx.send(Ok(evt)).await.is_err() {
                    break;
                }
            }
        });

        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        Ok(Box::pin(stream))
    }
}
