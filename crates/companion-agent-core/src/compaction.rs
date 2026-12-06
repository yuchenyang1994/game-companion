use anyhow::Result;
use companion_llm::{ContentPart, LlmClient, LlmRequest, LlmStreamEvent, Message, ModelEndpoint, Role};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::memory::MemoryStore;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionConfig {
    /// 仅保留最近 N 条含图消息的真实图片字节，其余历史图片剥离为文字占位（默认 1，极大省 Token）
    pub keep_recent_image_turns: usize,
    /// 保留最近 N 条 ToolResult 的完整输出，更早的折叠截断
    pub keep_recent_full_tool_results: usize,
    /// 被折叠的历史 ToolResult 最大保留字符数
    pub tool_result_max_chars: usize,
    /// 触发 L3 自动 LLM 摘要压缩的消息条数阈值
    pub max_messages_before_compact: usize,
    /// 触发 L3 自动 LLM 摘要压缩的估算 Token 阈值
    pub max_estimated_tokens_before_compact: usize,
    /// 压缩后至少保留的近期消息条数
    pub keep_recent_messages_after_compact: usize,
    /// 活跃 L1 摘要超过此条数后触发 L1->L2 向上合并总览
    pub max_l1_summaries_before_rollup: usize,
    /// L1->L2 向上合并后保留的最新 L1 摘要条数
    pub keep_recent_l1_after_rollup: usize,
    /// 可选使用更廉价的独立小模型执行摘要压缩
    pub compaction_endpoint: Option<ModelEndpoint>,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            keep_recent_image_turns: 1,
            keep_recent_full_tool_results: 2,
            tool_result_max_chars: 300,
            max_messages_before_compact: 16,
            max_estimated_tokens_before_compact: 6_000,
            keep_recent_messages_after_compact: 6,
            max_l1_summaries_before_rollup: 6,
            keep_recent_l1_after_rollup: 2,
            compaction_endpoint: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompactionReport {
    pub removed_messages: usize,
    pub summary_id: String,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct RollupReport {
    pub consumed_l1_ids: Vec<String>,
    pub new_overview: String,
}

/// 快速启发式 Token 估算（CJK 偏保守按 1 字符 ≈ 1.2 token，ASCII 按 4 字节 ≈ 1 token，图片按 300 token）
pub fn estimate_tokens(messages: &[Message]) -> usize {
    let mut total = 0usize;
    for msg in messages {
        total += 6;
        for part in &msg.parts {
            match part {
                ContentPart::Text { text } => total += estimate_str_tokens(text),
                ContentPart::Image { .. } => total += 300,
                ContentPart::ToolCall {
                    name, arguments, ..
                } => {
                    total += estimate_str_tokens(name)
                        + estimate_str_tokens(&arguments.to_string())
                        + 12;
                }
                ContentPart::ToolResult { name, content, .. } => {
                    total += estimate_str_tokens(name) + estimate_str_tokens(content) + 12;
                }
            }
        }
    }
    total
}

fn estimate_str_tokens(s: &str) -> usize {
    let mut ascii_bytes = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in s.chars() {
        if ch.is_ascii() {
            ascii_bytes += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    ascii_bytes.div_ceil(4) + non_ascii_chars + (non_ascii_chars / 5)
}

/// L1 历史图片剥离 + L2 旧工具输出折叠（零成本、纯内存变换，不破坏原始历史）
pub fn prune_messages_for_request(messages: &[Message], cfg: &CompactionConfig) -> Vec<Message> {
    let image_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| m.has_images().then_some(idx))
        .collect();
    let keep_image_from = if image_indices.len() > cfg.keep_recent_image_turns {
        image_indices[image_indices.len() - cfg.keep_recent_image_turns]
    } else {
        0
    };

    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| m.has_tool_results().then_some(idx))
        .collect();
    let keep_tool_from = if tool_indices.len() > cfg.keep_recent_full_tool_results {
        tool_indices[tool_indices.len() - cfg.keep_recent_full_tool_results]
    } else {
        0
    };

    messages
        .iter()
        .enumerate()
        .map(|(idx, msg)| {
            let prune_images = idx < keep_image_from && msg.has_images();
            let prune_tools = idx < keep_tool_from && msg.has_tool_results();
            if !prune_images && !prune_tools {
                return msg.clone();
            }

            let new_parts = msg
                .parts
                .iter()
                .map(|part| match part {
                    ContentPart::Image { label, .. } if prune_images => {
                        let tag = label.as_deref().unwrap_or("游戏画面");
                        ContentPart::Text {
                            text: format!("[历史截图已省略：{tag}]"),
                        }
                    }
                    ContentPart::ToolResult {
                        call_id,
                        name,
                        content,
                        is_error,
                    } if prune_tools => ContentPart::ToolResult {
                        call_id: call_id.clone(),
                        name: name.clone(),
                        content: truncate_chars(content, cfg.tool_result_max_chars),
                        is_error: *is_error,
                    },
                    other => other.clone(),
                })
                .collect();

            Message {
                role: msg.role,
                parts: new_parts,
            }
        })
        .collect()
}

/// L3 滚动自动摘要压缩：超阈值时将较旧对话压缩写入 EpisodicMemory，保证保留区间边界干净不拆散 ToolCall/ToolResult
pub async fn compact_if_needed(
    messages: &mut Vec<Message>,
    memories: &mut MemoryStore,
    llm: &dyn LlmClient,
    fallback_endpoint: &ModelEndpoint,
    cfg: &CompactionConfig,
) -> Result<Option<CompactionReport>> {
    let estimated = estimate_tokens(messages);
    let needs_compact = messages.len() > cfg.max_messages_before_compact
        || estimated > cfg.max_estimated_tokens_before_compact;
    if !needs_compact {
        return Ok(None);
    }

    let split_idx = find_safe_split_index(messages, cfg.keep_recent_messages_after_compact);
    if split_idx == 0 {
        return Ok(None);
    }

    let to_summarize = &messages[..split_idx];
    let transcript = format_transcript_for_summary(to_summarize);
    let endpoint = cfg
        .compaction_endpoint
        .as_ref()
        .unwrap_or(fallback_endpoint);

    let req = LlmRequest {
        system: Some(
            "你是游戏陪玩助手的记忆压缩器。请将以下较早的游戏对话与事件压缩为 1-3 句极简中文事实摘要（包含游戏进度、遇到的 Boss/卡关点、玩家偏好或已查过的攻略结论），严禁编造，总字数控制在 120 字以内。"
                .to_string(),
        ),
        messages: vec![Message::user_text(transcript)],
        tools: Vec::new(),
        temperature: Some(0.2),
        max_tokens: Some(256),
    };

    let mut stream = llm.stream_chat(endpoint, req).await?;
    let mut summary = String::new();
    while let Some(item) = stream.next().await {
        if let Ok(LlmStreamEvent::TextDelta(delta)) = item {
            summary.push_str(&delta);
        }
    }

    let clean_summary = summary.trim().to_string();
    let final_summary = if clean_summary.is_empty() {
        format!("已自动归档 {split_idx} 条较早对话记录")
    } else {
        clean_summary
    };

    let entry = memories.push_episodic(final_summary.clone(), false);
    messages.drain(0..split_idx);

    Ok(Some(CompactionReport {
        removed_messages: split_idx,
        summary_id: entry.id,
        summary: final_summary,
    }))
}

/// L1 -> L2 逐层向上合并：当活跃 L1 段落摘要超过阈值时，将原 L2 总览与较旧的一批 L1 合并重写为紧凑的游戏滚动总览
pub async fn rollup_l1_to_l2_if_needed(
    memories: &mut MemoryStore,
    llm: &dyn LlmClient,
    fallback_endpoint: &ModelEndpoint,
    cfg: &CompactionConfig,
) -> Result<Option<RollupReport>> {
    let active_len = memories.episodic().len();
    if active_len <= cfg.max_l1_summaries_before_rollup {
        return Ok(None);
    }

    let consume_count = active_len.saturating_sub(cfg.keep_recent_l1_after_rollup);
    if consume_count == 0 {
        return Ok(None);
    }

    let to_consume: Vec<_> = memories.episodic()[..consume_count].to_vec();
    let consumed_l1_ids: Vec<String> = to_consume.iter().map(|m| m.id.clone()).collect();

    let mut prompt_body = String::new();
    if let Some(prev_overview) = memories.game_overview() {
        prompt_body.push_str("【现有游戏总览】\n");
        prompt_body.push_str(prev_overview);
        prompt_body.push_str("\n\n");
    }
    prompt_body.push_str("【按时间顺序新发生的段落摘要】\n");
    for item in &to_consume {
        prompt_body.push_str(&format!("- {}\n", item.summary));
    }

    let endpoint = cfg
        .compaction_endpoint
        .as_ref()
        .unwrap_or(fallback_endpoint);

    let req = LlmRequest {
        system: Some(
            "你是游戏陪玩助手的长期进度整理器。请将「现有游戏总览」与新发生的段落摘要按时间顺序合并重写为一份不超过 260 字的紧凑中文总览：保留当前进度、流派/配装、未解决的卡关点与重要支线；已经过时或已被后续进度覆盖的旧状态请直接更新替换，绝不堆砌矛盾信息。"
                .to_string(),
        ),
        messages: vec![Message::user_text(prompt_body)],
        tools: Vec::new(),
        temperature: Some(0.2),
        max_tokens: Some(400),
    };

    let mut stream = llm.stream_chat(endpoint, req).await?;
    let mut merged = String::new();
    while let Some(item) = stream.next().await {
        if let Ok(LlmStreamEvent::TextDelta(delta)) = item {
            merged.push_str(&delta);
        }
    }

    let clean_merged = merged.trim().to_string();
    let new_overview = if clean_merged.is_empty() {
        to_consume
            .iter()
            .map(|m| m.summary.as_str())
            .collect::<Vec<_>>()
            .join("；")
    } else {
        clean_merged
    };

    memories.set_game_overview(Some(new_overview.clone()));
    memories.remove_episodic_ids(&consumed_l1_ids);

    Ok(Some(RollupReport {
        consumed_l1_ids,
        new_overview,
    }))
}

/// 寻找安全的分割点：新历史必须从 Role::User 开始，绝不拆散 Assistant(ToolCall) + Tool(ToolResult)
fn find_safe_split_index(messages: &[Message], keep_recent: usize) -> usize {
    if messages.len() <= keep_recent {
        return 0;
    }
    let target = messages.len().saturating_sub(keep_recent);
    // 优先从 target 往前找最近的 User 消息；若找不到再往后找
    for idx in (1..=target).rev() {
        if messages[idx].role == Role::User {
            return idx;
        }
    }
    for idx in (target + 1)..messages.len() {
        if messages[idx].role == Role::User {
            return idx;
        }
    }
    0
}

fn format_transcript_for_summary(messages: &[Message]) -> String {
    let mut out = String::new();
    for msg in messages {
        let role = match msg.role {
            Role::System => "系统",
            Role::User => "玩家",
            Role::Assistant => "助手",
            Role::Tool => "工具",
        };
        let mut fragments = Vec::new();
        for part in &msg.parts {
            match part {
                ContentPart::Text { text } => fragments.push(text.clone()),
                ContentPart::Image { label, .. } => {
                    fragments.push(format!("[截图:{}]", label.as_deref().unwrap_or("画面")));
                }
                ContentPart::ToolCall { name, .. } => fragments.push(format!("[调用工具:{name}]")),
                ContentPart::ToolResult { name, content, .. } => {
                    fragments.push(format!("[工具结果:{name}: {}]", truncate_chars(content, 120)));
                }
            }
        }
        out.push_str(&format!("{role}: {}\n", fragments.join(" ")));
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let truncated: String = s.chars().take(max_chars).collect();
    format!("{truncated}...[已折叠，原长 {count} 字]")
}
