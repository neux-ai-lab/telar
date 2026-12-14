//! SQLite persistence for workspaces and terminal sessions.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Debug, PartialEq)]
/// A named group of terminals. Not tied to a directory: each terminal has its own cwd.
pub struct WorkspaceRecord {
    pub id: i64,
    pub name: String,
    pub sort: i64,
    /// Closed workspaces keep their terminals (cwd, names, layout) and can be reopened.
    pub closed: bool,
    /// Visible panes (terminal ids) and the focused one, restored on reopen.
    pub panes: Vec<i64>,
    pub focused_pane: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalRecord {
    pub id: i64,
    pub workspace_id: i64,
    /// Directory the terminal was opened in.
    pub home: PathBuf,
    /// Last known working directory, restored on relaunch.
    pub cwd: PathBuf,
    pub name: Option<String>,
    pub sort: i64,
    /// Most recently observed CLI session; only explicit resume actions use it.
    pub recent_agent: Option<String>,
    pub recent_session: Option<String>,
}

/// A chat started from the Home tab: which agent CLI ran where, and the
/// session it can be resumed from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationRecord {
    pub id: i64,
    pub title: String,
    pub agent_id: String,
    /// Workspace it was launched in (None once that workspace is deleted, or
    /// never set for a chat without a workspace).
    pub workspace_id: Option<i64>,
    pub cwd: PathBuf,
    /// The agent's own session id, once known.
    pub session_id: Option<String>,
    /// Last observed state: `idle`, `running`, `waiting`, `done`, `error` or `ended`.
    pub status: String,
    /// Unix seconds.
    pub updated_at: i64,
}

pub struct Store {
    conn: Connection,
}

pub fn default_db_path() -> PathBuf {
    default_data_dir().join("telar.db")
}

/// `$TELAR_DATA_DIR`, else the platform data dir's `Telar` folder.
pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("TELAR_DATA_DIR") {
        return PathBuf::from(d);
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Telar")
}

/// Most history rows kept on disk; older rows are pruned on insert.
pub const HISTORY_LIMIT: i64 = 50_000;
/// Most Home conversations kept on disk; the oldest are pruned on insert.
pub const CONVERSATION_LIMIT: i64 = 1_000;
const PROJECT_REFERENCE_LIMIT: i64 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRecord {
    pub id: i64,
    pub command: String,
    pub cwd: Option<PathBuf>,
    pub terminal_id: Option<i64>,
    pub exit: Option<i32>,
    /// Unix seconds.
    pub ts: i64,
}

fn path_value(path: &Path) -> rusqlite::types::Value {
    // Keep ordinary paths TEXT for compatibility with existing readers. Only
    // paths that cannot be represented in UTF-8 require a lossless BLOB value.
    match path.to_str() {
        Some(text) => rusqlite::types::Value::Text(text.into()),
        None => rusqlite::types::Value::Blob(path.as_os_str().as_bytes().to_vec()),
    }
}

