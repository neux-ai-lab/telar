//! Command palette: searchable commands, workspaces and ports.
use super::*;

#[derive(Clone)]
enum Cmd {
    Settings,
    TabsAll,
    TabsGrouped,
    ToggleSidebar,
    ToggleAgentPanel,
    OpenInbox,
    ToggleDashboard,
    OpenHome,
    MoveTerminal(i64),
    MoveTerminalToNew,
    ToggleKeepAwake,
    WorkspaceColor,
    NewWorkspace,
    RenameWorkspace,
    CloseWorkspace,
    Split,
    SinglePane,
    NewTerminal,
    OpenFolder,
    NewWorktree(std::path::PathBuf),
    OpenWorktree(std::path::PathBuf),
    OpenInZed,
    GoToTerminal(i64),
    GoToPort(PortInfo),
    InstallHooks,
    ToggleRawInput,
    ToggleSimpleMode,
    ToggleShellIntegration,
    Onboarding,
}

struct Entry {
    label: String,
    detail: Option<String>,
    group: &'static str,
    key: &'static str,
    cmd: Cmd,
}

struct PaletteSection {
    title: String,
    parent: Option<String>,
    entries: Vec<Entry>,
}

struct PaletteQuery {
    text: String,
    workspace: Option<String>,
    commands: bool,
}

fn parse_palette_query(query: &str) -> PaletteQuery {
    let query = query.trim();
    if let Some(commands) = query.strip_prefix('>') {
        return PaletteQuery {
            text: commands.trim().to_string(),
            workspace: None,
            commands: true,
        };
    }
    if let Some((workspace, text)) = query.split_once(':') {
        return PaletteQuery {
            text: text.trim().to_string(),
            workspace: Some(workspace.trim().to_string()),
            commands: false,
        };
    }
    PaletteQuery {
        text: query.to_string(),
        workspace: None,
        commands: false,
    }
}

