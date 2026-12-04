//! Background repository cache and discovery.
use super::*;

impl Telar {
    /// Resolve the repo of every terminal cwd (and re-read worktrees) in the background.
    pub fn refresh_repos(&mut self, force: bool, cx: &mut Context<Self>) {
        let mut cwds: Vec<PathBuf> = self.terms.values().map(|e| e.cwd.clone()).collect();
        cwds.sort();
        cwds.dedup();
        prune(&mut self.repo_of, &mut self.repos, &cwds);
        if self.repo_refresh.is_some() {
            return;
        }
        let unknown: Vec<PathBuf> = cwds
            .iter()
            .filter(|c| !self.repo_of.contains_key(*c))
            .cloned()
            .collect();
        let periodic = self.last_repo_refresh.elapsed() > REPO_REFRESH;
        if unknown.is_empty() && !periodic && !force {
            return;
        }
        let to_resolve = if periodic || force { cwds } else { unknown };
        let known: Vec<PathBuf> = self.repo_of.values().flatten().cloned().collect();
        self.last_repo_refresh = std::time::Instant::now();
        let git = self.git.clone();
        self.repo_refresh = Some(cx.spawn(async move |this, cx| {
            let (resolved, repos) = cx
                .background_executor()
                .spawn(async move {
                    let resolved: Vec<(PathBuf, Option<PathBuf>)> = to_resolve
                        .into_iter()
                        .map(|c| {
                            let r = git.main_repo(&c);
                            (c, r)
                        })
                        .collect();
                    let mut set: Vec<PathBuf> = known;
                    set.extend(resolved.iter().filter_map(|(_, r)| r.clone()));
                    set.sort();
                    set.dedup();
                    let repos: Vec<(PathBuf, Vec<Worktree>)> = set
                        .into_iter()
                        .map(|r| {
                            let w = git.worktrees(&r);
                            (r, w)
                        })
                        .collect();
                    (resolved, repos)
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let live: Vec<PathBuf> = t.terms.values().map(|e| e.cwd.clone()).collect();
                t.repo_of
                    .extend(resolved.into_iter().filter(|(cwd, _)| live.contains(cwd)));
                t.repos = repos.into_iter().collect();
                prune(&mut t.repo_of, &mut t.repos, &live);
                t.repo_refresh = None;
                t.track_tree_moves(cx);
                cx.notify();
            });
        }));
    }

    /// Repos used by the terminals of `ws`, in order of first appearance.
    pub fn ws_repos(&self, ws: &WorkspaceState) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = vec![];
        for id in &ws.terminals {
            let Some(e) = self.terms.get(id) else {
                continue;
            };
            if let Some(Some(r)) = self.repo_of.get(&e.cwd)
                && !out.contains(r)
            {
                out.push(r.clone());
            }
        }
        out
    }
}

fn prune(
    repo_of: &mut HashMap<PathBuf, Option<PathBuf>>,
    repos: &mut HashMap<PathBuf, Vec<Worktree>>,
    live: &[PathBuf],
) {
    repo_of.retain(|cwd, _| live.contains(cwd));
    let roots: std::collections::HashSet<_> = repo_of.values().flatten().collect();
    repos.retain(|root, _| roots.contains(root));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_does_not_retain_historical_directories_or_repositories() {
        let mut paths = HashMap::from([
            (PathBuf::from("/old"), Some(PathBuf::from("/old-repo"))),
            (PathBuf::from("/new"), Some(PathBuf::from("/new-repo"))),
        ]);
        let mut repos = HashMap::from([
            (PathBuf::from("/old-repo"), vec![]),
            (PathBuf::from("/new-repo"), vec![]),
        ]);
        prune(&mut paths, &mut repos, &[PathBuf::from("/new")]);
        assert_eq!(paths.len(), 1);
        assert_eq!(repos.len(), 1);
        prune(&mut paths, &mut repos, &[]);
        assert!(paths.is_empty() && repos.is_empty());
    }
}
