//! Workspace persistence and lifecycle operations.
use super::*;

impl Telar {
    // ---------- workspaces ----------

    pub fn active_ws(&self) -> Option<&WorkspaceState> {
        self.workspaces.get(self.active)
    }

    pub fn activate_workspace(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.workspaces.len() {
            return;
        }
        self.workspace_menu = None;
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
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn new_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.workspaces.len() + 1;
        self.open_modal(
            ModalKind::NewWorkspace,
            "New workspace",
            "terminal group name",
            &format!("Workspace {n}"),
            window,
            cx,
        );
    }

    pub fn add_workspace(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.add_workspace(name) {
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
        let workspace_id = ws.rec.id;
        let busy = ws
            .terminals
            .iter()
            .filter(|id| self.terms.get(id).is_some_and(|e| e.fg.is_some()))
            .count();
        let detail = if busy > 0 {
            format!(
                "Closing saves its {} terminals (folders, names, and layout) so you can reopen it later; {busy} running processes will stop.\nDeleting removes it permanently.",
                ws.terminals.len()
            )
        } else {
            format!(
                "Closing saves its {} terminals (folders, names, and layout) so you can reopen it later.\nDeleting removes it permanently.",
                ws.terminals.len()
            )
        };
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("Workspace «{name}»"),
            Some(&detail),
            &["Close", "Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.unwrap_or(2);
            if choice == 2 {
                return;
            }
            let _ = this.update_in(cx, |t, window, cx| {
                // Workspace indexes can change while a native prompt is open.
                if let Some(idx) = t.workspaces.iter().position(|w| w.rec.id == workspace_id) {
                    t.do_close_workspace(idx, choice == 1, window, cx);
                }
            });
        })
        .detach();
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
                    "Workspace «{}» closed. Reopen it from «Closed».",
                    ws.rec.name
                ),
            ));
            self.closed.push(ws.rec);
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

    pub fn cycle_workspace(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.workspaces.len() as isize;
        if n > 0 {
            let idx = (self.active as isize + delta).rem_euclid(n) as usize;
            self.activate_workspace(idx, window, cx);
        }
    }
}