fn path_label(path: &std::path::Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(relative) = path.strip_prefix(home)
    {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

fn short_location(path: &std::path::Path) -> String {
    let parts: Vec<_> = path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    parts
        .iter()
        .rev()
        .take(2)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join("/")
}

impl Telar {
    pub(super) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.show_hook_picker {
            return;
        }
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_commands = true;
        self.palette_input.update(cx, |input, cx| input.clear(cx));
        self.palette_selected = 0;
        let focus = gpui::Focusable::focus_handle(self.palette_input.read(cx), cx);
        window.focus(&focus);
        cx.notify();
    }

    pub(crate) fn close_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_commands = false;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn sections(&self, cx: &Context<Self>, query: &PaletteQuery) -> Vec<PaletteSection> {
        let e = |label: &str, group, key, cmd| Entry {
            label: label.to_string(),
            detail: None,
            group,
            key,
            cmd,
        };
        let mut sections = Vec::new();
        let mut other_sections: Vec<PaletteSection> = Vec::new();
        let commands_mode = query.commands;
        let mut workspace_order = Vec::with_capacity(self.workspaces.len());
        if self.active < self.workspaces.len() {
            workspace_order.push(self.active);
        }
        workspace_order.extend((0..self.workspaces.len()).filter(|index| *index != self.active));

        if !commands_mode {
            for workspace_index in workspace_order {
                let ws = &self.workspaces[workspace_index];
                if query.workspace.as_deref().is_some_and(|filter| {
                    telarterm_complete::rank::query_score(filter, &ws.rec.name).is_none()
                }) {
                    continue;
                }
                let section_start = sections.len();
                let parent = if workspace_index == self.active {
                    format!("Current Workspace · {}", ws.rec.name)
                } else {
                    format!("Workspace · {}", ws.rec.name)
                };

                {
                    let terminals: Vec<_> = ws
                        .terminals
                        .iter()
                        .map(|id| {
                            let terminal = self.terms.get(id);
                            let label = terminal
                                .map(|term| path_label(&term.cwd))
                                .unwrap_or_else(|| self.display_name(*id, cx));
                            let mut entry = e(&label, "Terminal", "", Cmd::GoToTerminal(*id));
                            entry.detail = terminal
                                .and_then(|term| {
                                    term.rec
                                        .name
                                        .clone()
                                        .or_else(|| term.running_command.clone())
                                        .or_else(|| Some(self.display_name(*id, cx)))
                                })
                                .filter(|detail| detail != &label);
                            entry
                        })
                        .collect();
                    if !terminals.is_empty() {
                        sections.push(PaletteSection {
                            title: "Terminals".into(),
                            parent: Some(parent.clone()),
                            entries: terminals,
                        });
                    }
                }

                {
                    let ports: Vec<_> = self
                        .ws_ports(ws)
                        .0
                        .into_iter()
                        .map(|port| {
                            let mut entry = e(
                                &format!(":{} · {}", port.port, port.name),
                                "Port",
                                "",
                                Cmd::GoToPort(port.clone()),
                            );
                            entry.detail = Some(super::ports::port_summary(port));
                            entry
                        })
                        .collect();
                    if !ports.is_empty() {
                        sections.push(PaletteSection {
                            title: "Ports".into(),
                            parent: Some(parent.clone()),
                            entries: ports,
                        });
                    }
                }

                {
                    let agents: Vec<_> = self
                        .ws_agents(ws)
                        .into_iter()
                        .map(|(id, entry)| {
                            let name = entry
                                .agent_name(&self.registry)
                                .map(str::to_string)
                                .unwrap_or_else(|| self.display_name(id, cx));
                            let location = self
                                .terms
                                .get(&id)
                                .map(|term| short_location(&term.cwd))
                                .filter(|location| !location.is_empty())
                                .unwrap_or_else(|| self.display_name(id, cx));
                            let mut item = e(
                                &format!("{name}: {location}"),
                                "Agent",
                                "",
                                Cmd::GoToTerminal(id),
                            );
                            item.detail = Some(entry.tracker.state.label().into());
                            item
                        })
                        .collect();
                    if !agents.is_empty() {
                        sections.push(PaletteSection {
                            title: "Agents".into(),
                            parent: Some(parent),
                            entries: agents,
                        });
                    }
                }
                if workspace_index != self.active {
                    for section in sections.drain(section_start..) {
                        let grouped = other_sections
                            .iter_mut()
                            .find(|item| item.title == section.title);
                        if let Some(grouped) = grouped {
                            grouped
                                .entries
                                .extend(section.entries.into_iter().map(|mut entry| {
                                    entry.label = format!("{} · {}", ws.rec.name, entry.label);
                                    entry
                                }));
                        } else {
                            other_sections.push(PaletteSection {
                                title: section.title,
                                parent: Some("Other Workspaces".into()),
                                entries: section
                                    .entries
                                    .into_iter()
                                    .map(|mut entry| {
                                        entry.label = format!("{} · {}", ws.rec.name, entry.label);
                                        entry
                                    })
                                    .collect(),
                            });
                        }
                    }
                }
            }
            sections.sort_by_key(|section| match section.title.as_str() {
                "Terminals" => 0,
                "Agents" => 1,
                "Ports" => 2,
                _ => 3,
            });
            other_sections.sort_by_key(|section| match section.title.as_str() {
                "Terminals" => 0,
                "Agents" => 1,
                "Ports" => 2,
                _ => 3,
            });
            sections.extend(other_sections);
        }

        let ws = self.active_ws();
        let mut commands = vec![
            e("Settings…", "Telar", "⌘,", Cmd::Settings),
            e("Welcome tour…", "Telar", "", Cmd::Onboarding),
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
            e(
                &match self.inbox.inbox.open_count() {
                    0 => "Open agent inbox".to_string(),
                    n => format!("Open agent inbox ({n} open)"),
                },
                "Agents",
                "",
                Cmd::OpenInbox,
            ),
            e("Go to Home", "View", "", Cmd::OpenHome),
            e(
                if self.dashboard_open() {
                    "Close agent dashboard"
                } else {
                    "Open agent dashboard"
                },
                "View",
                "⌘⌥A",
                Cmd::ToggleDashboard,
            ),
            e(
                if self.awake.is_on() {
                    "Allow screen to sleep"
                } else {
                    "Keep screen awake"
                },
                "Telar",
                "",
                Cmd::ToggleKeepAwake,
            ),
            e("New workspace", "Workspace", "⌘N", Cmd::NewWorkspace),
        ];
        if commands_mode && let Some(ws) = ws {
            let name = ws.rec.name.clone();
            commands.extend([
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
                e(
                    "Toggle raw shell input (native shell keys)",
                    "Terminal",
                    "⌘⇧I",
                    Cmd::ToggleRawInput,
                ),
                e(
                    if self.appearance.simple_mode {
                        "Turn off simple mode"
                    } else {
                        "Turn on simple mode (hide files and changes)"
                    },
                    "View",
                    "",
                    Cmd::ToggleSimpleMode,
                ),
            ]);
            for repo in self.ws_repos(ws) {
                let repo_name = repo
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                for (path, label) in self.closed_worktrees_of(&repo) {
                    commands.push(e(
                        &format!("Open worktree {label} ({repo_name})"),
                        "Project",
                        "",
                        Cmd::OpenWorktree(path),
                    ));
                }
                commands.push(e(
                    &format!("New worktree in {repo_name}…"),
                    "Project",
                    "",
                    Cmd::NewWorktree(repo),
                ));
            }
        }
        if commands_mode {
            commands.push(e(
                if self.store.get("shell_integration").as_deref() == Some("false") {
                    "Enable shell integration (new terminals)"
                } else {
                    "Disable shell integration (new terminals)"
                },
                "Completions",
                "",
                Cmd::ToggleShellIntegration,
            ));
            commands.push(e("Install agent hooks…", "Agents", "", Cmd::InstallHooks));
            if let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) {
                for (name, dest) in self.move_menu_items(&[id]) {
                    commands.push(e(
                        &format!("Move terminal to «{name}»"),
                        "Terminal",
                        "",
                        Cmd::MoveTerminal(dest),
                    ));
                }
                commands.push(e(
                    "Move terminal to a new workspace",
                    "Terminal",
                    "",
                    Cmd::MoveTerminalToNew,
                ));
            }
            sections.push(PaletteSection {
                title: "Commands".into(),
                parent: None,
                entries: commands,
            });
        }
        sections
    }

    /// Fuzzy-ranked entries (same matcher as composer completions); stable for ties.
    fn filtered(&self, cx: &Context<Self>) -> Vec<PaletteSection> {
        let query = parse_palette_query(self.palette_input.read(cx).text());
        let mut sections = self.sections(cx, &query);
        if query.text.is_empty() {
            return sections;
        }
        for section in &mut sections {
            let mut scored: Vec<(u32, Entry)> = section
                .entries
                .drain(..)
                .filter_map(|entry| {
                    let score = telarterm_complete::rank::query_score(
                        &query.text,
                        &format!(
                            "{} {} {} {}",
                            entry.label,
                            entry.group,
                            section.title,
                            section.parent.as_deref().unwrap_or_default()
                        ),
                    )?;
                    Some((score, entry))
                })
                .collect();
            scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            section.entries = scored.into_iter().map(|(_, entry)| entry).collect();
        }
        sections.retain(|section| !section.entries.is_empty());
        sections
    }

    /// Runs the highlighted entry (Enter).
    pub(crate) fn run_first_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.palette_selected;
        if let Some(entry) = self
            .filtered(cx)
            .into_iter()
            .flat_map(|section| section.entries)
            .nth(selected)
        {
            self.run_command(entry.cmd, window, cx);
        }
    }

    fn palette_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let ks = &ev.keystroke;
        let delta = match ks.key.as_str() {
            "down" => 1,
            "up" => -1,
            "n" if ks.modifiers.control => 1,
            "p" if ks.modifiers.control => -1,
            _ => return false,
        };
        let sections = self.filtered(cx);
        let len: usize = sections.iter().map(|section| section.entries.len()).sum();
        if len > 0 {
            self.palette_selected =
                (self.palette_selected as isize + delta).rem_euclid(len as isize) as usize;
            let mut flat_index = 0;
            let mut row_index = 0;
            let mut last_parent: Option<String> = None;
            let mut selected_row = 0;
            for section in &sections {
                if section.parent != last_parent {
                    if section.parent.is_some() {
                        row_index += 1;
                    }
                    last_parent = section.parent.clone();
                }
                row_index += 1; // section heading
                for _ in &section.entries {
                    if flat_index == self.palette_selected {
                        selected_row = row_index;
                    }
                    flat_index += 1;
                    row_index += 1;
                }
            }
            self.palette_scroll.scroll_to_item(selected_row);
            cx.notify();
        }
        true
    }

    fn run_command(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        self.close_commands(window, cx);
        match cmd {
            Cmd::Settings => self.toggle_settings(window, cx),
            Cmd::Onboarding => self.open_onboarding(window, cx),
            Cmd::TabsAll => self.set_tabs_grouped(false, cx),
            Cmd::TabsGrouped => self.set_tabs_grouped(true, cx),
            Cmd::ToggleSidebar => self.toggle_sidebar(cx),
            Cmd::ToggleAgentPanel => self.toggle_inspector(cx),
            Cmd::OpenInbox => self.open_inbox(cx),
            Cmd::ToggleDashboard => self.toggle_dashboard(window, cx),
            Cmd::OpenHome => self.open_home(window, cx),
            Cmd::MoveTerminal(dest) => {
                if let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) {
                    self.move_terminals(&[id], dest, window, cx);
                }
            }
            Cmd::MoveTerminalToNew => {
                if let Some(id) = self.active_ws().and_then(|ws| ws.active_terminal()) {
                    self.move_terminals_to_new_workspace(&[id], window, cx);
                }
            }
            Cmd::ToggleKeepAwake => self.toggle_keep_awake(cx),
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
            Cmd::Split => self.split_right(window, cx),
            Cmd::SinglePane => self.single_pane(window, cx),
            Cmd::NewTerminal => self.new_terminal(None, window, cx),
            Cmd::OpenFolder => self.open_folder_dialog(window, cx),
            Cmd::NewWorktree(repo) => self.open_modal(
                ModalKind::NewWorktree { repo, launch: None },
                "New worktree",
                "branch name (e.g. feat/login)",
                "",
                window,
                cx,
            ),
            Cmd::OpenWorktree(path) => self.reopen_worktree(path, window, cx),
            Cmd::OpenInZed => self.open_active_in_zed(cx),
            Cmd::GoToTerminal(id) => self.show_terminal(id, window, cx),
            Cmd::GoToPort(port) => {
                // Only a terminal whose process tree holds the listener; a folder
                // match would pick an arbitrary terminal of a monorepo.
                let terminal = port.owner.or_else(|| {
                    self.port_agent_owners
                        .get(&(port.port, port.pid))
                        .map(|(id, _)| *id)
                });
                if let Some(id) = terminal {
                    self.show_terminal(id, window, cx);
                } else {
                    self.open_port_modal(port, None, window, cx);
                }
            }
            Cmd::InstallHooks => self.install_hooks(window, cx),
            Cmd::ToggleRawInput => self.toggle_raw_input(window, cx),
            Cmd::ToggleSimpleMode => self.toggle_simple_mode(window, cx),
            Cmd::ToggleShellIntegration => {
                let enable = self.store.get("shell_integration").as_deref() == Some("false");
                let saved = self
                    .store
                    .set("shell_integration", if enable { "true" } else { "false" });
                self.banner = Some(match saved {
                    Ok(()) => (
                        false,
                        format!(
                            "Shell integration {} for new terminals after restart",
                            if enable { "enabled" } else { "disabled" }
                        ),
                    ),
                    Err(err) => (true, format!("Could not save setting: {err}")),
                });
            }
        }
        cx.notify();
    }

    pub(super) fn render_commands(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_commands {
            return None;
        }
        let sections = self.filtered(cx);
        let item_count: usize = sections.iter().map(|section| section.entries.len()).sum();
        let empty = item_count == 0;
        let selected_index = self.palette_selected.min(item_count.saturating_sub(1));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        let mut last_parent: Option<String> = None;
        for section in sections {
            if section.parent != last_parent {
                if let Some(parent) = &section.parent {
                    rows.push(
                        div()
                            .px_3()
                            .pt_2()
                            .pb_1()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ui::muted()))
                            .child(parent.to_uppercase())
                            .into_any_element(),
                    );
                }
                last_parent = section.parent.clone();
            }
            rows.push(
                div()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(ui::muted()))
                    .child(section.title.to_uppercase())
                    .into_any_element(),
            );
            let show_group = section.title == "Commands";
            for entry in section.entries {
                let i = index;
                index += 1;
                let cmd = entry.cmd.clone();
                rows.push(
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
                        // Enter runs the highlighted match (↑/↓ move it).
                        .when(i == selected_index, |d| d.bg(c(ui::blue()).opacity(0.16)))
                        .hover(|s| s.bg(c(ui::blue()).opacity(0.16)))
                        .child(div().flex_1().min_w_0().truncate().child(entry.label))
                        .when_some(entry.detail, |row, detail| {
                            row.child(
                                div()
                                    .max_w(px(170.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(detail),
                            )
                        })
                        .when(show_group, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(entry.group),
                            )
                        })
                        .when(!entry.key.is_empty(), |d| d.child(kbd(entry.key)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run_command(cmd.clone(), window, cx)
                        }))
                        .into_any_element(),
                );
            }
        }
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
                .bg(theme::modal_scrim())
                .on_click(cx.listener(|this, _, window, cx| this.close_commands(window, cx)))
                .child(
                    div()
                        .id("command-menu")
                        .w(px(580.))
                        .flex()
                        .flex_col()
                        .rounded(px(14.))
                        .bg(theme::overlay_surface())
                        .border_1()
                        .border_color(theme::glass(0.14))
                        .overflow_hidden()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .capture_key_down(cx.listener(|this, ev, _, cx| {
                            if this.palette_key(ev, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px_4()
                                .py(px(14.))
                                .border_b_1()
                                .border_color(theme::glass(0.08))
                                .child(icon(icons::SEARCH, 15., c(ui::muted())))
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
                                        .text_color(c(ui::muted()))
                                        .cursor_pointer()
                                        .child("Esc")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_commands(window, cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .px_4()
                                .pb_2()
                                .text_size(px(10.))
                                .text_color(c(ui::muted()))
                                .child("Search all workspaces · workspace:query to focus · > for commands"),
                        )
                        .child(
                            div()
                                .id("command-list")
                                .p(px(6.))
                                .max_h(px(360.))
                                .overflow_y_scroll()
                                .track_scroll(&self.palette_scroll)
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(rows)
                                .when(empty, |d| {
                                    d.child(
                                        div()
                                            .px_3()
                                            .py(px(14.))
                                            .text_color(c(ui::muted()))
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
    use super::parse_palette_query;
    use telarterm_complete::rank::query_score;

    /// The palette matches "<label> <group>": every word must fuzzy-match.
    fn matches(query: &str, label: &str, group: &str) -> bool {
        query_score(query, &format!("{label} {group}")).is_some()
    }

    #[test]
    fn palette_matches_every_word_in_label_or_group() {
        assert!(matches("split", "Split pane", "Pane"));
        assert!(matches("PANE split", "Split pane", "Pane"));
        assert!(matches("port", ":3000 api", "Port"));
        assert!(matches("spl pn", "Split pane", "Pane"));
        assert!(!matches("zed split", "Split pane", "Pane"));
    }

    #[test]
    fn workspace_prefix_and_command_prefix_are_distinct() {
        let query = parse_palette_query("porfolio:codex");
        assert_eq!(query.workspace.as_deref(), Some("porfolio"));
        assert_eq!(query.text, "codex");
        assert!(!query.commands);

        let query = parse_palette_query("> split");
        assert!(query.commands);
        assert_eq!(query.text, "split");

        let query = parse_palette_query("terminal");
        assert!(!query.commands);
        assert_eq!(query.workspace, None);
        assert_eq!(query.text, "terminal");
    }
}
