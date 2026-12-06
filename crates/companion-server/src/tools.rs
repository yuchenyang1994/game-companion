use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use async_trait::async_trait;
use companion_agent_core::{AgentTool, ToolContext, ToolOutput, ToolRegistry};
use companion_protocol::{
    CompanionState, CropRegion, GLOBAL_GAME_ID, InputWindowSummary, ServerToAgent,
};
use companion_store::SqliteStore;
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, oneshot};
use uuid::Uuid;

use crate::providers::search::{SearchProvider, fetch_guide_webpage};

#[derive(Debug, Clone)]
pub struct SwitchGameRequest {
    pub game_id: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HighResFrameResult {
    pub frame_b64: Option<String>,
    pub width: u32,
    pub height: u32,
    pub input_summary: Option<InputWindowSummary>,
    pub error: Option<String>,
}

/// Server -> Agent 异步请求高清帧 / 区域裁剪帧的协程桥梁
#[derive(Clone)]
pub struct FrameRequester {
    agent_tx: broadcast::Sender<ServerToAgent>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<HighResFrameResult>>>>,
}

impl FrameRequester {
    pub fn new(agent_tx: broadcast::Sender<ServerToAgent>) -> Self {
        Self {
            agent_tx,
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn resolve(&self, request_id: &str, result: HighResFrameResult) {
        if let Some(tx) = self.pending.lock().await.remove(request_id) {
            let _ = tx.send(result);
        }
    }

    pub async fn request_frame(
        &self,
        region: CropRegion,
        max_width: u32,
        timeout: Duration,
    ) -> Result<HighResFrameResult> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(request_id.clone(), tx);

        if self
            .agent_tx
            .send(ServerToAgent::RequestHighResFrame {
                request_id: request_id.clone(),
                region,
                max_width,
            })
            .is_err()
        {
            self.pending.lock().await.remove(&request_id);
            bail!("companion-agent is not connected");
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(_)) => {
                self.pending.lock().await.remove(&request_id);
                bail!("frame request channel closed")
            }
            Err(_) => {
                self.pending.lock().await.remove(&request_id);
                bail!("timed out waiting for high-res frame from agent")
            }
        }
    }
}

/// 按需拉取屏幕局部高清裁剪图（看清装备浮窗小字 / 小地图 / 任务栏，无需全局鼠标坐标）
pub struct InspectScreenRegionTool {
    requester: FrameRequester,
}

#[async_trait]
impl AgentTool for InspectScreenRegionTool {
    fn name(&self) -> &str {
        "inspect_screen_region"
    }

    fn description(&self) -> &str {
        "当当前低清截图里的小字、装备属性浮窗、技能说明或小地图看不清时，调用此工具向本机拉取指定区域的 1080p 清晰局部裁剪图。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "region": {
                    "type": "string",
                    "enum": ["full", "center", "top_left", "top_right", "bottom_left", "bottom_right", "custom"],
                    "description": "要放大查看的屏幕区域"
                },
                "x": { "type": "number", "description": "仅 region=custom 时有效：左上角归一化 X (0.0-1.0)" },
                "y": { "type": "number", "description": "仅 region=custom 时有效：左上角归一化 Y (0.0-1.0)" },
                "w": { "type": "number", "description": "仅 region=custom 时有效：归一化宽度 (0.05-1.0)" },
                "h": { "type": "number", "description": "仅 region=custom 时有效：归一化高度 (0.05-1.0)" }
            },
            "required": ["region"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let region_name = args
            .get("region")
            .and_then(Value::as_str)
            .unwrap_or("center");

        let region = match region_name {
            "full" => CropRegion::Full,
            "top_left" => CropRegion::TopLeft,
            "top_right" => CropRegion::TopRight,
            "bottom_left" => CropRegion::BottomLeft,
            "bottom_right" => CropRegion::BottomRight,
            "custom" => CropRegion::Custom {
                x: args.get("x").and_then(Value::as_f64).unwrap_or(0.25) as f32,
                y: args.get("y").and_then(Value::as_f64).unwrap_or(0.25) as f32,
                w: args.get("w").and_then(Value::as_f64).unwrap_or(0.5) as f32,
                h: args.get("h").and_then(Value::as_f64).unwrap_or(0.5) as f32,
            },
            _ => CropRegion::Center,
        };

        let res = self
            .requester
            .request_frame(region, 1920, Duration::from_secs(3))
            .await?;

        if let Some(err) = res.error {
            return Ok(ToolOutput::err(format!("获取高清截图失败：{err}")));
        }
        let Some(b64) = res.frame_b64 else {
            return Ok(ToolOutput::err("当前未开启看屏或尚无可用画面"));
        };

        Ok(ToolOutput::ok_with_image(
            format!(
                "已获取区域 {region_name} 的高清截图（{}x{}），图像已附带在下一条观察消息中。",
                res.width, res.height
            ),
            format!("已放大查看 {region_name} ({}x{})", res.width, res.height),
            "image/jpeg",
            b64,
            Some(format!("crop_{region_name}")),
        ))
    }
}

