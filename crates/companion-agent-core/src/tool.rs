use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use companion_llm::ToolDefinition;
use futures_util::future::join_all;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct ToolContext {
    pub cancel: CancellationToken,
    pub turn_id: u64,
}

#[derive(Debug, Clone)]
pub struct ToolAttachedImage {
    pub mime_type: String,
    pub data_b64: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub content: String,
    pub summary: Option<String>,
    pub is_error: bool,
    /// 可选附带图片（例如 inspect_screen_region 返回的局部高清裁剪图）
    pub attached_image: Option<ToolAttachedImage>,
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            summary: None,
            is_error: false,
            attached_image: None,
        }
    }

    pub fn ok_with_summary(content: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            summary: Some(summary.into()),
            is_error: false,
            attached_image: None,
        }
    }

    pub fn ok_with_image(
        content: impl Into<String>,
        summary: impl Into<String>,
        mime_type: impl Into<String>,
        data_b64: impl Into<String>,
        label: Option<String>,
    ) -> Self {
        Self {
            content: content.into(),
            summary: Some(summary.into()),
            is_error: false,
            attached_image: Some(ToolAttachedImage {
                mime_type: mime_type.into(),
                data_b64: data_b64.into(),
                label,
            }),
        }
    }

    pub fn err(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            summary: None,
            is_error: true,
            attached_image: None,
        }
    }
}

#[async_trait]
pub trait AgentTool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> Value;

    async fn execute(&self, args: Value, ctx: &ToolContext) -> Result<ToolOutput>;
}

#[derive(Debug, Clone)]
pub struct PendingToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone)]
pub struct ExecutedToolCall {
    pub call_id: String,
    pub name: String,
    pub output: ToolOutput,
}

#[derive(Default, Clone)]
pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn AgentTool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<T: AgentTool + 'static>(&mut self, tool: T) {
        self.tools.insert(tool.name().to_string(), Arc::new(tool));
    }

    pub fn register_arc(&mut self, tool: Arc<dyn AgentTool>) {
        self.tools.insert(tool.name().to_string(), tool);
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> = self
            .tools
            .values()
            .map(|t| ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters_schema: t.parameters_schema(),
            })
            .collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    /// 并发执行单个 step 内的所有工具调用，带独立超时与取消保护
    pub async fn execute_batch(
        &self,
        calls: Vec<PendingToolCall>,
        ctx: &ToolContext,
        timeout: Duration,
    ) -> Option<Vec<ExecutedToolCall>> {
        let futs = calls.into_iter().map(|call| {
            let tool = self.tools.get(&call.name).cloned();
            let ctx = ctx.clone();
            async move {
                let output = match tool {
                    None => ToolOutput::err(format!("unknown tool: {}", call.name)),
                    Some(t) => {
                        tokio::select! {
                            _ = ctx.cancel.cancelled() => {
                                return None;
                            }
                            res = tokio::time::timeout(timeout, t.execute(call.arguments, &ctx)) => {
                                match res {
                                    Ok(Ok(out)) => out,
                                    Ok(Err(err)) => ToolOutput::err(format!("tool execution failed: {err}")),
                                    Err(_) => ToolOutput::err(format!("tool timed out after {:?}", timeout)),
                                }
                            }
                        }
                    }
                };
                Some(ExecutedToolCall {
                    call_id: call.id,
                    name: call.name,
                    output,
                })
            }
        });

        let results = join_all(futs).await;
        if ctx.cancel.is_cancelled() || results.iter().any(|r| r.is_none()) {
            return None;
        }
        Some(results.into_iter().flatten().collect())
    }
}
