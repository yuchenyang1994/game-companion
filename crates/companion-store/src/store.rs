use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use companion_agent_core::{EpisodicMemory, MemoryStore};
use companion_llm::{ContentPart, Message, Role};
use companion_protocol::{
    ChatMessage, DEFAULT_GAME_ID, GLOBAL_GAME_ID, GameProfile, SessionInfo, SummaryEntry,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::migrations::apply_migrations;
use crate::paths::restrict_file_permissions_0600;

#[derive(Debug, Clone)]
pub struct ActiveSummaries {
    pub global_summary: Option<String>,
    pub game_overview: Option<String>,
    pub recent_l1: Vec<SummaryEntry>,
}

impl ActiveSummaries {
    pub fn into_memory_store(self) -> MemoryStore {
        let episodic = self
            .recent_l1
            .into_iter()
            .map(|s| EpisodicMemory {
                id: s.id,
                timestamp: s.created_at,
                summary: s.content,
                spoke: false,
            })
            .collect();
        MemoryStore::from_layers(self.global_summary, self.game_overview, episodic)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryLogItem {
    pub kind: String,
    pub timestamp: DateTime<Utc>,
    pub content: String,
}

#[derive(Clone)]
pub struct SqliteStore {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open sqlite db at {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        apply_migrations(&conn)?;
        restrict_file_permissions_0600(path);
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        apply_migrations(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    // ==================== Settings ====================

    pub fn get_setting_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn set_setting_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        let json = serde_json::to_string(value)?;
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json, now],
        )?;
        Ok(())
    }

    // ==================== Games (ID-first, AI-populated display_name) ====================

    pub fn upsert_game(
        &self,
        id: &str,
        display_name: Option<String>,
        notes: Option<String>,
    ) -> Result<GameProfile> {
        let clean_id = normalize_game_id(id)?;
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let clean_display = display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO games (id, display_name, notes, created_at, last_played_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET
                display_name = COALESCE(excluded.display_name, games.display_name),
                notes = CASE WHEN ?5 THEN excluded.notes ELSE games.notes END,
                last_played_at = excluded.last_played_at",
            params![
                &clean_id,
                &clean_display,
                notes.as_deref().unwrap_or(""),
                &now_str,
                notes.is_some(),
            ],
        )?;
        drop(conn);

        self.get_game(&clean_id)?
            .context("upserted game missing unexpectedly")
    }

    pub fn set_game_display_name(
        &self,
        id: &str,
        display_name: Option<String>,
    ) -> Result<GameProfile> {
        let clean_id = normalize_game_id(id)?;
        let clean_display = display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let now = Utc::now().to_rfc3339();

        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE games SET display_name = ?2, last_played_at = ?3 WHERE id = ?1",
            params![&clean_id, &clean_display, &now],
        )?;
        drop(conn);
        if affected == 0 {
            return self.upsert_game(&clean_id, clean_display, None);
        }
        self.get_game(&clean_id)?
            .context("updated game missing unexpectedly")
    }

    pub fn touch_game(&self, id: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE games SET last_played_at = ?2 WHERE id = ?1",
            params![id, &now],
        )?;
        Ok(())
    }

    pub fn get_game(&self, id: &str) -> Result<Option<GameProfile>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, display_name, notes, last_played_at FROM games WHERE id = ?1",
            params![id],
            |row| {
                let ts_str: String = row.get(3)?;
                Ok(GameProfile {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                    notes: row.get(2)?,
                    last_played_at: parse_ts(&ts_str),
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_games(&self) -> Result<Vec<GameProfile>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, display_name, notes, last_played_at
             FROM games
             WHERE id != ?1
             ORDER BY last_played_at DESC",
        )?;
        let rows = stmt.query_map(params![GLOBAL_GAME_ID], |row| {
            let ts_str: String = row.get(3)?;
            Ok(GameProfile {
                id: row.get(0)?,
                display_name: row.get(1)?,
                notes: row.get(2)?,
                last_played_at: parse_ts(&ts_str),
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn delete_game(&self, id: &str) -> Result<bool> {
        if id == DEFAULT_GAME_ID || id == GLOBAL_GAME_ID {
            bail!("cannot delete reserved game id '{id}'");
        }
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute("DELETE FROM games WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    // ==================== Sessions ====================

    pub fn get_or_create_active_session(&self, game_id: &str) -> Result<SessionInfo> {
        let conn = self.conn.lock().unwrap();
        let existing: Option<SessionInfo> = conn
            .query_row(
                "SELECT id, game_id, title, started_at, updated_at, input_tokens, output_tokens
                 FROM sessions
                 WHERE game_id = ?1
                 ORDER BY updated_at DESC
                 LIMIT 1",
                params![game_id],
                row_to_session,
            )
            .optional()?;

        if let Some(session) = existing {
            return Ok(session);
        }

        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO sessions (id, game_id, title, started_at, updated_at, input_tokens, output_tokens)
             VALUES (?1, ?2, '', ?3, ?3, 0, 0)",
            params![&id, game_id, &now_str],
        )?;

        Ok(SessionInfo {
            id,
            game_id: game_id.to_string(),
            title: String::new(),
            started_at: now,
            updated_at: now,
            input_tokens: 0,
            output_tokens: 0,
        })
    }

    pub fn list_sessions(&self, limit: usize) -> Result<Vec<SessionInfo>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, game_id, title, started_at, updated_at, input_tokens, output_tokens
             FROM sessions
             ORDER BY updated_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], row_to_session)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn add_session_tokens(
        &self,
        session_id: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Result<(u64, u64)> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions
             SET input_tokens = input_tokens + ?2,
                 output_tokens = output_tokens + ?3,
                 updated_at = ?4
             WHERE id = ?1",
            params![session_id, input_tokens as i64, output_tokens as i64, &now],
        )?;
        let totals: (i64, i64) = conn.query_row(
            "SELECT input_tokens, output_tokens FROM sessions WHERE id = ?1",
            params![session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((totals.0.max(0) as u64, totals.1.max(0) as u64))
    }

    // ==================== Messages (Append-Only Logs) ====================

    /// 追加写入消息日志，入库前自动剥离原始 Base64 图片字节防止数据库膨胀
    pub fn append_message(
        &self,
        session_id: &str,
        id: Option<&str>,
        msg: &Message,
        guide_markdown: Option<&str>,
    ) -> Result<String> {
        let stripped = strip_image_payloads(msg);
        let parts_json = serde_json::to_string(&stripped.parts)?;
        let role_str = role_to_str(msg.role);
        let msg_id = id
            .map(str::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();

        let conn = self.conn.lock().unwrap();
        let next_seq: i64 = conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE session_id = ?1",
            params![session_id],
            |row| row.get(0),
        )?;

        conn.execute(
            "INSERT INTO messages (id, session_id, seq, role, parts_json, guide_markdown, compacted, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)",
            params![&msg_id, session_id, next_seq, role_str, parts_json, guide_markdown, &now],
        )?;
        conn.execute(
            "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
            params![session_id, &now],
        )?;

        Ok(msg_id)
    }

    /// 恢复当前会话未压缩的活跃消息窗口（供重启后还原 AgentSession）
    pub fn load_active_llm_messages(&self, session_id: &str) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT role, parts_json
             FROM messages
             WHERE session_id = ?1 AND compacted = 0
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            let role_s: String = row.get(0)?;
            let parts_s: String = row.get(1)?;
            Ok((role_s, parts_s))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (role_s, parts_s) = item?;
            let parts: Vec<ContentPart> = serde_json::from_str(&parts_s)?;
            out.push(Message {
                role: str_to_role(&role_s),
                parts,
            });
        }
        Ok(out)
    }

    /// 读取 UI 展示用的近期对话（包含已压缩归档的历史消息，方便玩家回看）
    pub fn load_recent_ui_messages(&self, session_id: &str, limit: usize) -> Result<Vec<ChatMessage>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, role, parts_json, guide_markdown, created_at
             FROM messages
             WHERE session_id = ?1 AND role IN ('user', 'assistant')
             ORDER BY seq DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit as i64], |row| {
            let id: String = row.get(0)?;
            let role: String = row.get(1)?;
            let parts_s: String = row.get(2)?;
            let guide_markdown: Option<String> = row.get(3)?;
            let ts_s: String = row.get(4)?;
            Ok((id, role, parts_s, guide_markdown, ts_s))
        })?;

        let mut out = Vec::new();
        for item in rows {
            let (id, role, parts_s, guide_markdown, ts_s) = item?;
            let parts: Vec<ContentPart> = serde_json::from_str(&parts_s).unwrap_or_default();
            let text = parts
                .iter()
                .filter_map(|p| match p {
                    ContentPart::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            if text.trim().is_empty() {
                continue;
            }
            out.push(ChatMessage {
                id,
                role,
                text,
                timestamp: parse_ts(&ts_s),
                guide_markdown,
            });
        }
        out.reverse();
        Ok(out)
    }

    /// 将当前会话最旧的 N 条活跃消息标记为已压缩（不物理删除，UI 仍可回看）
    pub fn mark_oldest_active_messages_compacted(
        &self,
        session_id: &str,
        count: usize,
    ) -> Result<usize> {
        if count == 0 {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE messages
             SET compacted = 1
             WHERE id IN (
                 SELECT id FROM messages
                 WHERE session_id = ?1 AND compacted = 0
                 ORDER BY seq ASC
                 LIMIT ?2
             )",
            params![session_id, count as i64],
        )?;
        Ok(affected)
    }

    // ==================== Summaries (L1 & L2 Hierarchical Pyramid) ====================

    pub fn append_summary(
        &self,
        id: Option<&str>,
        game_id: &str,
        session_id: Option<&str>,
        level: u8,
        content: &str,
        source_count: u32,
    ) -> Result<SummaryEntry> {
        let sum_id = id
            .map(str::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO summaries (id, game_id, session_id, level, content, source_count, compacted, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)",
            params![&sum_id, game_id, session_id, level as i64, content, source_count as i64, &now_str],
        )?;
        Ok(SummaryEntry {
            id: sum_id,
            game_id: game_id.to_string(),
            level,
            content: content.to_string(),
            source_count,
            created_at: now,
        })
    }

    /// 加载某款游戏生效的逐层记忆：跨游戏 global 偏好 + 当前游戏 L2 总览 + 当前游戏活跃 L1 摘要
    pub fn load_active_summaries(&self, game_id: &str) -> Result<ActiveSummaries> {
        let conn = self.conn.lock().unwrap();

        let global_lines: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT content FROM summaries
                 WHERE game_id = ?1 AND compacted = 0
                 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map(params![GLOBAL_GAME_ID], |r| r.get::<_, String>(0))?;
            rows.filter_map(Result::ok).collect()
        };
        let global_summary = if global_lines.is_empty() {
            None
        } else {
            Some(global_lines.join("\n"))
        };

        let game_overview: Option<String> = conn
            .query_row(
                "SELECT content FROM summaries
                 WHERE game_id = ?1 AND level = 2 AND compacted = 0
                 ORDER BY created_at DESC
                 LIMIT 1",
                params![game_id],
                |r| r.get(0),
            )
            .optional()?;

        let mut stmt = conn.prepare(
            "SELECT id, game_id, level, content, source_count, created_at
             FROM summaries
             WHERE game_id = ?1 AND level = 1 AND compacted = 0
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![game_id], |row| {
            let ts_s: String = row.get(5)?;
            Ok(SummaryEntry {
                id: row.get(0)?,
                game_id: row.get(1)?,
                level: row.get::<_, i64>(2)? as u8,
                content: row.get(3)?,
                source_count: row.get::<_, i64>(4)? as u32,
                created_at: parse_ts(&ts_s),
            })
        })?;
        let mut recent_l1 = Vec::new();
        for item in rows {
            recent_l1.push(item?);
        }

        Ok(ActiveSummaries {
            global_summary,
            game_overview,
            recent_l1,
        })
    }

    /// 原子执行 L1 -> L2 向上合并：将被吸收的 L1 与旧 L2 标为 compacted = 1，写入新的 L2 滚动总览
    pub fn replace_with_rollup_l2(
        &self,
        game_id: &str,
        merged_content: &str,
        consumed_l1_ids: &[String],
    ) -> Result<SummaryEntry> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        for id in consumed_l1_ids {
            tx.execute(
                "UPDATE summaries SET compacted = 1 WHERE id = ?1 AND game_id = ?2",
                params![id, game_id],
            )?;
        }
        tx.execute(
            "UPDATE summaries SET compacted = 1 WHERE game_id = ?1 AND level = 2 AND compacted = 0",
            params![game_id],
        )?;

        let new_id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let source_count = consumed_l1_ids.len().max(1) as u32;
        tx.execute(
            "INSERT INTO summaries (id, game_id, session_id, level, content, source_count, compacted, created_at)
             VALUES (?1, ?2, NULL, 2, ?3, ?4, 0, ?5)",
            params![&new_id, game_id, merged_content, source_count as i64, &now_str],
        )?;
        tx.commit()?;

        Ok(SummaryEntry {
            id: new_id,
            game_id: game_id.to_string(),
            level: 2,
            content: merged_content.to_string(),
            source_count,
            created_at: now,
        })
    }

    /// 纯 SQL 日志回溯（零向量）：按时间倒序与可选关键词模糊匹配翻查历史摘要与原始消息
    pub fn search_history_logs(
        &self,
        game_id: &str,
        keyword: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HistoryLogItem>> {
        let conn = self.conn.lock().unwrap();
        let kw = keyword
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{s}%"));

        let mut results = Vec::new();
        let max_each = limit.max(1) as i64;

        // 1. 优先查该游戏的历史 summaries（包含已合并进 L2 的历史 L1）
        if let Some(pattern) = &kw {
            let mut stmt = conn.prepare(
                "SELECT level, content, created_at
                 FROM summaries
                 WHERE game_id = ?1 AND content LIKE ?2
                 ORDER BY created_at DESC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![game_id, pattern, max_each], |r| {
                let level: i64 = r.get(0)?;
                let content: String = r.get(1)?;
                let ts: String = r.get(2)?;
                Ok(HistoryLogItem {
                    kind: format!("summary_l{level}"),
                    timestamp: parse_ts(&ts),
                    content,
                })
            })?;
            for r in rows {
                results.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT level, content, created_at
                 FROM summaries
                 WHERE game_id = ?1
                 ORDER BY created_at DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![game_id, max_each], |r| {
                let level: i64 = r.get(0)?;
                let content: String = r.get(1)?;
                let ts: String = r.get(2)?;
                Ok(HistoryLogItem {
                    kind: format!("summary_l{level}"),
                    timestamp: parse_ts(&ts),
                    content,
                })
            })?;
            for r in rows {
                results.push(r?);
            }
        }

        // 2. 若仍有配额，再补充该游戏原始对话日志 messages
        if results.len() < limit {
            let remain = (limit - results.len()) as i64;
            let sql = if kw.is_some() {
                "SELECT m.role, m.parts_json, m.created_at
                 FROM messages m
                 JOIN sessions s ON s.id = m.session_id
                 WHERE s.game_id = ?1 AND m.role IN ('user', 'assistant') AND m.parts_json LIKE ?2
                 ORDER BY m.created_at DESC
                 LIMIT ?3"
            } else {
                "SELECT m.role, m.parts_json, m.created_at
                 FROM messages m
                 JOIN sessions s ON s.id = m.session_id
                 WHERE s.game_id = ?1 AND m.role IN ('user', 'assistant')
                 ORDER BY m.created_at DESC
                 LIMIT ?2"
            };
            let mut stmt = conn.prepare(sql)?;
            let mut push_row = |role: String, parts_s: String, ts: String| {
                let parts: Vec<ContentPart> = serde_json::from_str(&parts_s).unwrap_or_default();
                let text = parts
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if !text.trim().is_empty() {
                    results.push(HistoryLogItem {
                        kind: format!("msg_{role}"),
                        timestamp: parse_ts(&ts),
                        content: text,
                    });
                }
            };
            if let Some(pattern) = &kw {
                let rows = stmt.query_map(params![game_id, pattern, remain], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                for r in rows {
                    let (role, parts_s, ts) = r?;
                    push_row(role, parts_s, ts);
                }
            } else {
                let rows = stmt.query_map(params![game_id, remain], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                for r in rows {
                    let (role, parts_s, ts) = r?;
                    push_row(role, parts_s, ts);
                }
            }
        }

        results.truncate(limit);
        Ok(results)
    }
}

fn normalize_game_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("game id cannot be empty");
    }
    Ok(trimmed.to_string())
}

fn strip_image_payloads(msg: &Message) -> Message {
    let parts = msg
        .parts
        .iter()
        .map(|part| match part {
            ContentPart::Image { label, .. } => {
                let tag = label.as_deref().unwrap_or("游戏画面");
                ContentPart::Text {
                    text: format!("[截图记录：{tag}]"),
                }
            }
            other => other.clone(),
        })
        .collect();
    Message {
        role: msg.role,
        parts,
    }
}

fn role_to_str(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn str_to_role(s: &str) -> Role {
    match s {
        "system" => Role::System,
        "assistant" => Role::Assistant,
        "tool" => Role::Tool,
        _ => Role::User,
    }
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionInfo> {
    let started_s: String = row.get(3)?;
    let updated_s: String = row.get(4)?;
    Ok(SessionInfo {
        id: row.get(0)?,
        game_id: row.get(1)?,
        title: row.get(2)?,
        started_at: parse_ts(&started_s),
        updated_at: parse_ts(&updated_s),
        input_tokens: row.get::<_, i64>(5)?.max(0) as u64,
        output_tokens: row.get::<_, i64>(6)?.max(0) as u64,
    })
}

fn parse_ts(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}
