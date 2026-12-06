use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodicMemory {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub summary: String,
    pub spoke: bool,
}

/// 逐层压缩记忆视图（纯日志摘要，零向量）：
/// - global_summary: 跨游戏玩家偏好
/// - game_overview: 当前游戏 L2 滚动总览（由多条 L1 向上合并）
/// - episodic: 当前游戏活跃 L1 段落摘要
#[derive(Debug, Clone)]
pub struct MemoryStore {
    max_episodic: usize,
    global_summary: Option<String>,
    game_overview: Option<String>,
    episodic: Vec<EpisodicMemory>,
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new(32)
    }
}

impl MemoryStore {
    pub fn new(max_episodic: usize) -> Self {
        Self {
            max_episodic: max_episodic.max(1),
            global_summary: None,
            game_overview: None,
            episodic: Vec::new(),
        }
    }

    pub fn from_layers(
        global_summary: Option<String>,
        game_overview: Option<String>,
        episodic: Vec<EpisodicMemory>,
    ) -> Self {
        Self {
            max_episodic: 32,
            global_summary,
            game_overview,
            episodic,
        }
    }

    pub fn push_episodic(&mut self, summary: impl Into<String>, spoke: bool) -> EpisodicMemory {
        self.push_episodic_with_id(Uuid::new_v4().to_string(), summary, spoke)
    }

    pub fn push_episodic_with_id(
        &mut self,
        id: impl Into<String>,
        summary: impl Into<String>,
        spoke: bool,
    ) -> EpisodicMemory {
        let entry = EpisodicMemory {
            id: id.into(),
            timestamp: Utc::now(),
            summary: summary.into(),
            spoke,
        };
        self.episodic.push(entry.clone());
        if self.episodic.len() > self.max_episodic {
            let overflow = self.episodic.len() - self.max_episodic;
            self.episodic.drain(0..overflow);
        }
        entry
    }

    pub fn remove_episodic_ids(&mut self, ids: &[String]) {
        self.episodic.retain(|item| !ids.iter().any(|id| id == &item.id));
    }

    pub fn set_global_summary(&mut self, summary: Option<String>) {
        self.global_summary = summary.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }

    pub fn set_game_overview(&mut self, overview: Option<String>) {
        self.game_overview = overview.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }

    pub fn global_summary(&self) -> Option<&str> {
        self.global_summary.as_deref()
    }

    pub fn game_overview(&self) -> Option<&str> {
        self.game_overview.as_deref()
    }

    pub fn episodic(&self) -> &[EpisodicMemory] {
        &self.episodic
    }

    /// 渲染为固定 Token 上限的逐层摘要块注入 System Prompt
    pub fn render_for_prompt(&self) -> Option<String> {
        if self.global_summary.is_none()
            && self.game_overview.is_none()
            && self.episodic.is_empty()
        {
            return None;
        }
        let mut out = String::new();
        if let Some(global) = &self.global_summary {
            out.push_str("## 跨游戏玩家偏好\n");
            out.push_str(global);
            out.push_str("\n\n");
        }
        if let Some(overview) = &self.game_overview {
            out.push_str("## 当前游戏长期滚动总览 (L2)\n");
            out.push_str(overview);
            out.push_str("\n\n");
        }
        if !self.episodic.is_empty() {
            out.push_str("## 近期游玩段落摘要 (L1)\n");
            for item in &self.episodic {
                let ts = item.timestamp.format("%H:%M:%S");
                out.push_str(&format!("- [{}] {}\n", ts, item.summary));
            }
        }
        Some(out.trim_end().to_string())
    }
}
