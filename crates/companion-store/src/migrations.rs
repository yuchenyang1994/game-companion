use anyhow::Result;
use chrono::Utc;
use companion_protocol::{DEFAULT_GAME_ID, GLOBAL_GAME_ID};
use rusqlite::{Connection, params};

const V1_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
    version    INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS games (
    id             TEXT PRIMARY KEY,
    display_name   TEXT,
    notes          TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL,
    last_played_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id            TEXT PRIMARY KEY,
    game_id       TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    title         TEXT NOT NULL DEFAULT '',
    started_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    input_tokens  INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS messages (
    id             TEXT PRIMARY KEY,
    session_id     TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq            INTEGER NOT NULL,
    role           TEXT NOT NULL,
    parts_json     TEXT NOT NULL,
    guide_markdown TEXT,
    compacted      INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS summaries (
    id           TEXT PRIMARY KEY,
    game_id      TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    session_id   TEXT,
    level        INTEGER NOT NULL,
    content      TEXT NOT NULL,
    source_count INTEGER NOT NULL DEFAULT 1,
    compacted    INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_messages_session_active
    ON messages(session_id, compacted, seq);

CREATE INDEX IF NOT EXISTS idx_summaries_game_active
    ON summaries(game_id, level, compacted, created_at);

CREATE INDEX IF NOT EXISTS idx_sessions_game_updated
    ON sessions(game_id, updated_at DESC);
"#;

pub fn apply_migrations(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;

    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )",
        [],
    )?;

    let current_version: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;

    if current_version < 1 {
        let now = Utc::now().to_rfc3339();
        conn.execute_batch(V1_SQL)?;

        // 预置两个系统保留行：global（跨游戏偏好）与 default（未选游戏时的默认空间）
        conn.execute(
            "INSERT OR IGNORE INTO games (id, display_name, notes, created_at, last_played_at)
             VALUES (?1, ?2, '', ?3, ?3)",
            params![GLOBAL_GAME_ID, "全局偏好", &now],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO games (id, display_name, notes, created_at, last_played_at)
             VALUES (?1, NULL, '', ?2, ?2)",
            params![DEFAULT_GAME_ID, &now],
        )?;

        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![&now],
        )?;
    }

    Ok(())
}
