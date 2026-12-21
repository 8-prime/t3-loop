//! SQLite persistence. All access goes through a single connection behind a mutex;
//! every operation is short, so this is simpler than a pool and plenty fast for a
//! sidecar that handles a handful of loops.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::model::{
    Guardrails, Iteration, IterationState, Loop, LoopState, Outcome, ThreadOptions,
};

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS loops (
    id                   TEXT PRIMARY KEY,
    name                 TEXT NOT NULL,
    project_id           TEXT NOT NULL,
    brief                TEXT NOT NULL,
    workspace_root       TEXT NOT NULL,
    state                TEXT NOT NULL,
    state_reason         TEXT,
    setup_thread_id      TEXT,
    setup_attempt        INTEGER NOT NULL DEFAULT 0,
    guardrails           TEXT NOT NULL,
    thread_options       TEXT NOT NULL,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    last_error           TEXT,
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    started_at           TEXT,
    reuse_thread_id      TEXT
);

CREATE TABLE IF NOT EXISTS iterations (
    id          TEXT PRIMARY KEY,
    loop_id     TEXT NOT NULL REFERENCES loops(id) ON DELETE CASCADE,
    number      INTEGER NOT NULL,
    thread_id   TEXT,
    token       TEXT NOT NULL UNIQUE,
    state       TEXT NOT NULL,
    outcome     TEXT,
    summary     TEXT,
    fresh_thread INTEGER NOT NULL DEFAULT 0,
    thread_decision TEXT,
    created_at  TEXT NOT NULL,
    reported_at TEXT,
    finished_at TEXT,
    UNIQUE (loop_id, number)
);

CREATE INDEX IF NOT EXISTS iterations_loop ON iterations(loop_id, number);

