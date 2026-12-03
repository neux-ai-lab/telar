//! In-memory command history index: deduplicated lines with use counts, recency,
//! directories and last exit status. Persistence lives in the workspace store; the
//! app loads recent rows at startup and pushes each submitted command.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_CAPACITY: usize = 10_000;
const MAX_DIRS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub command: String,
    pub cwd: Option<PathBuf>,
    /// Unix seconds.
    pub ts: i64,
    pub exit: Option<i32>,
}

#[derive(Clone, Debug)]
struct Item {
    command: String,
    count: u32,
    last: i64,
    dirs: Vec<PathBuf>,
    exit: Option<i32>,
}

#[derive(Debug)]
pub struct HistoryIndex {
    items: Vec<Item>,
    by_command: HashMap<String, usize>,
    /// Use counts of first words (command names), for ranking command candidates.
    commands: HashMap<String, u32>,
    capacity: usize,
}

impl Default for HistoryIndex {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl HistoryIndex {
    pub fn new(capacity: usize) -> Self {
        Self {
            items: Vec::new(),
            by_command: HashMap::new(),
            commands: HashMap::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Adds entries oldest first.
    pub fn extend(&mut self, entries: impl IntoIterator<Item = HistoryEntry>) {
        for entry in entries {
            self.push(entry);
        }
    }

    pub fn push(&mut self, entry: HistoryEntry) {
        let command = entry.command.trim_end();
        if command.trim().is_empty() {
            return;
        }
        if let Some(name) = command.split_whitespace().next() {
            *self.commands.entry(name.to_string()).or_default() += 1;
        }
        let item = match self.by_command.get(command) {
            Some(&i) => &mut self.items[i],
            None => {
                if self.items.len() >= self.capacity {
                    self.evict();
                }
                self.by_command
                    .insert(command.to_string(), self.items.len());
                self.items.push(Item {
                    command: command.to_string(),
                    count: 0,
                    last: entry.ts,
                    dirs: Vec::new(),
                    exit: None,
                });
                self.items.last_mut().expect("just pushed")
            }
        };
        item.count = item.count.saturating_add(1);
        item.last = item.last.max(entry.ts);
        if entry.exit.is_some() {
            item.exit = entry.exit;
        }
        if let Some(cwd) = entry.cwd {
            item.dirs.retain(|d| *d != cwd);
            item.dirs.insert(0, cwd);
            item.dirs.truncate(MAX_DIRS);
        }
    }

    /// Records the exit status of the most recent run of `command`.
    pub fn set_exit(&mut self, command: &str, exit: i32) {
        if let Some(&i) = self.by_command.get(command.trim_end()) {
            self.items[i].exit = Some(exit);
        }
    }

    /// Times `name` was used as the first word.
    pub fn command_uses(&self, name: &str) -> u32 {
        self.commands.get(name).copied().unwrap_or(0)
    }

    /// Best whole-line completion of `prefix` (fish-style autosuggestion).
    pub fn suggest(&self, prefix: &str, cwd: &Path, now: i64) -> Option<&str> {
        if prefix.trim().is_empty() {
            return None;
        }
        self.items
            .iter()
            .filter(|i| i.command.len() > prefix.len() && i.command.starts_with(prefix))
            .max_by(|a, b| {
                self.rank(a, cwd, now)
                    .total_cmp(&self.rank(b, cwd, now))
                    .then_with(|| a.last.cmp(&b.last))
            })
            .map(|i| i.command.as_str())
    }

    /// Unique commands, most relevant first; `needle` filters by fuzzy match.
    pub fn search(&self, needle: &str, cwd: &Path, now: i64, limit: usize) -> Vec<(&str, f64)> {
        let mut out: Vec<_> = self
            .items
            .iter()
            .filter_map(|i| {
                let fuzzy = crate::rank::score(needle, &i.command)?.0 as f64;
                Some((i.command.as_str(), self.rank(i, cwd, now) * 100.0 + fuzzy))
            })
            .collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(limit);
        out
    }

    /// Unique commands newest first (↑ browsing).
    pub fn recent(&self, limit: usize) -> Vec<&str> {
        let mut items: Vec<_> = self.items.iter().collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.last));
        items
            .into_iter()
            .take(limit)
            .map(|i| i.command.as_str())
            .collect()
    }

    /// Directories commands ran in, most recent first, with their last use.
    pub fn recent_dirs(&self, limit: usize) -> Vec<(&Path, i64)> {
        let mut seen: HashMap<&Path, i64> = HashMap::new();
        for item in &self.items {
            for dir in &item.dirs {
                let last = seen.entry(dir.as_path()).or_insert(item.last);
                *last = (*last).max(item.last);
            }
        }
        let mut out: Vec<_> = seen.into_iter().collect();
        out.sort_by_key(|(p, t)| (std::cmp::Reverse(*t), *p));
        out.truncate(limit);
        out
    }

    /// Frecency with a same-directory bonus and a penalty for last-run failures.
    fn rank(&self, item: &Item, cwd: &Path, now: i64) -> f64 {
        let age_hours = ((now - item.last).max(0) as f64) / 3600.0;
        let recency = 1.0 / (1.0 + age_hours / 24.0);
        let mut score = (1.0 + f64::from(item.count)).ln() + 2.0 * recency;
        if item.dirs.first().is_some_and(|d| d == cwd) {
            score += 1.5;
        } else if item.dirs.iter().any(|d| d == cwd) {
            score += 0.75;
        }
        if item.exit.is_some_and(|e| e != 0) {
            score -= 1.0;
        }
        score
    }

    /// Drops the least recently used tenth (amortized O(1) per push).
    fn evict(&mut self) {
        let drop = (self.capacity / 10).max(1);
        self.items.sort_by_key(|i| std::cmp::Reverse(i.last));
        self.items.truncate(self.items.len().saturating_sub(drop));
        self.by_command = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| (item.command.clone(), i))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(command: &str, cwd: &str, ts: i64) -> HistoryEntry {
        HistoryEntry {
            command: command.into(),
            cwd: Some(cwd.into()),
            ts,
            exit: None,
        }
    }

    #[test]
    fn suggests_frequent_and_local_commands() {
        let mut h = HistoryIndex::default();
        h.extend([
            entry("git status", "/a", 10),
            entry("git stash pop", "/b", 20),
            entry("git status", "/a", 30),
            entry("cargo test", "/a", 40),
        ]);
        assert_eq!(h.len(), 3);
        assert_eq!(h.suggest("git st", Path::new("/a"), 50), Some("git status"));
        assert_eq!(
            h.suggest("git st", Path::new("/b"), 50),
            Some("git stash pop")
        );
        assert_eq!(h.suggest("git status", Path::new("/a"), 50), None);
        assert_eq!(h.command_uses("git"), 3);
        assert_eq!(h.recent(2), ["cargo test", "git status"]);
        assert_eq!(h.recent_dirs(5)[0], (Path::new("/a"), 40));
        h.set_exit("git stash pop", 1);
        h.push(entry("git stash pop", "/a", 31));
        assert_eq!(h.suggest("git st", Path::new("/a"), 50), Some("git status"));
    }

    #[test]
    fn capacity_evicts_oldest() {
        let mut h = HistoryIndex::new(10);
        for i in 0..25 {
            h.push(entry(&format!("cmd {i}"), "/", i));
        }
        assert!(h.len() <= 10);
        assert_eq!(h.recent(1), ["cmd 24"]);
        assert!(h.search("cmd 2", Path::new("/"), 30, 5).len() <= 5);
    }
}
