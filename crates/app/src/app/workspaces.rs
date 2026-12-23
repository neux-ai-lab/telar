//! Workspace persistence and lifecycle operations.
use super::*;

impl Telar {
    // ---------- workspaces ----------

    pub fn active_ws(&self) -> Option<&WorkspaceState> {
        self.workspaces.get(self.active)
    }

    pub(crate) fn saved_workspace_name_matches_exact(&self, name: &str) -> Option<i64> {
        let name = name.trim();
        self.closed
            .iter()
            .find(|workspace| workspace.name.eq_ignore_ascii_case(name))
            .map(|workspace| workspace.id)
    }

    pub fn activate_workspace(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.workspaces.len() {
            return;
        }
        self.workspace_menu = None;
        // Switching workspace leaves the agent dashboard and Home.
        self.dashboard = None;
        self.home.open = false;
        self.home.menu = None;
        self.active = idx;
        self.show_workspace_menu = false;
        self.command_input.update(cx, |input, cx| {
            input.clear(cx);
        });
        if let Err(err) = self
            .store
            .set("active_workspace", &self.workspaces[idx].rec.id.to_string())
        {
            self.banner = Some((true, format!("Could not save active workspace: {err}")));
        }
        if !self.workspaces[idx].loaded {
            let recs = match self.store.terminals(self.workspaces[idx].rec.id) {
                Ok(records) => records,
                Err(err) => {
                    self.banner = Some((true, format!("Could not load saved terminals: {err}")));
                    cx.notify();
                    return;
                }
            };
            self.workspaces[idx].loaded = true;
            if recs.is_empty() {
                let start = std::env::current_dir()
                    .ok()
                    .filter(|d| d != Path::new("/"))
                    .unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
                self.spawn_terminal(idx, start, None, window, cx);
            } else {
                for rec in recs {
                    self.spawn_terminal(idx, rec.home.clone(), Some(rec), window, cx);
                }
                // Restore the saved split layout.
                let ws = &mut self.workspaces[idx];
                ws.restore_layout();
            }
        }
        for id in &self.workspaces[idx].terminals {
            if let Some(entry) = self.terms.get_mut(id) {
                entry.tracker.seen = true;
            }
        }
        self.editor.full = false;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Moves terminals (with their running programs) to the open workspace
    /// `dest`, then shows the last one there.
    pub(crate) fn move_terminals(
        &mut self,
        ids: &[i64],
        dest: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dest_idx) = self.workspaces.iter().position(|w| w.rec.id == dest) else {
            return;
        };
        // Load the destination first: loading spawns its saved terminals, and
        // the moved ones are already running.
        if !self.workspaces[dest_idx].loaded {
            self.activate_workspace(dest_idx, window, cx);
        }
        let mut moved = Vec::new();
        for &id in ids {
            let Some(src) = self
                .workspaces
                .iter()
                .position(|w| w.terminals.contains(&id))
            else {
                continue;
            };
            if src == dest_idx {
                continue;
            }
            if let Err(err) = self.store.move_terminal(id, dest) {
                self.banner = Some((true, format!("Could not move the terminal: {err}")));
                break;
            }
            self.workspaces[src].remove_terminal(id);
            self.workspaces[dest_idx].terminals.push(id);
            self.home_terminal_moved(id, dest);
            moved.push(id);
        }
        let Some(&last) = moved.last() else {
            cx.notify();
            return;
        };
        self.save_layouts();
        let name = self.workspaces[dest_idx].rec.name.clone();
        self.banner = Some((
            false,
            match moved.len() {
                1 => format!("Moved the terminal to «{name}»"),
                n => format!("Moved {n} terminals to «{name}»"),
            },
        ));
        self.show_terminal(last, window, cx);
        cx.notify();
    }