/// 查询当前活跃游戏档案、游戏库列表与逐层记忆摘要
pub struct GetGameContextTool {
    state: Arc<RwLock<CompanionState>>,
    store: SqliteStore,
}

#[async_trait]
impl AgentTool for GetGameContextTool {
    fn name(&self) -> &str {
        "get_game_context"
    }

    fn description(&self) -> &str {
        "获取当前活跃游戏 ID、展示名、用户自建游戏库列表、当前 L2 滚动总览及近期 L1 摘要。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let state = self.state.read().await;
        let games = self.store.list_games().unwrap_or_default();
        let payload = json!({
            "active_game": state.active_game,
            "available_games": games.iter().map(|g| json!({
                "id": g.id,
                "display_name": g.display_name,
                "notes": g.notes
            })).collect::<Vec<_>>(),
            "chattiness": state.chattiness,
            "game_overview_l2": state.game_overview,
            "recent_summaries_l1": state.recent_summaries.iter().map(|s| &s.content).collect::<Vec<_>>(),
        });
        Ok(ToolOutput::ok_with_summary(
            payload.to_string(),
            format!("已读取当前游戏：{}", state.active_game.effective_name()),
        ))
    }
}

/// AI 根据游戏画面或对话自动切换当前活跃游戏，并可顺手为该游戏 ID 生成展示名
pub struct SwitchActiveGameTool {
    store: SqliteStore,
    switch_tx: mpsc::UnboundedSender<SwitchGameRequest>,
}

#[async_trait]
impl AgentTool for SwitchActiveGameTool {
    fn name(&self) -> &str {
        "switch_active_game"
    }

    fn description(&self) -> &str {
        "当通过画面或对话判断玩家已切换到游戏库中的另一款游戏，或需要为当前游戏 ID 自动生成/更新展示名时调用此工具。仅切换到已存在的 game_id（不擅自编造垃圾档案）。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "game_id": {
                    "type": "string",
                    "description": "目标游戏库中已存在的游戏 ID"
                },
                "display_name": {
                    "type": "string",
                    "description": "可选：AI 根据画面或对话自动生成的标准展示名（如「艾尔登法环」「塞尔达传说：王国之泪」）"
                }
            },
            "required": ["game_id"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let game_id = args
            .get("game_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if game_id.is_empty() {
            return Ok(ToolOutput::err("game_id 不能为空"));
        }

        let display_name = args
            .get("display_name")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if self.store.get_game(&game_id)?.is_none() {
            return Ok(ToolOutput::err(format!(
                "游戏库中不存在 game_id='{game_id}'；请先询问玩家是否要新建该游戏档案，或改用已有列表中的 ID。"
            )));
        }

        if let Some(name) = &display_name {
            let _ = self.store.set_game_display_name(&game_id, Some(name.clone()));
        }

        let _ = self.switch_tx.send(SwitchGameRequest {
            game_id: game_id.clone(),
            display_name: display_name.clone(),
        });

        let label = display_name.as_deref().unwrap_or(&game_id);
        Ok(ToolOutput::ok_with_summary(
            format!("已请求切换当前游戏为 {game_id}（展示名：{label}），将在本轮结束后加载对应游戏上下文与历史摘要。"),
            format!("切换游戏 → {label}"),
        ))
    }
}

/// 将关键卡关点、攻略要点或跨游戏偏好写入持久化摘要日志
pub struct SaveGameNoteTool {
    state: Arc<RwLock<CompanionState>>,
    store: SqliteStore,
}