CREATE TABLE IF NOT EXISTS kv (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

const LOOP_COLS: &str = "id, name, project_id, brief, workspace_root, state, state_reason, \
    setup_thread_id, guardrails, thread_options, consecutive_failures, last_error, \
    created_at, updated_at, started_at, setup_attempt, reuse_thread_id";

const ITER_COLS: &str = "id, loop_id, number, thread_id, token, state, outcome, summary, \
    created_at, reported_at, finished_at, fresh_thread, thread_decision";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("creating database directory {}", dir.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening database {}", path.display()))?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("database mutex poisoned"))?;
        Ok(f(&conn)?)
    }

    // ── loops ──────────────────────────────────────────────────────────────

    pub fn insert_loop(&self, l: &Loop) -> Result<()> {
        let guardrails = serde_json::to_string(&l.guardrails)?;
        let options = serde_json::to_string(&l.thread_options)?;
        self.with(|c| {
            c.execute(
                &format!("INSERT INTO loops ({LOOP_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)"),
                params![
                    l.id,
                    l.name,
                    l.project_id,
                    l.brief,
                    l.workspace_root,
                    l.state.as_str(),
                    l.state_reason,
                    l.setup_thread_id,
                    guardrails,
                    options,
                    l.consecutive_failures,
                    l.last_error,
                    ts(l.created_at),
                    ts(l.updated_at),
                    l.started_at.map(ts),
                    l.setup_attempt,
                    l.reuse_thread_id,
                ],
            )
        })?;
        Ok(())
    }

    /// Persist every mutable field of a loop.
    pub fn update_loop(&self, l: &Loop) -> Result<()> {
        let guardrails = serde_json::to_string(&l.guardrails)?;
        let options = serde_json::to_string(&l.thread_options)?;
        let n = self.with(|c| {
            c.execute(
                "UPDATE loops SET name=?2, brief=?3, workspace_root=?4, state=?5, state_reason=?6, \
                 setup_thread_id=?7, guardrails=?8, thread_options=?9, consecutive_failures=?10, \
                 last_error=?11, updated_at=?12, started_at=?13, setup_attempt=?14, \
                 reuse_thread_id=?15 WHERE id=?1",
                params![
                    l.id,
                    l.name,
                    l.brief,
                    l.workspace_root,
                    l.state.as_str(),
                    l.state_reason,
                    l.setup_thread_id,
                    guardrails,
                    options,
                    l.consecutive_failures,
                    l.last_error,
                    ts(Utc::now()),
                    l.started_at.map(ts),
                    l.setup_attempt,
                    l.reuse_thread_id,
                ],
            )
        })?;
        if n == 0 {
            return Err(anyhow!("loop {} not found", l.id));
        }
        Ok(())
    }

    pub fn get_loop(&self, id: &str) -> Result<Option<Loop>> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {LOOP_COLS} FROM loops WHERE id=?1"),
                [id],
                row_to_loop,
            )
            .optional()
        })
    }

    pub fn list_loops(&self) -> Result<Vec<Loop>> {
        self.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {LOOP_COLS} FROM loops ORDER BY created_at"
            ))?;
            stmt.query_map([], row_to_loop)?.collect()
        })
    }

    pub fn delete_loop(&self, id: &str) -> Result<bool> {
        Ok(self.with(|c| c.execute("DELETE FROM loops WHERE id=?1", [id]))? > 0)
    }

    // ── iterations ─────────────────────────────────────────────────────────

    pub fn insert_iteration(&self, it: &Iteration) -> Result<()> {
        self.with(|c| {
            c.execute(
                &format!("INSERT INTO iterations ({ITER_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"),
                params![
                    it.id,
                    it.loop_id,
                    it.number,
                    it.thread_id,
                    it.token,
                    it.state.as_str(),
                    it.outcome.map(Outcome::as_str),
                    it.summary,
                    ts(it.created_at),
                    it.reported_at.map(ts),
                    it.finished_at.map(ts),
                    it.fresh_thread,
                    it.thread_decision,
                ],
            )
        })?;
        Ok(())
    }

    pub fn update_iteration(&self, it: &Iteration) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE iterations SET thread_id=?2, state=?3, outcome=?4, summary=?5, \
                 reported_at=?6, finished_at=?7, fresh_thread=?8, thread_decision=?9 WHERE id=?1",
                params![
                    it.id,
                    it.thread_id,
                    it.state.as_str(),
                    it.outcome.map(Outcome::as_str),
                    it.summary,
                    it.reported_at.map(ts),
                    it.finished_at.map(ts),
                    it.fresh_thread,
                    it.thread_decision,
                ],
            )
        })?;
        Ok(())
    }

    pub fn list_iterations(&self, loop_id: &str) -> Result<Vec<Iteration>> {
        self.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {ITER_COLS} FROM iterations WHERE loop_id=?1 ORDER BY number"
            ))?;
            stmt.query_map([loop_id], row_to_iteration)?.collect()
        })
    }

    /// The single unfinished iteration of a loop, if any.
    pub fn open_iteration(&self, loop_id: &str) -> Result<Option<Iteration>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT {ITER_COLS} FROM iterations WHERE loop_id=?1 AND state != 'finished' \
                     ORDER BY number DESC LIMIT 1"
                ),
                [loop_id],
                row_to_iteration,
            )
            .optional()
        })
    }

    pub fn last_iteration(&self, loop_id: &str) -> Result<Option<Iteration>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT {ITER_COLS} FROM iterations WHERE loop_id=?1 ORDER BY number DESC LIMIT 1"
                ),
                [loop_id],
                row_to_iteration,
            )
            .optional()
        })
    }

    pub fn iteration_by_token(&self, token: &str) -> Result<Option<Iteration>> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {ITER_COLS} FROM iterations WHERE token=?1"),
                [token],
                row_to_iteration,
            )
            .optional()
        })
    }

    /// Iterations that ran in this thread.
    pub fn count_iterations_on_thread(&self, thread_id: &str) -> Result<u32> {
        self.with(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM iterations WHERE thread_id=?1",
                [thread_id],
                |r| r.get(0),
            )
        })
    }

    pub fn count_iterations(&self, loop_id: &str) -> Result<u32> {
        self.with(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM iterations WHERE loop_id=?1",
                [loop_id],
                |r| r.get(0),
            )
        })
    }

    pub fn count_iterations_since(&self, loop_id: &str, since: DateTime<Utc>) -> Result<u32> {
        self.with(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM iterations WHERE loop_id=?1 AND created_at >= ?2",
                params![loop_id, ts(since)],
                |r| r.get(0),
            )
        })
    }

    // ── key/value (credentials, oauth client) ─────────────────────────────

    pub fn kv_get(&self, key: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row("SELECT value FROM kv WHERE key=?1", [key], |r| r.get(0))
                .optional()
        })
    }

    pub fn kv_set(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO kv (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
        })?;
        Ok(())
    }
}

/// Additive migrations for databases created by earlier versions.
fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let has_column = |table: &str, col: &str| -> rusqlite::Result<bool> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(names.iter().any(|n| n == col))
    };
    if !has_column("loops", "setup_attempt")? {
        conn.execute_batch(
            "ALTER TABLE loops ADD COLUMN setup_attempt INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !has_column("loops", "reuse_thread_id")? {
        conn.execute_batch("ALTER TABLE loops ADD COLUMN reuse_thread_id TEXT")?;
    }
    if !has_column("iterations", "fresh_thread")? {
        conn.execute_batch(
            "ALTER TABLE iterations ADD COLUMN fresh_thread INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !has_column("iterations", "thread_decision")? {
        conn.execute_batch("ALTER TABLE iterations ADD COLUMN thread_decision TEXT")?;
    }
    Ok(())
}

/// Timestamps are stored as fixed-width RFC 3339 so they sort lexicographically.
fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

fn parse_ts(s: String) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(&s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
        })
}

