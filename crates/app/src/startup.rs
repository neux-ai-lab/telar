//! Prepare fallible I/O before constructing the GPUI entity. The socket's
//! exclusive instance lock is acquired before opening/migrating the database.
use anyhow::Result;
use futures::channel::mpsc::Receiver;
use std::path::{Path, PathBuf};
use telarterm_hooks::{self as hooks, HookMessage, HookServer};
use telarterm_workspace::{Store, WorkspaceRecord};

pub struct Startup {
    pub store: Store,
    pub records: Vec<WorkspaceRecord>,
    pub server: HookServer,
    pub events: Receiver<HookMessage>,
    pub socket: PathBuf,
    pub usage_path: PathBuf,
}

impl Startup {
    pub fn prepare(database: &Path, socket: &Path) -> Result<Self> {
        let (server, events) = hooks::serve(socket)?;
        let store = Store::open(database)?;
        let mut records = store.workspaces()?;
        if records.is_empty() {
            records.push(store.add_workspace("Main")?);
        }
        Ok(Self {
            store,
            records,
            server,
            events,
            socket: socket.into(),
            usage_path: database.with_file_name("agent-usage.db"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locks_before_database_access_and_cleans_failed_startup() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("test.sock");
        assert!(Startup::prepare(dir.path(), &socket).is_err());
        assert!(!socket.exists());
        let db = dir.path().join("test.db");
        let first = Startup::prepare(&db, &socket).unwrap();
        assert_eq!(first.records.len(), 1);
        assert!(Startup::prepare(&db, &socket).is_err());
        drop(first);
        assert!(Startup::prepare(&db, &socket).is_ok());
    }
}
