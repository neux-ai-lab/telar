//! Closing and reopening worktrees, and moving an agent to a new one.
//!
//! Closing only ends terminal sessions and hides the row. Telar never runs
//! `git worktree remove`, `git worktree prune` or `git branch -d/-D`, and never
//! deletes a worktree folder: the branch and its commits stay on disk.
use super::*;
use std::collections::HashSet;

const CLOSED_KEY: &str = "closed_worktrees";
/// Time an agent gets to stop after SIGINT before its terminal closes.
const AGENT_GRACE: Duration = Duration::from_millis(1500);
/// How long a moved or new terminal's row stays highlighted.
pub const TREE_FLASH: Duration = Duration::from_millis(1800);

pub fn load_closed(store: &Store) -> HashSet<PathBuf> {
    store
        .get(CLOSED_KEY)
        .map(|v| {
            v.lines()
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Right-click menu of a sidebar tree row.
pub struct TreeMenu {
    pub position: gpui::Point<gpui::Pixels>,
    pub items: Vec<(String, TreeAction)>,
}

#[derive(Clone)]
/// Actions of the tree menu (never a delete).
pub enum TreeAction {
    New(PathBuf),
    Open(PathBuf),
    Close(PathBuf),
    /// Move these terminals to an open workspace (by id).
    Move(Vec<i64>, i64),
    /// Move these terminals to a new workspace.
    MoveToNew(Vec<i64>),
}

impl Telar {
    fn save_closed(&mut self) {
        let mut paths: Vec<String> = self
            .closed_worktrees
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        paths.sort();
        if let Err(err) = self.store.set(CLOSED_KEY, &paths.join("\n")) {
            self.banner = Some((true, format!("Could not save closed worktrees: {err}")));
        }
    }

    /// Terminals of every workspace whose working copy is exactly `path`.
    pub(crate) fn terminals_in_worktree(&self, path: &Path) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .terms
            .keys()
            .copied()
            .filter(|id| self.worktree_path_of(*id).as_deref() == Some(path))
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The worktree (main checkout included) containing a terminal's cwd.
    pub(crate) fn worktree_path_of(&self, id: i64) -> Option<PathBuf> {
        let entry = self.terms.get(&id)?;
        let repo = self.repo_of.get(&entry.cwd)?.as_ref()?;
        self.repos
            .get(repo)?
            .iter()
            .filter(|w| entry.cwd.starts_with(&w.path))
            .max_by_key(|w| w.path.as_os_str().len())
            .map(|w| w.path.clone())
    }

    fn worktree_label(&self, path: &Path) -> String {
        self.repos
            .values()
            .flatten()
            .find(|w| w.path == path)
            .map(|w| w.label())
            .unwrap_or_else(|| path.display().to_string())
    }

    /// Closed worktrees of `repo` that still exist in `git worktree list`.
    pub(crate) fn closed_worktrees_of(&self, repo: &Path) -> Vec<(PathBuf, String)> {
        self.repos
            .get(repo)
            .into_iter()
            .flatten()
            .filter(|w| !w.is_main && self.closed_worktrees.contains(&w.path))
            .map(|w| (w.path.clone(), w.label()))
            .collect()
    }

    /// Ends the worktree's sessions (agents get SIGINT first) and hides it.
    pub(crate) fn close_worktree(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.terminals_in_worktree(&path);
        let label = self.worktree_label(&path);
        let agents: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                self.terms
                    .get(id)?
                    .agent_name(&self.registry)
                    .map(str::to_owned)
            })
            .collect();
        if agents.is_empty() {
            self.finish_close(path, ids, false, window, cx);
            return;
        }
        let names = join_names(&agents);
        let verb = if agents.len() == 1 { "is" } else { "are" };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("{names} {verb} still working in {label}. Close anyway?"),
            Some("The agent is asked to stop (Ctrl-C). The worktree, its branch and commits stay on disk."),
            &["Close", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |t, window, cx| {
                t.finish_close(path, ids, true, window, cx)
            });
        })
        .detach();
    }

    fn finish_close(
        &mut self,
        path: PathBuf,
        ids: Vec<i64>,
        stop_agents: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closed_worktrees.insert(path.clone());
        self.save_closed();
        let agent_pids: Vec<u32> = ids
            .iter()
            .filter_map(|id| self.terms.get(id)?.tracker.pid)
            .collect();
        if stop_agents {
            // Orderly stop: SIGINT, never SIGKILL.
            for pid in &agent_pids {
                telarterm_sys::interrupt(*pid);
            }
        }
        let label = self.worktree_label(&path);
        let git = self.git.clone();
        let delay = if stop_agents && !agent_pids.is_empty() {
            AGENT_GRACE
        } else {
            Duration::ZERO
        };
        cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let _ = this.update_in(cx, |t, window, cx| {
                for id in &ids {
                    t.close_terminal(*id, window, cx);
                }
                cx.notify();
            });
            let check = path.clone();
            let dirty = cx
                .background_executor()
                .spawn(async move { git.uncommitted(&check) })
                .await;
            let _ = this.update(cx, |t, cx| {
                // Informational only: nothing was deleted.
                if let Ok(n) = dirty
                    && n > 0
                {
                    let files = if n == 1 { "file" } else { "files" };
                    t.banner = Some((
                        false,
                        format!("{n} uncommitted {files} remain in {label}. Nothing was deleted."),
                    ));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Highlights the sidebar row of every terminal that was just added or that
    /// moved to another working copy (a `cd`), so the eye finds where it went.
    pub(crate) fn track_tree_moves(&mut self, cx: &mut Context<Self>) {
        let mut now: HashMap<i64, PathBuf> = HashMap::new();
        for (id, entry) in &self.terms {
            // Until Git has classified the folder, its group is unknown: wait
            // rather than flash a row that is about to move again.
            match self.repo_of.get(&entry.cwd) {
                None => {
                    if let Some(prev) = self.tree_seen.as_ref().and_then(|seen| seen.get(id)) {
                        now.insert(*id, prev.clone());
                    }
                }
                Some(None) => {
                    now.insert(*id, entry.cwd.clone());
                }
                Some(Some(_)) => {
                    let path = self
                        .worktree_path_of(*id)
                        .unwrap_or_else(|| entry.cwd.clone());
                    now.insert(*id, path);
                }
            }
        }
        let started = std::time::Instant::now();
        let mut flashed = false;
        if let Some(seen) = &self.tree_seen {
            for (id, path) in &now {
                if seen.get(id) != Some(path) {
                    self.tree_flash_seq += 1;
                    self.tree_flash.insert(*id, (started, self.tree_flash_seq));
                    flashed = true;
                }
            }
        }
        // The first pass only learns where everything is: no flash at launch.
        self.tree_seen = Some(now);
        self.tree_flash
            .retain(|id, (at, _)| self.terms.contains_key(id) && at.elapsed() < TREE_FLASH);
        if flashed {
            cx.notify();
        }
    }

    /// Shows a closed worktree again with a fresh terminal in it.
    pub(crate) fn reopen_worktree(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed_worktrees.remove(&path) {
            self.save_closed();
        }
        self.new_terminal(Some(path), window, cx);
    }

    /// A worktree with live terminals is always shown, closed or not.
    pub(crate) fn worktree_visible(&self, path: &Path, listed: &[i64]) -> bool {
        !self.closed_worktrees.contains(path)
            || listed
                .iter()
                .any(|id| self.worktree_path_of(*id).as_deref() == Some(path))
    }

    /// Two agents in one working copy: offer a new worktree for the later one.
    pub(crate) fn move_agent_to_worktree(
        &mut self,
        repo: PathBuf,
        terminal: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = self
            .terms
            .get(&terminal)
            .and_then(|e| e.tracker.agent_id.as_deref())
            .and_then(|id| self.registry.get(id))
        else {
            return;
        };
        let launch = def.binaries.first().cloned();
        let initial = format!("{}-work", def.id);
        self.open_modal(
            ModalKind::NewWorktree { repo, launch },
            &format!("Move {} to a new worktree", def.name),
            "branch name (e.g. feat/login)",
            &initial,
            window,
            cx,
        );
    }

    pub(crate) fn open_tree_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        items: Vec<(String, TreeAction)>,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        self.tree_menu = Some(TreeMenu { position, items });
        cx.notify();
    }

    pub(crate) fn run_tree_action(
        &mut self,
        action: TreeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree_menu = None;
        match action {
            TreeAction::New(repo) => self.open_modal(
                ModalKind::NewWorktree { repo, launch: None },
                "New worktree",
                "branch name (e.g. feat/login)",
                "",
                window,
                cx,
            ),
            TreeAction::Open(path) => self.reopen_worktree(path, window, cx),
            TreeAction::Close(path) => self.close_worktree(path, window, cx),
            TreeAction::Move(ids, dest) => self.move_terminals(&ids, dest, window, cx),
            TreeAction::MoveToNew(ids) => self.move_terminals_to_new_workspace(&ids, window, cx),
        }
        cx.notify();
    }
}

/// "Claude Code", "Claude Code and Codex", "A, B and C".
pub fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_naturally() {
        let n = |v: &[&str]| join_names(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&["Claude Code"]), "Claude Code");
        assert_eq!(n(&["Claude Code", "Codex"]), "Claude Code and Codex");
        assert_eq!(n(&["A", "B", "C"]), "A, B and C");
    }
}