#[async_trait]
impl AgentTool for SaveGameNoteTool {
    fn name(&self) -> &str {
        "save_game_note"
    }

    fn description(&self) -> &str {
        "记录一条值得记住的进展、Boss 弱点或玩家偏好。scope='game' 写入当前游戏摘要流，scope='global' 写入跨游戏长期偏好。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "note": {
                    "type": "string",
                    "description": "简洁的一句话记录内容"
                },
                "scope": {
                    "type": "string",
                    "enum": ["game", "global"],
                    "description": "记录作用域：game（当前游戏，默认）或 global（跨游戏玩家偏好）"
                }
            },
            "required": ["note"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let note = args
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if note.is_empty() {
            return Ok(ToolOutput::err("note 不能为空"));
        }
        let scope = args
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("game");

        let (game_id, session_id) = {
            let st = self.state.read().await;
            (st.active_game.id.clone(), st.active_session_id.clone())
        };

        let (target_game, level) = if scope == "global" {
            (GLOBAL_GAME_ID, 2)
        } else {
            (game_id.as_str(), 1)
        };

        self.store
            .append_summary(None, target_game, session_id.as_deref(), level, &note, 1)?;

        Ok(ToolOutput::ok_with_summary(
            format!("已写入持久化日志（{target_game}）：{note}"),
            format!("已记下：{note}"),
        ))
    }
}

/// 纯 SQL 历史日志回溯（零向量）：按时间倒序与可选关键词翻查当前游戏的历史摘要与原始对话
pub struct ReadHistoryLogsTool {
    state: Arc<RwLock<CompanionState>>,
    store: SqliteStore,
}

#[async_trait]
impl AgentTool for ReadHistoryLogsTool {
    fn name(&self) -> &str {
        "read_history_logs"
    }

    fn description(&self) -> &str {
        "按时间倒序或关键词翻查当前游戏的历史摘要与早期对话日志（适用于玩家追问之前打过的细节）。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "keyword": {
                    "type": "string",
                    "description": "可选模糊匹配关键词（如 Boss 名、道具名、地点名）"
                },
                "limit": {
                    "type": "integer",
                    "description": "返回条数上限（默认 8，最大 20）"
                }
            },
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let keyword = args.get("keyword").and_then(Value::as_str);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(8)
            .clamp(1, 20) as usize;

        let game_id = self.state.read().await.active_game.id.clone();
        let items = self.store.search_history_logs(&game_id, keyword, limit)?;

        if items.is_empty() {
            return Ok(ToolOutput::ok_with_summary(
                "未找到匹配的历史日志记录。",
                "历史日志无匹配",
            ));
        }

        let lines: Vec<String> = items
            .iter()
            .map(|item| {
                format!(
                    "[{}][{}] {}",
                    item.timestamp.format("%m-%d %H:%M"),
                    item.kind,
                    item.content
                )
            })
            .collect();

        Ok(ToolOutput::ok_with_summary(
            lines.join("\n"),
            format!("找到 {} 条历史记录", items.len()),
        ))
    }
}

/// 联网检索游戏攻略（自动附带当前游戏名称，支持 Tavily / SearXNG / Brave / 博查 Bocha 热切换）
pub struct SearchGameGuideTool {
    state: Arc<RwLock<CompanionState>>,
    search: Arc<RwLock<Arc<dyn SearchProvider>>>,
}

#[async_trait]
impl AgentTool for SearchGameGuideTool {
    fn name(&self) -> &str {
        "search_game_guide"
    }

