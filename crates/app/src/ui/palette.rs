//! Command palette: searchable commands, workspaces and ports.
use super::*;

#[derive(Clone)]
enum Cmd {
    TabsAll,
    TabsGrouped,
    ToggleSidebar,
    ToggleAgentPanel,
    WorkspaceColor,
    NewWorkspace,
    RenameWorkspace,
    CloseWorkspace,
    GoToWorkspace(usize),
    Split,
    SinglePane,
    NewTerminal,
    OpenFolder,
    NewWorktree(std::path::PathBuf),
    OpenInZed,
    GoToTerminal(i64),
    InstallHooks,
}

struct Entry {
    label: String,
    group: &'static str,
    key: &'static str,
    cmd: Cmd,
}

fn matches(query: &str, label: &str, group: &str) -> bool {
    let haystack = format!("{label} {group}").to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

impl Telar {
    pub(super) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_commands = true;
        self.palette_input.update(cx, |input, cx| input.clear(cx));
        let focus = gpui::Focusable::focus_handle(self.palette_input.read(cx), cx);
        window.focus(&focus);
        cx.notify();
    }

    pub(crate) fn close_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_commands = false;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let e = |label: &str, group, key, cmd| Entry {
            label: label.to_string(),
            group,
            key,
            cmd,
        };
        let ws = self.active_ws();
        let name = ws.map(|w| w.rec.name.clone()).unwrap_or_default();
        let mut all = vec![
            e("Tabs: show all workspaces", "View", "", Cmd::TabsAll),
            e("Tabs: group into a selector", "View", "", Cmd::TabsGrouped),
            e(
                "Show/hide workspace panel",
                "View",
                "⌘⌥B",
                Cmd::ToggleSidebar,
            ),
            e(
                "Show/hide agent panel",
                "View",
                "⌘⌥I",
                Cmd::ToggleAgentPanel,
            ),
            e("New workspace", "Workspace", "⌘N", Cmd::NewWorkspace),
        ];
        if ws.is_some() {
            all.extend([
                e(
                    &format!("Change color of {name}"),
                    "Workspace",
                    "",
                    Cmd::WorkspaceColor,
                ),
                e(
                    &format!("Rename {name}"),
                    "Workspace",
                    "",
                    Cmd::RenameWorkspace,
                ),
                e(
                    &format!("Close {name}"),
                    "Workspace",
                    "",
                    Cmd::CloseWorkspace,
                ),
                e("Split pane", "Pane", "⌘D", Cmd::Split),
                e(
                    "Single pane (keep terminals running)",
                    "Pane",
                    "",
                    Cmd::SinglePane,
                ),
                e(
                    &format!("New terminal in {name}"),
                    "Terminal",
                    "⌘T",
                    Cmd::NewTerminal,
                ),
                e(
                    "Open folder in a terminal…",
                    "Terminal",
                    "⌘O",
                    Cmd::OpenFolder,
                ),
                e(&format!("Open {name} in Zed"), "Zed", "⌘⇧E", Cmd::OpenInZed),
            ]);
        }
        if let Some(ws) = ws {
            for repo in self.ws_repos(ws) {
                let repo_name = repo
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                all.push(e(
                    &format!("New worktree in {repo_name}…"),
                    "Project",
                    "",
                    Cmd::NewWorktree(repo),
                ));
            }
        }
        all.extend(
            self.workspaces
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != self.active)
                .map(|(i, w)| {
                    e(
                        &format!("Go to {}", w.rec.name),
                        "Workspace",
                        "",
                        Cmd::GoToWorkspace(i),
                    )
                }),
        );
        if let Some(ws) = ws {
            all.extend(self.ws_ports(ws).0.into_iter().filter_map(|p| {
                let id = p.owner?;
                Some(e(
                    &format!(":{} {}", p.port, self.display_name(id, cx)),
                    "Port",
                    "",
                    Cmd::GoToTerminal(id),
                ))
            }));
            all.extend(self.ws_agents(ws).into_iter().map(|(id, entry)| {
                let name = entry
                    .agent_name(&self.registry)
                    .map(str::to_string)
                    .unwrap_or_else(|| self.display_name(id, cx));
                e(&format!("Go to {name}"), "Agent", "", Cmd::GoToTerminal(id))
            }));
        }
        if !self.hooks_status.all() {
            all.push(e("Install agent hooks…", "Agents", "", Cmd::InstallHooks));
        }
        all
    }

    fn filtered(&self, cx: &Context<Self>) -> Vec<Entry> {
        let query = self.palette_input.read(cx).text().trim().to_string();
        self.entries(cx)
            .into_iter()
            .filter(|e| matches(&query, &e.label, e.group))
            .collect()
    }

    pub(crate) fn run_first_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.filtered(cx).into_iter().next() {
            self.run_command(entry.cmd, window, cx);
        }
    }

    fn run_command(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        self.close_commands(window, cx);
        match cmd {
            Cmd::TabsAll => self.set_tabs_grouped(false, cx),
            Cmd::TabsGrouped => self.set_tabs_grouped(true, cx),
            Cmd::ToggleSidebar => self.toggle_sidebar(cx),
            Cmd::ToggleAgentPanel => self.toggle_inspector(cx),
            Cmd::WorkspaceColor => {
                if !self.show_sidebar {
                    self.toggle_sidebar(cx);
                }
                self.show_color_menu = true;
            }
            Cmd::NewWorkspace => self.new_workspace_dialog(window, cx),
            Cmd::RenameWorkspace => {
                if let Some(ws) = self.active_ws() {
                    let (id, name) = (ws.rec.id, ws.rec.name.clone());
                    self.open_modal(
                        ModalKind::RenameWorkspace(id),
                        "Rename workspace",
                        "name",
                        &name,
                        window,
                        cx,
                    );
                }
            }
            Cmd::CloseWorkspace => self.close_workspace(self.active, window, cx),
            Cmd::GoToWorkspace(i) => self.activate_workspace(i, window, cx),
            Cmd::Split => self.split_right(window, cx),
            Cmd::SinglePane => self.single_pane(window, cx),
            Cmd::NewTerminal => self.new_terminal(None, window, cx),
            Cmd::OpenFolder => self.open_folder_dialog(window, cx),
            Cmd::NewWorktree(repo) => self.open_modal(
                ModalKind::NewWorktree { repo },
                "New worktree",
                "branch name (e.g. feat/login)",
                "",
                window,
                cx,
            ),
            Cmd::OpenInZed => self.open_active_in_zed(cx),
            Cmd::GoToTerminal(id) => self.show_terminal(id, window, cx),
            Cmd::InstallHooks => self.install_hooks(window, cx),
        }
        cx.notify();
    }

    pub(super) fn render_commands(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_commands {
            return None;
        }
        let entries = self.filtered(cx);
        let empty = entries.is_empty();
        let rows = entries.into_iter().enumerate().map(|(i, entry)| {
            let cmd = entry.cmd.clone();
            div()
                .id(("cmd", i as u64))
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .min_h(px(40.))
                .px_3()
                .rounded(px(8.))
                .cursor_pointer()
                // Enter runs the first match: show it as selected.
                .when(i == 0, |d| d.bg(theme::glass(0.06)))
                .hover(|s| s.bg(theme::glass(0.08)))
                .child(div().flex_1().min_w_0().truncate().child(entry.label))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(ui::MUTED))
                        .child(entry.group),
                )
                .when(!entry.key.is_empty(), |d| d.child(kbd(entry.key)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_command(cmd.clone(), window, cx)
                }))
        });
        Some(
            div()
                .id("command-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(110.))
                .bg(c(0x05060a).opacity(0.35))
                .on_click(cx.listener(|this, _, window, cx| this.close_commands(window, cx)))
                .child(
                    div()
                        .id("command-menu")
                        .w(px(580.))
                        .flex()
                        .flex_col()
                        .rounded(px(14.))
                        .bg(c(ui::POPOVER).opacity(0.96))
                        .border_1()
                        .border_color(theme::glass(0.14))
                        .shadow_lg()
                        .overflow_hidden()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px_4()
                                .py(px(14.))
                                .border_b_1()
                                .border_color(theme::glass(0.08))
                                .child(icon(icons::SEARCH, 15., c(ui::MUTED)))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(15.))
                                        .child(self.palette_input.clone()),
                                )
                                .child(
                                    div()
                                        .id("command-esc")
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(theme::glass(0.14))
                                        .text_size(px(11.))
                                        .text_color(c(ui::MUTED))
                                        .cursor_pointer()
                                        .child("Esc")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_commands(window, cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("command-list")
                                .p(px(6.))
                                .max_h(px(360.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(rows)
                                .when(empty, |d| {
                                    d.child(
                                        div()
                                            .px_3()
                                            .py(px(14.))
                                            .text_color(c(ui::MUTED))
                                            .child("No results"),
                                    )
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn palette_matches_every_word_in_label_or_group() {
        assert!(matches("", "Split pane", "Pane"));
        assert!(matches("split", "Split pane", "Pane"));
        assert!(matches("PANE split", "Split pane", "Pane"));
        assert!(matches("port", ":3000 api", "Port"));
        assert!(!matches("zed split", "Split pane", "Pane"));
    }
}