fn parse_opt_ts(s: Option<String>) -> rusqlite::Result<Option<DateTime<Utc>>> {
    s.map(parse_ts).transpose()
}

fn bad(msg: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
}

fn row_to_loop(r: &Row<'_>) -> rusqlite::Result<Loop> {
    let state: String = r.get(5)?;
    let guardrails: String = r.get(8)?;
    let options: String = r.get(9)?;
    Ok(Loop {
        id: r.get(0)?,
        name: r.get(1)?,
        project_id: r.get(2)?,
        brief: r.get(3)?,
        workspace_root: r.get(4)?,
        state: LoopState::parse(&state).ok_or_else(|| bad(format!("loop state {state}")))?,
        state_reason: r.get(6)?,
        setup_thread_id: r.get(7)?,
        guardrails: serde_json::from_str::<Guardrails>(&guardrails)
            .map_err(|e| bad(e.to_string()))?,
        thread_options: serde_json::from_str::<ThreadOptions>(&options)
            .map_err(|e| bad(e.to_string()))?,
        consecutive_failures: r.get(10)?,
        last_error: r.get(11)?,
        created_at: parse_ts(r.get(12)?)?,
        updated_at: parse_ts(r.get(13)?)?,
        started_at: parse_opt_ts(r.get(14)?)?,
        setup_attempt: r.get(15)?,
        reuse_thread_id: r.get(16)?,
    })
}

fn row_to_iteration(r: &Row<'_>) -> rusqlite::Result<Iteration> {
    let state: String = r.get(5)?;
    let outcome: Option<String> = r.get(6)?;
    Ok(Iteration {
        id: r.get(0)?,
        loop_id: r.get(1)?,
        number: r.get(2)?,
        thread_id: r.get(3)?,
        token: r.get(4)?,
        state: IterationState::parse(&state)
            .ok_or_else(|| bad(format!("iteration state {state}")))?,
        outcome: outcome
            .map(|o| Outcome::parse(&o).ok_or_else(|| bad(format!("outcome {o}"))))
            .transpose()?,
        summary: r.get(7)?,
        created_at: parse_ts(r.get(8)?)?,
        reported_at: parse_opt_ts(r.get(9)?)?,
        finished_at: parse_opt_ts(r.get(10)?)?,
        fresh_thread: r.get(11)?,
        thread_decision: r.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database written by the version before thread reuse still opens, and its
    /// loops pick up the thread-reuse defaults.
    #[test]
    fn migrates_pre_reuse_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE loops (id TEXT PRIMARY KEY, name TEXT NOT NULL, project_id TEXT NOT NULL, \
             brief TEXT NOT NULL, workspace_root TEXT NOT NULL, state TEXT NOT NULL, state_reason TEXT, \
             setup_thread_id TEXT, setup_attempt INTEGER NOT NULL DEFAULT 0, guardrails TEXT NOT NULL, \
             thread_options TEXT NOT NULL, consecutive_failures INTEGER NOT NULL DEFAULT 0, last_error TEXT, \
             created_at TEXT NOT NULL, updated_at TEXT NOT NULL, started_at TEXT);
             CREATE TABLE iterations (id TEXT PRIMARY KEY, loop_id TEXT NOT NULL REFERENCES loops(id) ON DELETE CASCADE, \
             number INTEGER NOT NULL, thread_id TEXT, token TEXT NOT NULL UNIQUE, state TEXT NOT NULL, outcome TEXT, \
             summary TEXT, created_at TEXT NOT NULL, reported_at TEXT, finished_at TEXT, UNIQUE (loop_id, number));
             INSERT INTO loops VALUES ('l1','demo','p1','b','/w','running',NULL,'s1',0, \
             '{\"max_iterations\":null,\"max_consecutive_failures\":3,\"deadline\":null,\"cooldown_secs\":0,\
             \"max_iterations_per_day\":null,\"manual_settle_counts_as_failure\":false,\"schedule\":null}', \
             '{}',0,NULL,'2026-12-21T12:00:00.000000Z','2026-12-21T12:00:00.000000Z',NULL);
             INSERT INTO iterations VALUES ('i1','l1',1,'t1','tok','finished','continue','s', \
             '2026-12-21T12:00:00.000000Z',NULL,'2026-12-21T12:10:00.000000Z');",
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        let l = store.get_loop("l1").unwrap().unwrap();
        assert_eq!(l.guardrails.max_iterations_per_thread, Some(3));
        assert_eq!(l.guardrails.max_thread_items, Some(45));
        assert_eq!(l.reuse_thread_id, None);
        let it = store.last_iteration("l1").unwrap().unwrap();
        assert!(!it.fresh_thread);
        store.update_loop(&l).unwrap();
        store.update_iteration(&it).unwrap();
        assert_eq!(store.count_iterations_on_thread("t1").unwrap(), 1);
    }
}