    fn description(&self) -> &str {
        "联网搜索游戏攻略、Boss 机制、解谜提示、支线位置或配装资料。仅在玩家主动询问攻略或明显卡关需要核实时调用；优先给方向性提示、避免剧透后续剧情。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "精准搜索词（如 Boss 名/关卡名/道具名/谜题关键词）"
                },
                "include_game_name": {
                    "type": "boolean",
                    "description": "是否自动拼接当前游戏名（默认 true，防搜串游戏）"
                },
                "max_results": {
                    "type": "integer",
                    "description": "返回结果条数（1-8，默认 5）"
                }
            },
            "required": ["query"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let raw_query = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing 'query'"))?;
        let include_game = args
            .get("include_game_name")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max_results = args
            .get("max_results")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .clamp(1, 8) as usize;

        let provider = self.search.read().await.clone();
        if !provider.is_configured() {
            return Ok(ToolOutput::ok_with_summary(
                format!(
                    "当前未启用联网攻略搜索（provider={}）。请直接如实告知玩家未开启联网搜索，不要编造攻略，并提示可在右上角设置中开启 Tavily / SearXNG / Brave / Bocha。",
                    provider.name()
                ),
                "攻略搜索未开启",
            ));
        }

        let final_query = if include_game {
            let game = self.state.read().await.active_game.clone();
            let game_name = game.effective_name();
            if game.id != companion_protocol::DEFAULT_GAME_ID
                && !raw_query
                    .to_ascii_lowercase()
                    .contains(&game_name.to_ascii_lowercase())
            {
                format!("{game_name} {raw_query}")
            } else {
                raw_query.to_string()
            }
        } else {
            raw_query.to_string()
        };

        let snippets = provider.search(&final_query, max_results).await?;
        if snippets.is_empty() {
            return Ok(ToolOutput::ok_with_summary(
                format!("使用 {} 搜索「{}」未找到相关攻略，请换关键词重试或如实说明。", provider.name(), final_query),
                format!("{} 无结果", provider.name()),
            ));
        }

        let mut lines = Vec::with_capacity(snippets.len() + 2);
        lines.push(format!(
            "[攻略搜索({}) 查询: {}]",
            provider.name(),
            final_query
        ));
        for (idx, item) in snippets.iter().enumerate() {
            if item.url.is_empty() {
                lines.push(format!("{}. {}\n   {}", idx + 1, item.title, item.content));
            } else {
                lines.push(format!(
                    "{}. {}\n   URL: {}\n   {}",
                    idx + 1,
                    item.title,
                    item.url,
                    item.content
                ));
            }
        }
        lines.push("提示：回答时请用简短口语先给方向性思路（不剧透后续剧情）；若摘要不够详细，可调用 read_guide_page 读取其中一条 URL 正文。".to_string());

        Ok(ToolOutput::ok_with_summary(
            lines.join("\n"),
            format!("{} 搜到 {} 条攻略", provider.name(), snippets.len()),
        ))
    }
}

/// 按需读取某条攻略搜索结果的网页正文（仅在摘要不足以回答细节时使用）
pub struct ReadGuidePageTool;

#[async_trait]
impl AgentTool for ReadGuidePageTool {
    fn name(&self) -> &str {
        "read_guide_page"
    }

    fn description(&self) -> &str {
        "抓取并清洗指定攻略网页的正文纯文本（用于 search_game_guide 返回的摘要不够详细、需要核对具体解谜步骤或配装细节时）。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "公开可访问的 http/https 攻略网页 URL"
                },
                "max_chars": {
                    "type": "integer",
                    "description": "最大返回字符数（400-6000，默认 3200）"
                }
            },
            "required": ["url"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing 'url'"))?;
        let max_chars = args
            .get("max_chars")
            .and_then(Value::as_u64)
            .unwrap_or(3200)
            .clamp(400, 6000) as usize;

        let text = fetch_guide_webpage(url, max_chars).await?;
        let char_count = text.chars().count();
        Ok(ToolOutput::ok_with_summary(
            format!("[网页正文: {url}]\n{text}"),
            format!("已读取攻略正文 ({char_count} 字)"),
        ))
    }
}

pub fn build_default_registry(
    state: Arc<RwLock<CompanionState>>,
    store: SqliteStore,
    switch_tx: mpsc::UnboundedSender<SwitchGameRequest>,
    frame_requester: FrameRequester,
    search: Arc<RwLock<Arc<dyn SearchProvider>>>,
) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry.register(InspectScreenRegionTool {
        requester: frame_requester,
    });
    registry.register(GetGameContextTool {
        state: state.clone(),
        store: store.clone(),
    });
    registry.register(SwitchActiveGameTool {
        store: store.clone(),
        switch_tx,
    });
    registry.register(SaveGameNoteTool {
        state: state.clone(),
        store: store.clone(),
    });
    registry.register(ReadHistoryLogsTool {
        state: state.clone(),
        store,
    });
    registry.register(SearchGameGuideTool { state, search });
    registry.register(ReadGuidePageTool);
    registry
}