    /// Moves terminals to a new workspace named after the folder of the first.
    pub(crate) fn move_terminals_to_new_workspace(
        &mut self,
        ids: &[i64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = ids
            .first()
            .and_then(|id| self.terms.get(id))
            .and_then(|e| e.cwd.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| self.next_workspace_name());
        if let Some(idx) = self.new_empty_workspace(&name) {
            let dest = self.workspaces[idx].rec.id;
            self.move_terminals(ids, dest, window, cx);
        }
    }

    /// "Move to …" menu entries for terminals `ids`: every other open workspace,
    /// then a new one.
    pub(crate) fn move_menu_items(&self, ids: &[i64]) -> Vec<(String, i64)> {
        let here: Vec<i64> = self
            .workspaces
            .iter()
            .filter(|w| ids.iter().any(|id| w.terminals.contains(id)))
            .map(|w| w.rec.id)
            .collect();
        self.workspaces
            .iter()
            .filter(|w| !here.contains(&w.rec.id))
            .map(|w| (w.rec.name.clone(), w.rec.id))
            .collect()
    }

    pub fn new_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(
            ModalKind::NewWorkspace,
            "New workspace",
            "Search or name workspace",
            "",
            window,
            cx,
        );
    }

    pub(crate) fn next_workspace_name(&self) -> String {
        default_workspace_name(
            self.workspaces
                .iter()
                .map(|workspace| workspace.rec.name.clone())
                .chain(self.closed.iter().map(|workspace| workspace.name.clone())),
        )
    }

    pub(crate) fn saved_workspace_matches(&self, query: &str) -> Vec<i64> {
        let query = query.trim().to_lowercase();
        self.closed
            .iter()
            .filter(|workspace| query.is_empty() || workspace.name.to_lowercase().contains(&query))
            .map(|workspace| workspace.id)
            .collect()
    }

    pub fn add_workspace(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.unique_workspace_name(name);
        match self.store.add_workspace(&name) {
            Ok(rec) => {
                self.workspaces.push(WorkspaceState {
                    rec,
                    terminals: vec![],
                    panes: vec![],
                    focused_pane: 0,
                    loaded: false,
                });
                // First terminal of a new workspace starts in ~.
                let idx = self.workspaces.len() - 1;
                self.workspaces[idx].loaded = true;
                let home = dirs::home_dir().unwrap_or_default();
                self.spawn_terminal(idx, home, None, window, cx);
                self.activate_workspace(idx, window, cx);
            }
            Err(e) => self.banner = Some((true, format!("Could not create workspace: {e}"))),
        }
    }

    pub(super) fn unique_workspace_name(&self, requested: &str) -> String {
        let requested = requested.trim();
        let requested = if requested.is_empty() {
            "Workspace"
        } else {
            requested
        };
        let taken: std::collections::HashSet<String> = self
            .workspaces
            .iter()
            .map(|workspace| workspace.rec.name.trim().to_lowercase())
            .chain(
                self.closed
                    .iter()
                    .map(|workspace| workspace.name.trim().to_lowercase()),
            )
            .collect();
        if !taken.contains(&requested.to_lowercase()) {
            return requested.to_string();
        }
        let mut suffix = 2;
        loop {
            let candidate = format!("{requested} {suffix}");
            if !taken.contains(&candidate.to_lowercase()) {
                return candidate;
            }
            suffix += 1;
        }
    }

