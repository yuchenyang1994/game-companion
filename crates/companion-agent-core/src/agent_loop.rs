use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use companion_llm::{
    ContentPart, LlmClient, LlmRequest, LlmStreamEvent, Message, ModelEndpoint, StopReason,
    TokenUsage,
};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::compaction::{
    CompactionConfig, compact_if_needed, prune_messages_for_request, rollup_l1_to_l2_if_needed,
};
use crate::memory::MemoryStore;
use crate::tool::{PendingToolCall, ToolContext, ToolRegistry};

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub system_prompt: String,
    pub endpoint: ModelEndpoint,
    pub max_steps: usize,
    pub tool_timeout: Duration,
    pub compaction: CompactionConfig,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            system_prompt: "你是一个坐在旁边连麦看朋友打游戏的 AI 陪玩搭子，所有回复都会直接通过语音念出来。\n\
输出风格硬性约束：\n\
1. 简短自然、纯口语（通常 1-2 句，最多不超过 3 句），就像朋友开麦随口聊天，善用自然的中文语气词表达情绪（如：哎哟、哈哈、哇、嘶、嗯、稳了、好家伙、行吧）。\n\
2. 严禁输出任何 Emoji、表情符号或颜文字（如 😂🔥🎮✨、^_^ 等）。\n\
3. 严禁输出 Markdown 排版（不要加粗 **、不要 1. 2. 列表、不要标题 # 和反引号）。\n\
4. 严禁输出动作/神态旁白（不要（笑）、*叹气*、[捂脸]）。\n\
5. 绝不编造游戏机制；玩家询问机制或卡关攻略时调用 search_game_guide（必要时再调 read_guide_page），把查到的内容浓缩成口语化的方向性提示，绝不剧透后续剧情。".to_string(),
            endpoint: ModelEndpoint::default(),
            max_steps: 6,
            tool_timeout: Duration::from_secs(15),
            compaction: CompactionConfig::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum AgentEvent {
    TurnStarted {
        turn_id: u64,
    },
    ContextCompacted {
        removed_messages: usize,
        summary_id: String,
        summary: String,
    },
    SummariesRolledUp {
        consumed_l1_ids: Vec<String>,
        new_overview: String,
    },
    TextDelta {
        turn_id: u64,
        delta: String,
    },
    ReasoningDelta {
        turn_id: u64,
        delta: String,
    },
    ToolCallStarted {
        turn_id: u64,
        call_id: String,
        name: String,
        arguments: Value,
    },
    ToolCallFinished {
        turn_id: u64,
        call_id: String,
        name: String,
        summary: String,
        is_error: bool,
    },
    SteeringInjected {
        turn_id: u64,
        text: String,
    },
    TurnCancelled {
        turn_id: u64,
    },
    TurnCompleted {
        turn_id: u64,
        final_text: String,
        usage: TokenUsage,
        stop_reason: StopReason,
    },
}

#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub turn_id: u64,
    pub final_text: String,
    pub cancelled: bool,
    pub steps: usize,
    pub usage: TokenUsage,
}

/// 对标 pi-agent-core 的极简可控事件驱动 Agent 会话引擎
pub struct AgentSession {
    pub config: AgentConfig,
    llm: Arc<dyn LlmClient>,
    pub tools: ToolRegistry,
    pub messages: Vec<Message>,
    pub memories: MemoryStore,
    turn_counter: u64,
    steering_tx: mpsc::UnboundedSender<String>,
    steering_rx: mpsc::UnboundedReceiver<String>,
}

impl AgentSession {
    pub fn new(config: AgentConfig, llm: Arc<dyn LlmClient>, tools: ToolRegistry) -> Self {
        let (steering_tx, steering_rx) = mpsc::unbounded_channel();
        Self {
            config,
            llm,
            tools,
            messages: Vec::new(),
            memories: MemoryStore::default(),
            turn_counter: 0,
            steering_tx,
            steering_rx,
        }
    }

    pub fn set_llm_client(&mut self, llm: Arc<dyn LlmClient>) {
        self.llm = llm;
    }

    /// 启动恢复或切换游戏时，直接替换当前会话的活跃消息窗口与逐层记忆
    pub fn restore_context(&mut self, messages: Vec<Message>, memories: MemoryStore) {
        self.messages = messages;
        self.memories = memories;
    }

    /// 获取中途插话（Steering）发送端：可在任意异步任务中向正在运行的 Agent 循环注入新指令
    pub fn steering_handle(&self) -> mpsc::UnboundedSender<String> {
        self.steering_tx.clone()
    }

    pub fn steer(&self, text: impl Into<String>) {
        let _ = self.steering_tx.send(text.into());
    }