fn read_path(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<PathBuf> {
    use rusqlite::types::ValueRef;
    match row.get_ref(index)? {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
        }
        value => Err(rusqlite::Error::InvalidColumnType(
            index,
            "path".into(),
            value.data_type(),
        )),
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        // The UI can report/retry contention instead of stalling for SQLite's
        // multi-second default busy wait. This is not a filesystem I/O deadline.
        conn.busy_timeout(std::time::Duration::from_millis(50))?;
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        Self::migrate_v1(&conn)?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS workspaces(
                id INTEGER PRIMARY KEY, name TEXT NOT NULL, sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS terminals(
                id INTEGER PRIMARY KEY,
                workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                home TEXT NOT NULL, cwd TEXT NOT NULL, name TEXT, sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS command_history(
                id INTEGER PRIMARY KEY AUTOINCREMENT, command TEXT NOT NULL, cwd TEXT,
                terminal_id INTEGER, exit INTEGER, ts INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS command_history_ts ON command_history(ts);",
        )?;
        for (col, def) in [
            ("closed", "INTEGER NOT NULL DEFAULT 0"),
            ("panes", "TEXT NOT NULL DEFAULT ''"),
            ("focused_pane", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let exists = conn
                .prepare(&format!(
                    "SELECT 1 FROM pragma_table_info('workspaces') WHERE name='{col}'"
                ))?
                .exists([])?;
            if !exists {
                conn.execute_batch(&format!("ALTER TABLE workspaces ADD COLUMN {col} {def};"))?;
            }
        }
        Self::migrate_stable_ids(&mut conn)?;
        for (col, def) in [("recent_agent", "TEXT"), ("recent_session", "TEXT")] {
            let exists = conn
                .prepare(&format!(
                    "SELECT 1 FROM pragma_table_info('terminals') WHERE name='{col}'"
                ))?
                .exists([])?;
            if !exists {
                conn.execute_batch(&format!("ALTER TABLE terminals ADD COLUMN {col} {def};"))?;
            }
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS project_runtime_references(
                workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                cwd TEXT NOT NULL,
                runtimes TEXT NOT NULL,
                recency INTEGER NOT NULL,
                PRIMARY KEY(workspace_id, cwd));
             CREATE TABLE IF NOT EXISTS worktree_order(
                workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                repo BLOB NOT NULL, path BLOB NOT NULL, position INTEGER NOT NULL,
                 PRIMARY KEY(workspace_id, repo, path));
             CREATE TABLE IF NOT EXISTS conversations(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                workspace_id INTEGER,
                cwd BLOB NOT NULL,
                session_id TEXT,
                status TEXT NOT NULL,
                updated_at INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS conversations_updated ON conversations(updated_at);",
        )?;
        Ok(Self { conn })
    }

    /// Never reuse IDs: late hook messages and async UI completions must not
    /// address a different terminal/workspace after the original was deleted.
    fn migrate_stable_ids(conn: &mut Connection) -> Result<()> {
        let stable: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('workspaces','terminals') AND upper(sql) LIKE '%AUTOINCREMENT%'",
            [], |row| row.get(0),
        )?;
        if stable == 2 {
            return Ok(());
        }
        conn.pragma_update(None, "foreign_keys", "OFF")?;
        let result = (|| -> Result<()> {
            let tx = conn.transaction()?;
            tx.execute_batch(
                "CREATE TABLE workspaces_stable(
                    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
                    sort INTEGER NOT NULL DEFAULT 0, closed INTEGER NOT NULL DEFAULT 0,
                    panes TEXT NOT NULL DEFAULT '', focused_pane INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE terminals_stable(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                    home TEXT NOT NULL, cwd TEXT NOT NULL, name TEXT, sort INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO workspaces_stable SELECT id,name,sort,closed,panes,focused_pane FROM workspaces;
                 INSERT INTO terminals_stable SELECT id,workspace_id,home,cwd,name,sort FROM terminals;
                 DROP TABLE terminals;
                 DROP TABLE workspaces;
                 ALTER TABLE workspaces_stable RENAME TO workspaces;
                 ALTER TABLE terminals_stable RENAME TO terminals;"
            )?;
            anyhow::ensure!(
                !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
                "invalid workspace references during migration"
            );
            tx.commit()?;
            Ok(())
        })();
        // Transaction drops/rolls back before restoring foreign key enforcement.
        conn.pragma_update(None, "foreign_keys", "ON")?;
        result
    }

    /// v1 tied workspaces to a folder (`root`, `kind`). Drop those columns, keep ids.
    fn migrate_v1(conn: &Connection) -> Result<()> {
        let has_root: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('workspaces') WHERE name='root'")?
            .exists([])?;
        if has_root {
            conn.execute_batch(
                "PRAGMA foreign_keys=OFF;
                 BEGIN;
                 CREATE TABLE workspaces_v2(id INTEGER PRIMARY KEY, name TEXT NOT NULL, sort INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO workspaces_v2(id,name,sort) SELECT id,name,sort FROM workspaces;
                 DROP TABLE workspaces;
                 ALTER TABLE workspaces_v2 RENAME TO workspaces;
                 COMMIT;
                 PRAGMA foreign_keys=ON;",
            )?;
        }
        Ok(())
    }

    pub fn workspaces(&self) -> Result<Vec<WorkspaceRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,sort,closed,panes,focused_pane FROM workspaces ORDER BY sort,id",
        )?;
        let rows = stmt.query_map([], |r| {
            let panes: String = r.get(4)?;
            Ok(WorkspaceRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                sort: r.get(2)?,
                closed: r.get::<_, i64>(3)? != 0,
                panes: panes.split(',').filter_map(|x| x.parse().ok()).collect(),
                focused_pane: r.get::<_, i64>(5)? as usize,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_workspace(&self, name: &str) -> Result<WorkspaceRecord> {
        let sort: i64 =
            self.conn
                .query_row("SELECT COALESCE(MAX(sort),0)+1 FROM workspaces", [], |r| {
                    r.get(0)
                })?;
        self.conn.execute(
            "INSERT INTO workspaces(name,sort) VALUES(?1,?2)",
            params![name, sort],
        )?;
        Ok(WorkspaceRecord {
            id: self.conn.last_insert_rowid(),
            name: name.into(),
            sort,
            closed: false,
            panes: vec![],
            focused_pane: 0,
        })
    }

    pub fn set_workspace_closed(&self, id: i64, closed: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE workspaces SET closed=?1 WHERE id=?2",
            params![closed as i64, id],
        )?;
        Ok(())
    }

    pub fn reopen_workspace_at_end(&self, id: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "UPDATE workspaces SET closed=0, sort=(SELECT COALESCE(MAX(sort),0)+1 FROM workspaces WHERE closed=0)
             WHERE id=?1 AND closed=1 RETURNING sort",
            [id], |r| r.get(0),
        )?)
    }

    pub fn save_workspace_order(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (position, id) in ids.iter().enumerate() {
            anyhow::ensure!(
                tx.execute(
                    "UPDATE workspaces SET sort=?1 WHERE id=?2 AND closed=0",
                    params![position as i64, id],
                )? == 1,
                "Workspace is no longer open"
            );
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_terminal_order(&mut self, workspace: i64, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (position, id) in ids.iter().enumerate() {
            anyhow::ensure!(
                tx.execute(
                    "UPDATE terminals SET sort=?1 WHERE id=?2 AND workspace_id=?3",
                    params![position as i64, id, workspace],
                )? == 1,
                "Terminal is no longer in this workspace"
            );
        }
        tx.commit()?;
        Ok(())
    }

    pub fn worktree_order(&self) -> Result<Vec<(i64, PathBuf, PathBuf)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT workspace_id,repo,path FROM worktree_order ORDER BY position")?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, read_path(r, 1)?, read_path(r, 2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_worktree_order(
        &mut self,
        workspace: i64,
        repo: &Path,
        paths: &[PathBuf],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        let repo = path_value(repo);
        tx.execute(
            "DELETE FROM worktree_order WHERE workspace_id=?1 AND repo=?2",
            params![workspace, repo],
        )?;
        for (position, path) in paths.iter().enumerate() {
            tx.execute(
                "INSERT INTO worktree_order(workspace_id,repo,path,position) VALUES(?1,?2,?3,?4)",
                params![workspace, repo, path_value(path), position as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn unset(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE key=?1", [key])?;
        Ok(())
    }

    pub fn save_layout(&self, id: i64, panes: &[i64], focused_pane: usize) -> Result<()> {
        let p = panes
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(",");
        self.conn.execute(
            "UPDATE workspaces SET panes=?1, focused_pane=?2 WHERE id=?3",
            params![p, focused_pane as i64, id],
        )?;
        Ok(())
    }

    pub fn rename_workspace(&self, id: i64, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE workspaces SET name=?1 WHERE id=?2",
            params![name, id],
        )?;
        Ok(())
    }

    pub fn remove_workspace(&self, id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM workspaces WHERE id=?1", params![id])?;
        tx.execute(
            "DELETE FROM kv WHERE key IN (?1,?2,?3)",
            params![
                format!("ws_color:{id}"),
                format!("ws_icon:{id}"),
                format!("ws_notify:{id}")
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Saved runtime identifiers only. Versions and shell environment stay session-local.
    pub fn project_runtime_reference(&self, workspace: i64, cwd: &Path) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT runtimes FROM project_runtime_references WHERE workspace_id=?1 AND cwd=?2",
                params![workspace, path_value(cwd)],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn save_project_runtime_reference(
        &self,
        workspace: i64,
        cwd: &Path,
        runtimes: &str,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO project_runtime_references(workspace_id, cwd, runtimes, recency)
             VALUES (?1, ?2, ?3, (SELECT coalesce(max(recency), 0) + 1
                FROM project_runtime_references WHERE workspace_id=?1))
             ON CONFLICT(workspace_id, cwd) DO UPDATE SET
                 runtimes=excluded.runtimes, recency=excluded.recency",
            params![workspace, path_value(cwd), runtimes],
        )?;
        tx.execute(
            "DELETE FROM project_runtime_references WHERE workspace_id=?1 AND cwd IN (
                SELECT cwd FROM project_runtime_references WHERE workspace_id=?1
                ORDER BY recency DESC LIMIT -1 OFFSET ?2)",
            params![workspace, PROJECT_REFERENCE_LIMIT],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn terminals(&self, workspace_id: i64) -> Result<Vec<TerminalRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,workspace_id,home,cwd,name,sort,recent_agent,recent_session FROM terminals WHERE workspace_id=?1 ORDER BY sort,id",
        )?;
        let rows = stmt.query_map([workspace_id], |r| {
            Ok(TerminalRecord {
                id: r.get(0)?,
                workspace_id: r.get(1)?,
                home: read_path(r, 2)?,
                cwd: read_path(r, 3)?,
                name: r.get(4)?,
                sort: r.get(5)?,
                recent_agent: r.get(6)?,
                recent_session: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_terminal(
        &self,
        workspace_id: i64,
        home: &Path,
        name: Option<&str>,
    ) -> Result<TerminalRecord> {
        let sort: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort),0)+1 FROM terminals WHERE workspace_id=?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        let h = path_value(home);
        self.conn.execute(
            "INSERT INTO terminals(workspace_id,home,cwd,name,sort) VALUES(?1,?2,?2,?3,?4)",
            params![workspace_id, h, name, sort],
        )?;
        Ok(TerminalRecord {
            id: self.conn.last_insert_rowid(),
            workspace_id,
            home: home.into(),
            cwd: home.into(),
            name: name.map(Into::into),
            sort,
            recent_agent: None,
            recent_session: None,
        })
    }

    pub fn save_recent_session(&self, id: i64, agent: &str, session: &str) -> Result<()> {
        if agent.is_empty()
            || agent.len() > 64
            || session.is_empty()
            || session.len() > 256
            || session.chars().any(char::is_control)
        {
            return Ok(());
        }
        self.conn.execute(
            "UPDATE terminals SET recent_agent=?1,recent_session=?2 WHERE id=?3",
            params![agent, session, id],
        )?;
        Ok(())
    }

    pub fn update_terminal_cwd(&self, id: i64, cwd: &Path) -> Result<()> {
        self.conn.execute(
            "UPDATE terminals SET cwd=?1 WHERE id=?2",
            params![path_value(cwd), id],
        )?;
        Ok(())
    }

    pub fn rename_terminal(&self, id: i64, name: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE terminals SET name=?1 WHERE id=?2",
            params![name, id],
        )?;
        Ok(())
    }

    /// Moves a terminal to the end of another workspace, keeping its folder,
    /// name and recent session. Its old layout entry is dropped by the caller.
    pub fn move_terminal(&self, id: i64, workspace_id: i64) -> Result<()> {
        let sort: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort),0)+1 FROM terminals WHERE workspace_id=?1",
            [workspace_id],
            |r| r.get(0),
        )?;
        anyhow::ensure!(
            self.conn.execute(
                "UPDATE terminals SET workspace_id=?1, sort=?2 WHERE id=?3",
                params![workspace_id, sort, id],
            )? == 1,
            "The terminal no longer exists"
        );
        Ok(())
    }

    pub fn remove_terminal(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM terminals WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key=?1", [key], |r| r.get(0))
            .ok()
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO kv(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Records a submitted command; returns its row id. Prunes beyond `HISTORY_LIMIT`.
    pub fn add_history(
        &self,
        command: &str,
        cwd: Option<&Path>,
        terminal_id: Option<i64>,
        ts: i64,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO command_history(command, cwd, terminal_id, ts) VALUES(?1,?2,?3,?4)",
            params![command, cwd.map(path_value), terminal_id, ts],
        )?;
        let id = self.conn.last_insert_rowid();
        if id % 256 == 0 {
            self.conn.execute(
                "DELETE FROM command_history WHERE id <= ?1",
                params![id - HISTORY_LIMIT],
            )?;
        }
        Ok(id)
    }

    pub fn set_history_exit(&self, id: i64, exit: i32) -> Result<()> {
        self.conn.execute(
            "UPDATE command_history SET exit=?1 WHERE id=?2",
            params![exit, id],
        )?;
        Ok(())
    }

    /// The newest `limit` rows, oldest first.
    pub fn recent_history(&self, limit: usize) -> Result<Vec<HistoryRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, command, cwd, terminal_id, exit, ts FROM
               (SELECT * FROM command_history ORDER BY id DESC LIMIT ?1)
             ORDER BY id",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            let cwd = match r.get_ref(2)? {
                rusqlite::types::ValueRef::Null => None,
                _ => Some(read_path(r, 2)?),
            };
            Ok(HistoryRecord {
                id: r.get(0)?,
                command: r.get(1)?,
                cwd,
                terminal_id: r.get(3)?,
                exit: r.get(4)?,
                ts: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn valid_session(session: &str) -> bool {
    !session.is_empty() && session.len() <= 256 && !session.chars().any(char::is_control)
}

impl Store {
    /// Home conversations, most recently updated first.
    pub fn conversations(&self, limit: usize) -> Result<Vec<ConversationRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,title,agent_id,workspace_id,cwd,session_id,status,updated_at
             FROM conversations ORDER BY updated_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(ConversationRecord {
                id: r.get(0)?,
                title: r.get(1)?,
                agent_id: r.get(2)?,
                workspace_id: r.get(3)?,
                cwd: read_path(r, 4)?,
                session_id: r.get(5)?,
                status: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves `new` (its `id` is ignored) and returns it with its assigned id.
    /// An invalid session id is dropped rather than stored.
    pub fn add_conversation(&self, new: &ConversationRecord) -> Result<ConversationRecord> {
        let session_id = new.session_id.as_deref().filter(|s| valid_session(s));
        self.conn.execute(
            "INSERT INTO conversations(title,agent_id,workspace_id,cwd,session_id,status,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                new.title,
                new.agent_id,
                new.workspace_id,
                path_value(&new.cwd),
                session_id,
                new.status,
                new.updated_at
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute(
            "DELETE FROM conversations WHERE id IN (
                SELECT id FROM conversations ORDER BY updated_at DESC, id DESC
                LIMIT -1 OFFSET ?1)",
            params![CONVERSATION_LIMIT],
        )?;
        Ok(ConversationRecord {
            id,
            session_id: session_id.map(Into::into),
            ..new.clone()
        })
    }

    /// Records the agent's session id. Invalid ids are ignored, like
    /// `save_recent_session`.
    pub fn set_conversation_session(&self, id: i64, session: &str, now: i64) -> Result<bool> {
        if !valid_session(session) {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE conversations SET session_id=?1, updated_at=?2 WHERE id=?3",
            params![session, now, id],
        )?;
        Ok(true)
    }

    pub fn set_conversation_status(&self, id: i64, status: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET status=?1, updated_at=?2 WHERE id=?3",
            params![status, now, id],
        )?;
        Ok(())
    }

    /// Where a resumed conversation now runs.
    pub fn set_conversation_workspace(&self, id: i64, workspace_id: Option<i64>) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET workspace_id=?1 WHERE id=?2",
            params![workspace_id, id],
        )?;
        Ok(())
    }

    pub fn delete_conversation(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM conversations WHERE id=?1", [id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_terminals_join_the_end_of_their_new_workspace() {
        let store = Store::in_memory().unwrap();
        let from = store.add_workspace("From").unwrap().id;
        let to = store.add_workspace("To").unwrap().id;
        let home = Path::new("/tmp");
        let moving = store.add_terminal(from, home, Some("api")).unwrap().id;
        store.add_terminal(to, home, None).unwrap();
        store.move_terminal(moving, to).unwrap();
        assert!(store.terminals(from).unwrap().is_empty());
        let moved = store.terminals(to).unwrap();
        assert_eq!(moved.len(), 2);
        assert_eq!(
            (moved[1].id, moved[1].name.as_deref()),
            (moving, Some("api"))
        );
        assert!(store.move_terminal(9_999, to).is_err());
    }

    #[test]
    fn conversations_persist_newest_first_and_validate_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("telar.db");
        let cwd = temp.path().join("repo");
        let (first, second) = {
            let store = Store::open(&db).unwrap();
            let new = |title: &str, agent: &str, ws, session: &str, status: &str, at| {
                ConversationRecord {
                    id: 0,
                    title: title.into(),
                    agent_id: agent.into(),
                    workspace_id: ws,
                    cwd: cwd.clone(),
                    session_id: Some(session.into()),
                    status: status.into(),
                    updated_at: at,
                }
            };
            let first = store
                .add_conversation(&new("Plan", "claude", Some(3), "abc", "running", 10))
                .unwrap();
            let second = store
                .add_conversation(&new("Debug", "codex", None, "bad\nid", "idle", 20))
                .unwrap();
            assert_eq!(second.session_id, None);
            assert!(!store.set_conversation_session(second.id, "", 21).unwrap());
            assert!(
                store
                    .set_conversation_session(second.id, "s-2", 22)
                    .unwrap()
            );
            store.set_conversation_status(first.id, "done", 30).unwrap();
            (first.id, second.id)
        };
        let store = Store::open(&db).unwrap();
        let all = store.conversations(10).unwrap();
        assert_eq!(
            all.iter().map(|c| c.id).collect::<Vec<_>>(),
            [first, second]
        );
        assert_eq!(all[0].status, "done");
        assert_eq!(all[0].workspace_id, Some(3));
        assert_eq!(all[1].session_id.as_deref(), Some("s-2"));
        assert_eq!(all[1].cwd, cwd);
        store.delete_conversation(first).unwrap();
        assert_eq!(store.conversations(10).unwrap().len(), 1);
    }

    #[test]
    fn project_references_survive_restart_and_workspace_close_but_not_delete() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("telar.db");
        let cwd = temp.path().join("checkout");
        let (workspace, other) = {
            let store = Store::open(&db).unwrap();
            let workspace = store.add_workspace("Project").unwrap().id;
            let other = store.add_workspace("Other workspace").unwrap().id;
            store
                .save_project_runtime_reference(workspace, &cwd, "rust,node")
                .unwrap();
            store
                .save_project_runtime_reference(other, &cwd, "python")
                .unwrap();
            store.set_workspace_closed(workspace, true).unwrap();
            (workspace, other)
        };
        let store = Store::open(&db).unwrap();
        assert_eq!(
            store
                .project_runtime_reference(workspace, &cwd)
                .unwrap()
                .as_deref(),
            Some("rust,node"),
        );
        store.set_workspace_closed(workspace, false).unwrap();
        store
            .save_project_runtime_reference(workspace, &cwd, "go")
            .unwrap();
        assert_eq!(
            store
                .project_runtime_reference(workspace, &cwd)
                .unwrap()
                .as_deref(),
            Some("go"),
        );
        store.remove_workspace(workspace).unwrap();
        assert_eq!(
            store.project_runtime_reference(workspace, &cwd).unwrap(),
            None
        );
        assert_eq!(
            store
                .project_runtime_reference(other, &cwd)
                .unwrap()
                .as_deref(),
            Some("python"),
        );
    }

    #[test]
    fn project_reference_pruning_retains_recently_refreshed_directory() {
        let store = Store::in_memory().unwrap();
        let id = store.add_workspace("Project").unwrap().id;
        for i in 0..PROJECT_REFERENCE_LIMIT {
            let path = PathBuf::from(format!("/fixtures/{i}"));
            store
                .save_project_runtime_reference(id, &path, "rust")
                .unwrap();
        }
        let first = Path::new("/fixtures/0");
        store
            .save_project_runtime_reference(id, first, "go")
            .unwrap();
        store
            .save_project_runtime_reference(id, Path::new("/new"), "")
            .unwrap();
        assert_eq!(
            store
                .project_runtime_reference(id, first)
                .unwrap()
                .as_deref(),
            Some("go")
        );
        assert_eq!(
            store
                .project_runtime_reference(id, Path::new("/fixtures/1"))
                .unwrap(),
            None
        );
    }

    #[test]
    fn terminal_paths_roundtrip_as_os_bytes_and_accept_legacy_text() {
        let store = Store::in_memory().unwrap();
        let workspace = store.add_workspace("paths").unwrap();
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/non-utf8-\xff"));
        let terminal = store.add_terminal(workspace.id, path, None).unwrap();
        let cwd = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/cwd-\xfe\n "));
        store.update_terminal_cwd(terminal.id, cwd).unwrap();
        let saved = &store.terminals(workspace.id).unwrap()[0];
        assert_eq!(saved.home, path);
        assert_eq!(saved.cwd, cwd);
        store
            .conn
            .execute(
                "UPDATE terminals SET home='/legacy',cwd='/text' WHERE id=?1",
                [terminal.id],
            )
            .unwrap();
        let saved = &store.terminals(workspace.id).unwrap()[0];
        assert_eq!(saved.home, Path::new("/legacy"));
        assert_eq!(saved.cwd, Path::new("/text"));
    }

    #[test]
    fn locked_database_write_fails_without_mutating_saved_state_and_can_retry() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        let store = Store::open(&db).unwrap();
        let workspace = store.add_workspace("before").unwrap();
        let locker = Connection::open(&db).unwrap();
        locker.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(store.rename_workspace(workspace.id, "after").is_err());
        assert_eq!(store.workspaces().unwrap()[0].name, "before");
        locker.execute_batch("ROLLBACK").unwrap();
        store.rename_workspace(workspace.id, "after").unwrap();
        assert_eq!(store.workspaces().unwrap()[0].name, "after");
    }

    #[test]
    fn deleted_ids_are_not_reused_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sessions.db");
        let store = Store::open(&db).unwrap();
        let ws = store.add_workspace("first").unwrap();
        let terminal = store.add_terminal(ws.id, Path::new("/tmp"), None).unwrap();
        store.remove_terminal(terminal.id).unwrap();
        let next = store.add_terminal(ws.id, Path::new("/tmp"), None).unwrap();
        assert!(next.id > terminal.id);
        store.remove_workspace(ws.id).unwrap();
        drop(store);
        let store = Store::open(&db).unwrap();
        let restored = store.add_workspace("second").unwrap();
        assert!(restored.id > ws.id);
        assert!(
            store
                .add_terminal(restored.id, Path::new("/tmp"), None)
                .unwrap()
                .id
                > next.id
        );
        assert!(store.add_terminal(ws.id, Path::new("/tmp"), None).is_err());
    }

    #[test]
    fn failed_id_migration_rolls_back_and_restores_foreign_keys() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF; CREATE TABLE workspaces(id INTEGER PRIMARY KEY, name TEXT NOT NULL, sort INTEGER NOT NULL, closed INTEGER NOT NULL, panes TEXT NOT NULL, focused_pane INTEGER NOT NULL);
            CREATE TABLE terminals(id INTEGER PRIMARY KEY, workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE, home TEXT NOT NULL, cwd TEXT NOT NULL, name TEXT, sort INTEGER NOT NULL);
            INSERT INTO terminals VALUES(11,99,'/tmp','/tmp',NULL,0);").unwrap();
        assert!(Store::migrate_stable_ids(&mut conn).is_err());
        assert_eq!(
            conn.query_row("SELECT count(*) FROM terminals WHERE id=11", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name LIKE '%_stable'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn stable_id_migration_preserves_layout_and_terminal_records() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE workspaces(id INTEGER PRIMARY KEY, name TEXT NOT NULL, sort INTEGER NOT NULL, closed INTEGER NOT NULL, panes TEXT NOT NULL, focused_pane INTEGER NOT NULL);
            CREATE TABLE terminals(id INTEGER PRIMARY KEY, workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE, home TEXT NOT NULL, cwd TEXT NOT NULL, name TEXT, sort INTEGER NOT NULL);
            INSERT INTO workspaces VALUES(7,'saved',2,1,'11',0);
            INSERT INTO terminals VALUES(11,7,'/tmp','/tmp/src','shell',3);").unwrap();
        Store::migrate_stable_ids(&mut conn).unwrap();
        let store = Store::init(conn).unwrap();
        let ws = &store.workspaces().unwrap()[0];
        assert_eq!(ws.id, 7);
        assert!(ws.closed);
        assert_eq!(ws.panes, [11]);
        let terminal = &store.terminals(7).unwrap()[0];
        assert_eq!(terminal.id, 11);
        assert_eq!(terminal.cwd, Path::new("/tmp/src"));
        assert_eq!(terminal.name.as_deref(), Some("shell"));
        store.remove_workspace(7).unwrap();
        assert!(store.terminals(7).unwrap().is_empty());
    }

    #[test]
    fn history_roundtrip_order_and_exit() {
        let store = Store::in_memory().unwrap();
        let a = store
            .add_history("ls", Some(Path::new("/tmp")), Some(1), 10)
            .unwrap();
        store.add_history("git status", None, None, 20).unwrap();
        store.set_history_exit(a, 2).unwrap();
        let rows = store.recent_history(10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].command, "ls");
        assert_eq!(rows[0].cwd.as_deref(), Some(Path::new("/tmp")));
        assert_eq!(rows[0].exit, Some(2));
        assert_eq!(rows[1].cwd, None);
        assert_eq!(store.recent_history(1).unwrap()[0].command, "git status");
    }

    #[test]
    fn workspace_appearance_and_orders_survive_restart_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        let mut store = Store::open(&db).unwrap();
        let first = store.add_workspace("First").unwrap().id;
        let second = store.add_workspace("Second").unwrap().id;
        let t1 = store
            .add_terminal(first, Path::new("/tmp"), None)
            .unwrap()
            .id;
        let t2 = store
            .add_terminal(first, Path::new("/tmp"), None)
            .unwrap()
            .id;
        let repo = PathBuf::from("/repo");
        let paths = [PathBuf::from("/repo-b"), PathBuf::from("/repo-a")];

        store.rename_workspace(first, "Renamed").unwrap();
        store.set(&format!("ws_color:{first}"), "#2bb5a8").unwrap();
        store.set(&format!("ws_icon:{first}"), "folder").unwrap();
        store.set(&format!("ws_notify:{first}"), "off").unwrap();
        store.save_workspace_order(&[second, first]).unwrap();
        store.save_terminal_order(first, &[t2, t1]).unwrap();
        store.save_worktree_order(first, &repo, &paths).unwrap();
        store.set_workspace_closed(second, true).unwrap();
        store.reopen_workspace_at_end(second).unwrap();
        drop(store);

        let store = Store::open(&db).unwrap();
        let workspaces = store.workspaces().unwrap();
        assert_eq!(
            workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            [first, second]
        );
        assert_eq!(workspaces[0].name, "Renamed");
        assert!(!workspaces[1].closed);
        assert_eq!(
            store
                .terminals(first)
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            [t2, t1]
        );
        assert_eq!(
            store.worktree_order().unwrap(),
            paths.map(|path| (first, repo.clone(), path))
        );
        assert_eq!(
            store.get(&format!("ws_color:{first}")).as_deref(),
            Some("#2bb5a8")
        );
        assert_eq!(
            store.get(&format!("ws_icon:{first}")).as_deref(),
            Some("folder")
        );

        store.set_workspace_closed(first, true).unwrap();
        store.reopen_workspace_at_end(first).unwrap();
        assert_eq!(
            store.get(&format!("ws_color:{first}")).as_deref(),
            Some("#2bb5a8")
        );
        assert_eq!(
            store.get(&format!("ws_icon:{first}")).as_deref(),
            Some("folder")
        );
        store.unset(&format!("ws_color:{first}")).unwrap();
        assert!(store.get(&format!("ws_color:{first}")).is_none());
        store.remove_workspace(first).unwrap();
        assert!(store.get(&format!("ws_icon:{first}")).is_none());
        assert!(store.get(&format!("ws_notify:{first}")).is_none());
        assert!(store.worktree_order().unwrap().is_empty());
    }

    #[test]
    fn rejected_reorder_rolls_back_other_positions() {
        let mut store = Store::in_memory().unwrap();
        let first = store.add_workspace("First").unwrap();
        let second = store.add_workspace("Second").unwrap();
        assert!(store.save_workspace_order(&[second.id, 999]).is_err());
        assert_eq!(store.workspaces().unwrap(), [first.clone(), second.clone()]);

        let t1 = store
            .add_terminal(first.id, Path::new("/tmp"), None)
            .unwrap();
        let t2 = store
            .add_terminal(first.id, Path::new("/tmp"), None)
            .unwrap();
        let outside = store
            .add_terminal(second.id, Path::new("/tmp"), None)
            .unwrap();
        assert!(
            store
                .save_terminal_order(first.id, &[t2.id, outside.id])
                .is_err()
        );
        assert_eq!(store.terminals(first.id).unwrap(), [t1, t2]);

        let repo = Path::new("/repo");
        let valid = PathBuf::from("/valid");
        store
            .save_worktree_order(first.id, repo, std::slice::from_ref(&valid))
            .unwrap();
        let duplicate = PathBuf::from("/duplicate");
        assert!(
            store
                .save_worktree_order(first.id, repo, &[duplicate.clone(), duplicate])
                .is_err()
        );
        assert_eq!(
            store.worktree_order().unwrap(),
            [(first.id, repo.to_path_buf(), valid)]
        );
    }

    #[test]
    fn crud() {
        let s = Store::in_memory().unwrap();
        let w = s.add_workspace("neux").unwrap();
        assert_ne!(
            s.add_workspace("neux").unwrap().id,
            w.id,
            "names may repeat"
        );
        let t = s
            .add_terminal(w.id, Path::new("/src/neux/app"), Some("dev"))
            .unwrap();
        s.update_terminal_cwd(t.id, Path::new("/src/neux/app/web"))
            .unwrap();
        let ts = s.terminals(w.id).unwrap();
        assert_eq!(ts[0].cwd, PathBuf::from("/src/neux/app/web"));
        assert_eq!(ts[0].name.as_deref(), Some("dev"));
        s.save_layout(w.id, &[t.id, 99], 1).unwrap();
        s.set_workspace_closed(w.id, true).unwrap();
        let back = s
            .workspaces()
            .unwrap()
            .into_iter()
            .find(|x| x.id == w.id)
            .unwrap();
        assert!(back.closed);
        assert_eq!((back.panes, back.focused_pane), (vec![t.id, 99], 1));
        assert_eq!(
            s.terminals(w.id).unwrap().len(),
            1,
            "closing keeps terminals"
        );
        s.set("active", "1").unwrap();
        assert_eq!(s.get("active").as_deref(), Some("1"));
        s.remove_workspace(w.id).unwrap();
        assert!(s.terminals(w.id).unwrap().is_empty());
    }

    #[test]
    fn migrates_v1_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE workspaces(id INTEGER PRIMARY KEY, name TEXT NOT NULL, root TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, sort INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE terminals(id INTEGER PRIMARY KEY, workspace_id INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE, home TEXT NOT NULL, cwd TEXT NOT NULL, name TEXT, sort INTEGER NOT NULL DEFAULT 0);
             INSERT INTO workspaces VALUES(4,'terminal','/x','project',1);
             INSERT INTO terminals VALUES(9,4,'/x','/x/y',NULL,1);",
        )
        .unwrap();
        let s = Store::init(conn).unwrap();
        let ws = s.workspaces().unwrap();
        assert_eq!(
            (ws.len(), ws[0].id, ws[0].name.as_str(), ws[0].closed),
            (1, 4, "terminal", false)
        );
        assert_eq!(s.terminals(4).unwrap()[0].cwd, PathBuf::from("/x/y"));
        s.remove_workspace(4).unwrap();
        assert!(
            s.terminals(4).unwrap().is_empty(),
            "cascade still works after migration"
        );
    }

    #[test]
    fn recent_session_migration_preserves_workspace_layout_and_terminal() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE workspaces(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL,sort INTEGER NOT NULL DEFAULT 0,closed INTEGER NOT NULL DEFAULT 0,panes TEXT NOT NULL DEFAULT '',focused_pane INTEGER NOT NULL DEFAULT 0); CREATE TABLE terminals(id INTEGER PRIMARY KEY AUTOINCREMENT,workspace_id INTEGER NOT NULL REFERENCES workspaces(id),home TEXT NOT NULL,cwd TEXT NOT NULL,name TEXT,sort INTEGER NOT NULL DEFAULT 0); INSERT INTO workspaces VALUES(12,'kept',3,0,'31',0); INSERT INTO terminals VALUES(31,12,'/repo','/repo/sub','shell',2);") .unwrap();
        let store = Store::init(conn).unwrap();
        let ws = store.workspaces().unwrap().remove(0);
        assert_eq!(
            (ws.id, ws.name.as_str(), ws.sort, ws.panes),
            (12, "kept", 3, vec![31])
        );
        let before = store.terminals(12).unwrap().remove(0);
        assert_eq!(
            (before.id, before.cwd.clone(), before.name.as_deref()),
            (31, PathBuf::from("/repo/sub"), Some("shell"))
        );
        assert_eq!((before.recent_agent, before.recent_session), (None, None));
        store
            .save_recent_session(31, "claude", "session-abc")
            .unwrap();
        let after = store.terminals(12).unwrap().remove(0);
        assert_eq!(
            (
                after.recent_agent.as_deref(),
                after.recent_session.as_deref()
            ),
            (Some("claude"), Some("session-abc"))
        );
    }
}