    /// Native folder picker → new terminal there, in the current workspace.
    pub fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open terminal here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |t, window, cx| t.new_terminal(Some(path), window, cx));
        })
        .detach();
    }

    pub(super) fn save_layouts(&mut self) {
        for ws in self.workspaces.iter().filter(|w| w.loaded) {
            let cur = (ws.panes.clone(), ws.focused_pane);
            if self.saved_layouts.get(&ws.rec.id) != Some(&cur) {
                match self.store.save_layout(ws.rec.id, &cur.0, cur.1) {
                    Ok(()) => {
                        self.saved_layouts.insert(ws.rec.id, cur);
                    }
                    Err(err) => eprintln!("telar: could not save workspace layout: {err}"),
                }
            }
        }
    }

    /// Close (keeps everything saved, can be reopened) or delete a workspace.
    pub fn close_workspace(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(idx) else {
            return;
        };
        let name = ws.rec.name.clone();
        let id = ws.rec.id;
        self.open_modal(
            ModalKind::CloseWorkspace(id),
            &format!("Workspace «{name}»"),
            "",
            "",
            window,
            cx,
        );
    }

    pub fn do_close_workspace(
        &mut self,
        idx: usize,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.workspaces.len() {
            return;
        }
        self.save_layouts();
        let id = self.workspaces[idx].rec.id;
        let result = if delete {
            self.store.remove_workspace(id)
        } else {
            self.store.set_workspace_closed(id, true)
        };
        if let Err(err) = result {
            self.banner = Some((true, format!("Could not close workspace: {err}")));
            cx.notify();
            return;
        }
        let mut ws = self.workspaces.remove(idx);
        if idx < self.active {
            self.active -= 1;
        }
        self.saved_layouts.remove(&ws.rec.id);
        // Drop the live terminals without deleting their saved records.
        for id in &ws.terminals {
            self.stop_terminal_processes(*id, cx);
            self.forget_terminal(*id);
        }
        if delete {
            self.reorder.forget_workspace(id);
            self.ws_colors.remove(&id);
            self.ws_icons.remove(&id);
            self.banner = Some((false, format!("Workspace «{}» deleted", ws.rec.name)));
        } else {
            ws.rec.panes = ws.panes.clone();
            ws.rec.focused_pane = ws.focused_pane;
            ws.rec.closed = true;
            self.banner = Some((
                false,
                format!(
                    "Workspace «{}» closed. Reopen it from «Saved».",
                    ws.rec.name
                ),
            ));
            self.closed.push(ws.rec);
            self.show_closed = true;
        }
        if self.workspaces.is_empty() {
            self.active = 0;
            window.focus(&self.focus);
            cx.notify();
        } else {
            self.activate_workspace(self.active.min(self.workspaces.len() - 1), window, cx);
        }
    }

    pub fn reopen_workspace(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pos) = self.closed.iter().position(|w| w.id == id) else {
            return;
        };
        let sort = match self.store.reopen_workspace_at_end(id) {
            Ok(sort) => sort,
            Err(err) => {
                self.banner = Some((true, format!("Could not reopen workspace: {err}")));
                cx.notify();
                return;
            }
        };
        let mut rec = self.closed.remove(pos);
        rec.sort = sort;
        rec.closed = false;
        self.workspaces.push(WorkspaceState {
            rec,
            terminals: vec![],
            panes: vec![],
            focused_pane: 0,
            loaded: false,
        });
        let idx = self.workspaces.len() - 1;
        self.activate_workspace(idx, window, cx);
    }

    pub fn delete_closed_workspace(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.closed.iter().find(|workspace| workspace.id == id) else {
            return;
        };
        let name = workspace.name.clone();
        self.open_modal(
            ModalKind::DeleteClosedWorkspace(id),
            &format!("Delete saved workspace «{name}»?"),
            "",
            "",
            window,
            cx,
        );
    }

    pub(crate) fn do_delete_closed_workspace(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(pos) = self.closed.iter().position(|workspace| workspace.id == id) else {
            return;
        };
        if let Err(err) = self.store.remove_workspace(id) {
            self.banner = Some((true, format!("Could not delete workspace: {err}")));
            cx.notify();
            return;
        }
        let workspace = self.closed.remove(pos);
        self.reorder.forget_workspace(id);
        self.ws_colors.remove(&id);
        self.ws_icons.remove(&id);
        self.banner = Some((
            false,
            format!("Saved workspace «{}» deleted permanently", workspace.name),
        ));
        cx.notify();
    }

    pub fn cycle_workspace(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.workspaces.len() as isize;
        if n > 0 {
            let idx = (self.active as isize + delta).rem_euclid(n) as usize;
            self.activate_workspace(idx, window, cx);
        }
    }
}

fn default_workspace_name(names: impl IntoIterator<Item = String>) -> String {
    let taken: std::collections::HashSet<String> = names
        .into_iter()
        .map(|name| name.trim().to_lowercase())
        .collect();
    if !taken.contains("workspace") {
        return "Workspace".into();
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("Workspace {suffix}");
        if !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::default_workspace_name;

    #[test]
    fn default_workspace_name_skips_taken_names() {
        assert_eq!(default_workspace_name(Vec::<String>::new()), "Workspace");
        assert_eq!(
            default_workspace_name(vec!["Workspace".into(), "Workspace 3".into()]),
            "Workspace 2"
        );
        assert_eq!(
            default_workspace_name(vec![" workspace ".into(), "WORKSPACE 2".into()]),
            "Workspace 3"
        );
    }
}