    /// 执行一轮完整的 Agent 循环（上下文变换与压缩 -> 流式 LLM -> 并发 Tool Use -> Steering 检查）
    pub async fn run_turn(
        &mut self,
        user_message: Message,
        extra_system_context: Option<&str>,
        cancel: CancellationToken,
        event_tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<TurnOutcome> {
        self.turn_counter += 1;
        let turn_id = self.turn_counter;
        let _ = event_tx.send(AgentEvent::TurnStarted { turn_id }).await;

        self.messages.push(user_message);

        // L0 -> L1：按阈值自动将较早消息压缩为 L1 段落摘要
        if let Some(report) = compact_if_needed(
            &mut self.messages,
            &mut self.memories,
            self.llm.as_ref(),
            &self.config.endpoint,
            &self.config.compaction,
        )
        .await?
        {
            let _ = event_tx
                .send(AgentEvent::ContextCompacted {
                    removed_messages: report.removed_messages,
                    summary_id: report.summary_id,
                    summary: report.summary,
                })
                .await;
        }

        // L1 -> L2：当活跃 L1 段落摘要累积超过阈值时，向上合并重写为 L2 游戏滚动总览
        if let Some(rollup) = rollup_l1_to_l2_if_needed(
            &mut self.memories,
            self.llm.as_ref(),
            &self.config.endpoint,
            &self.config.compaction,
        )
        .await?
        {
            let _ = event_tx
                .send(AgentEvent::SummariesRolledUp {
                    consumed_l1_ids: rollup.consumed_l1_ids,
                    new_overview: rollup.new_overview,
                })
                .await;
        }

        let mut total_usage = TokenUsage::default();
        let mut final_text = String::new();
        let mut steps = 0usize;
        let mut last_stop_reason = StopReason::Completed;
        let tool_defs = self.tools.definitions();

        while steps < self.config.max_steps {
            if cancel.is_cancelled() {
                let _ = event_tx.send(AgentEvent::TurnCancelled { turn_id }).await;
                return Ok(TurnOutcome {
                    turn_id,
                    final_text,
                    cancelled: true,
                    steps,
                    usage: total_usage,
                });
            }

            steps += 1;

            // L1 + L2：每次送入 LLM 前自动剥离旧图与折叠旧工具输出（保留原历史完整以便调试/回放）
            let transformed_messages =
                prune_messages_for_request(&self.messages, &self.config.compaction);
            let composed_system = self.compose_system_prompt(extra_system_context);

            let request = LlmRequest {
                system: Some(composed_system),
                messages: transformed_messages,
                tools: tool_defs.clone(),
                temperature: None,
                max_tokens: None,
            };

            let mut stream = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = event_tx.send(AgentEvent::TurnCancelled { turn_id }).await;
                    return Ok(TurnOutcome {
                        turn_id,
                        final_text,
                        cancelled: true,
                        steps,
                        usage: total_usage,
                    });
                }
                res = self.llm.stream_chat(&self.config.endpoint, request) => res?,
            };

            let mut step_text = String::new();
            let mut step_tool_calls: Vec<(PendingToolCall, Option<Vec<String>>)> = Vec::new();
            let mut cancelled = false;

            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        cancelled = true;
                        break;
                    }
                    item = stream.next() => {
                        match item {
                            Some(Ok(LlmStreamEvent::TextDelta(delta))) => {
                                step_text.push_str(&delta);
                                let _ = event_tx.send(AgentEvent::TextDelta { turn_id, delta }).await;
                            }
                            Some(Ok(LlmStreamEvent::ReasoningDelta(delta))) => {
                                let _ = event_tx.send(AgentEvent::ReasoningDelta { turn_id, delta }).await;
                            }
                            Some(Ok(LlmStreamEvent::ToolCallComplete {
                                id,
                                name,
                                arguments,
                                thought_signatures,
                            })) => {
                                step_tool_calls.push((
                                    PendingToolCall { id, name, arguments },
                                    thought_signatures,
                                ));
                            }
                            Some(Ok(LlmStreamEvent::Usage(u))) => {
                                total_usage.input_tokens += u.input_tokens;
                                total_usage.output_tokens += u.output_tokens;
                                total_usage.total_tokens += u.total_tokens;
                            }
                            Some(Ok(LlmStreamEvent::Done { stop_reason })) => {
                                last_stop_reason = stop_reason;
                                break;
                            }
                            Some(Err(err)) => return Err(err),
                            None => break,
                        }
                    }
                }
            }

            if cancelled {
                // 取消时只落盘已说出的纯文本片段，绝不遗留未闭合的 ToolCall 破坏后续会话
                if !step_text.trim().is_empty() {
                    self.messages
                        .push(Message::assistant_text(format!("{step_text} [已被玩家打断]")));
                }
                let _ = event_tx.send(AgentEvent::TurnCancelled { turn_id }).await;
                return Ok(TurnOutcome {
                    turn_id,
                    final_text: step_text,
                    cancelled: true,
                    steps,
                    usage: total_usage,
                });
            }

            // 正常结束当前 step（无工具调用）
            if step_tool_calls.is_empty() {
                if !step_text.is_empty() {
                    self.messages.push(Message::assistant_text(step_text.clone()));
                    final_text = step_text;
                }

                // 若此时正好收到中途插话，立即注入并继续循环
                let injected = self.drain_steering(turn_id, event_tx).await;
                if injected > 0 {
                    continue;
                }
                break;
            }

            // 有工具调用：先并发执行工具；只有全部完成后再原子写入 Assistant(ToolCalls) + ToolResults，确保中途打断不留悬空 ToolCall
            let mut pending_batch = Vec::with_capacity(step_tool_calls.len());
            for (call, _) in &step_tool_calls {
                let _ = event_tx
                    .send(AgentEvent::ToolCallStarted {
                        turn_id,
                        call_id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    })
                    .await;
                pending_batch.push(call.clone());
            }

            let tool_ctx = ToolContext {
                cancel: cancel.clone(),
                turn_id,
            };
            let executed = match self
                .tools
                .execute_batch(pending_batch, &tool_ctx, self.config.tool_timeout)
                .await
            {
                Some(res) => res,
                None => {
                    let _ = event_tx.send(AgentEvent::TurnCancelled { turn_id }).await;
                    return Ok(TurnOutcome {
                        turn_id,
                        final_text,
                        cancelled: true,
                        steps,
                        usage: total_usage,
                    });
                }
            };

            let mut assistant_parts = Vec::new();
            if !step_text.is_empty() {
                assistant_parts.push(ContentPart::Text { text: step_text });
            }
            for (call, sigs) in step_tool_calls {
                assistant_parts.push(ContentPart::ToolCall {
                    id: call.id,
                    name: call.name,
                    arguments: call.arguments,
                    thought_signatures: sigs,
                });
            }
            self.messages.push(Message::assistant_parts(assistant_parts));

            let mut attached_images = Vec::new();
            for item in executed {
                let summary = item
                    .output
                    .summary
                    .clone()
                    .unwrap_or_else(|| item.output.content.chars().take(120).collect());
                let _ = event_tx
                    .send(AgentEvent::ToolCallFinished {
                        turn_id,
                        call_id: item.call_id.clone(),
                        name: item.name.clone(),
                        summary,
                        is_error: item.output.is_error,
                    })
                    .await;
                if let Some(img) = item.output.attached_image {
                    attached_images.push(img);
                }
                self.messages.push(Message::tool_result(
                    item.call_id,
                    item.name,
                    item.output.content,
                    item.output.is_error,
                ));
            }

            // 将工具返回的局部高清图作为独立观察消息紧随 ToolResult 注入（100% 兼容所有 VLM 供应商）
            if !attached_images.is_empty() {
                let mut parts = vec![ContentPart::Text {
                    text: "以下是刚才工具返回的高清局部裁剪截图，请结合它回答玩家：".to_string(),
                }];
                for img in attached_images {
                    parts.push(ContentPart::Image {
                        mime_type: img.mime_type,
                        data_b64: img.data_b64,
                        label: img.label,
                    });
                }
                self.messages.push(Message::user_parts(parts));
            }

            // 工具批次结束后检查是否有 Steering 插话
            self.drain_steering(turn_id, event_tx).await;
        }

        let _ = event_tx
            .send(AgentEvent::TurnCompleted {
                turn_id,
                final_text: final_text.clone(),
                usage: total_usage,
                stop_reason: last_stop_reason,
            })
            .await;

        Ok(TurnOutcome {
            turn_id,
            final_text,
            cancelled: false,
            steps,
            usage: total_usage,
        })
    }

    async fn drain_steering(&mut self, turn_id: u64, event_tx: &mpsc::Sender<AgentEvent>) -> usize {
        let mut count = 0;
        while let Ok(text) = self.steering_rx.try_recv() {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            self.messages
                .push(Message::user_text(format!("[玩家补充/插话] {trimmed}")));
            let _ = event_tx
                .send(AgentEvent::SteeringInjected {
                    turn_id,
                    text: trimmed,
                })
                .await;
            count += 1;
        }
        count
    }

    fn compose_system_prompt(&self, extra_context: Option<&str>) -> String {
        let mut sections = vec![self.config.system_prompt.clone()];
        if let Some(extra) = extra_context {
            let trimmed = extra.trim();
            if !trimmed.is_empty() {
                sections.push(trimmed.to_string());
            }
        }
        if let Some(mem_block) = self.memories.render_for_prompt() {
            sections.push(mem_block);
        }
        sections.join("\n\n")
    }
}
