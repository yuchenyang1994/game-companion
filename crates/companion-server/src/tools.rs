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

pub fn build_default_registry(
    state: Arc<RwLock<CompanionState>>,
    store: SqliteStore,
    switch_tx: mpsc::UnboundedSender<SwitchGameRequest>,
    frame_requester: FrameRequester,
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
    registry.register(ReadHistoryLogsTool { state, store });
    registry
}
