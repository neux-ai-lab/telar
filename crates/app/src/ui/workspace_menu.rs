//! Context actions and appearance for one workspace, independently of selection.
use gpui::{App, KeyDownEvent, MouseDownEvent, Pixels, Point, anchored, deferred};

use super::*;
use crate::attention::WorkspaceNotify;

// Keep the stored workspace slugs stable. "branch" and "bolt" map to
// Lucide's git-branch and zap without rewriting saved preferences.
const ICONS: [(&str, &str, &str); 12] = [
    ("folder", "Folder", icons::FOLDER),
    ("terminal", "Terminal", icons::TERMINAL),
    ("code", "Code", "icons/code.svg"),
    ("branch", "Branch", icons::GIT_BRANCH),
    ("database", "Database", "icons/database.svg"),
    ("cloud", "Cloud", "icons/cloud.svg"),
    ("server", "Server", "icons/server.svg"),
    ("globe", "Globe", "icons/globe.svg"),
    ("bug", "Bug", "icons/bug.svg"),
    ("rocket", "Rocket", "icons/rocket.svg"),
    ("bolt", "Bolt", "icons/zap.svg"),
    ("star", "Star", "icons/star.svg"),
];

fn workspace_icon_path(slug: &str) -> Option<&'static str> {
    ICONS
        .iter()
        .find(|(id, _, _)| *id == slug)
        .map(|(_, _, path)| *path)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Rename,
    Copy,
    ChooseIcon,
    MoveLeft,
    MoveRight,
    Close,
    Color(Option<u32>),
    Icon(Option<&'static str>),
    Notify(WorkspaceNotify),
    Back,
}

pub(crate) struct WorkspaceMenu {
    workspace: i64,
    point: Point<Pixels>,
    icons: bool,
    selected: usize,
}

impl Telar {
    pub(super) fn workspace_marker(
        &self,
        ws: &telarterm_workspace::WorkspaceRecord,
        size: f32,
    ) -> AnyElement {
        let color = self.ws_color(ws.id);
        match self
            .ws_icons
            .get(&ws.id)
            .and_then(|slug| workspace_icon_path(slug))
        {
            Some(path) => icon(path, size + 3., c(color)).into_any_element(),
            None => swatch(color, size).into_any_element(),
        }
    }

    pub(super) fn open_workspace_context_menu(
        &mut self,
        id: i64,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || !self.workspaces.iter().any(|ws| ws.rec.id == id) {
            return;
        }
        cx.stop_propagation();
        self.show_commands = false;
        self.show_workspace_menu = false;
        self.show_color_menu = false;
        self.hovered_row = None;
        self.workspace_menu = Some(WorkspaceMenu {
            workspace: id,
            point,
            icons: false,
            selected: 0,
        });
        window.focus(&self.workspace_menu_focus);
        cx.notify();
    }

    fn dismiss_workspace_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_menu = None;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn menu_items(&self, state: &WorkspaceMenu) -> Vec<(Command, &'static str, bool)> {
        let Some(idx) = self
            .workspaces
            .iter()
            .position(|w| w.rec.id == state.workspace)
        else {
            return vec![];
        };
        if state.icons {
            return [
                (Command::Back, "Back", true),
                (Command::Icon(None), "No Icon", true),
            ]
            .into_iter()
            .chain(
                ICONS
                    .iter()
                    .map(|(id, name, _)| (Command::Icon(Some(id)), *name, true)),
            )
            .collect();
        }
        [
            (Command::Rename, "Rename Workspace", true),
            (Command::Copy, "Copy Workspace Name", true),
            (Command::ChooseIcon, "Change Icon…", true),
            (Command::MoveLeft, "Move Left", idx > 0),
            (
                Command::MoveRight,
                "Move Right",
                idx + 1 < self.workspaces.len(),
            ),
        ]
        .into_iter()
        .chain(WorkspaceNotify::ALL.map(|level| (Command::Notify(level), level.label(), true)))
        .chain(std::iter::once((Command::Close, "Close Workspace", true)))
        .chain(std::iter::once((
            Command::Color(None),
            "Default Color",
            true,
        )))
        .chain(
            ui::WS_COLORS
                .iter()
                .map(|(hex, name)| (Command::Color(Some(*hex)), *name, true)),
        )
        .collect()
    }

    fn run_workspace_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.workspace_menu else {
            return;
        };
        let id = state.workspace;
        let Some(idx) = self.workspaces.iter().position(|w| w.rec.id == id) else {
            self.dismiss_workspace_context_menu(window, cx);
            return;
        };
        if matches!(command, Command::ChooseIcon | Command::Back) {
            if let Some(state) = self.workspace_menu.as_mut() {
                state.icons = command == Command::ChooseIcon;
                state.selected = if state.icons { 1 } else { 2 };
            }
            cx.notify();
            return;
        }
        self.dismiss_workspace_context_menu(window, cx);
        let name = self.workspaces[idx].rec.name.clone();
        let result = match command {
            Command::Rename => {
                self.open_modal(
                    ModalKind::RenameWorkspace(id),
                    "Rename workspace",
                    "name",
                    &name,
                    window,
                    cx,
                );
                Ok(())
            }
            Command::Copy => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(name));
                Ok(())
            }
            Command::MoveLeft if idx > 0 => {
                self.reorder_workspace(id, self.workspaces[idx - 1].rec.id, false)
            }
            Command::MoveRight if idx + 1 < self.workspaces.len() => {
                self.reorder_workspace(id, self.workspaces[idx + 1].rec.id, true)
            }
            Command::Close => {
                self.close_workspace(idx, window, cx);
                Ok(())
            }
            Command::Color(Some(color)) => {
                self.set_ws_color(id, color, cx);
                Ok(())
            }
            Command::Color(None) => self.store.unset(&format!("ws_color:{id}")).map(|()| {
                self.ws_colors.remove(&id);
            }),
            Command::Icon(Some(icon)) => self.store.set(&format!("ws_icon:{id}"), icon).map(|()| {
                self.ws_icons.insert(id, icon.to_owned());
            }),
            Command::Icon(None) => self.store.unset(&format!("ws_icon:{id}")).map(|()| {
                self.ws_icons.remove(&id);
            }),
            Command::Notify(level) => self.attention.set_workspace(&self.store, id, level),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.banner = Some((true, format!("Could not update workspace: {error}")));
            cx.notify();
        }
    }

    fn workspace_menu_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.workspace_menu else {
            return;
        };
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            if state.icons {
                self.run_workspace_command(Command::Back, window, cx);
            } else {
                self.dismiss_workspace_context_menu(window, cx);
            }
        } else {
            let items = self.menu_items(state);
            if items.is_empty() {
                return;
            }
            let current = state.selected.min(items.len() - 1);
            match key {
                "enter" | "space" if items[current].2 => {
                    self.run_workspace_command(items[current].0, window, cx)
                }
                "up" | "down" | "left" | "right" | "tab" => {
                    let step = if state.icons && current >= 2 && matches!(key, "up" | "down") {
                        4
                    } else {
                        1
                    };
                    let reverse = matches!(key, "up" | "left")
                        || (key == "tab" && ev.keystroke.modifiers.shift);
                    let delta = if reverse { -step } else { step };
                    let mut next =
                        (current as isize + delta).rem_euclid(items.len() as isize) as usize;
                    while !items[next].2 {
                        next = (next as isize + if reverse { -1 } else { 1 })
                            .rem_euclid(items.len() as isize)
                            as usize;
                    }
                    if let Some(state) = self.workspace_menu.as_mut() {
                        state.selected = next;
                    }
                    cx.notify();
                }
                _ => {}
            }
        }
        // A transient menu owns the keyboard; do not send keystrokes to a PTY.
        cx.stop_propagation();
    }

    pub(super) fn render_workspace_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.workspace_menu.as_ref()?;
        let mut panel = div()
            .id("workspace-context-menu")
            .track_focus(&self.workspace_menu_focus)
            .on_key_down(cx.listener(Self::workspace_menu_key))
            .occlude()
            .w(px(252.))
            .max_h((window.viewport_size().height - px(16.)).max(px(1.)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p_1p5()
            .rounded(px(10.))
            .bg(theme::overlay_surface())
            .border_1()
            .border_color(theme::glass(0.14))
            .shadow_lg();
        let mut grid = div().flex().flex_wrap().gap(px(4.)).p_1();
        for (index, (command, name, enabled)) in self.menu_items(state).into_iter().enumerate() {
            let cell = matches!(command, Command::Color(_) | Command::Icon(Some(_)));
            let selected = state.selected == index;
            let chosen = match command {
                Command::Color(Some(hex)) => self.ws_colors.get(&state.workspace) == Some(&hex),
                Command::Color(None) => !self.ws_colors.contains_key(&state.workspace),
                Command::Icon(Some(slug)) => self
                    .ws_icons
                    .get(&state.workspace)
                    .is_some_and(|saved| saved == slug),
                Command::Icon(None) => !self.ws_icons.contains_key(&state.workspace),
                Command::Notify(level) => self.attention.workspace(Some(state.workspace)) == level,
                _ => false,
            };
            let row = div()
                .id(("workspace-command", index))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(5.))
                .h(px(27.))
                .px_2()
                .text_size(px(12.))
                .text_color(if enabled {
                    c(ui::text())
                } else {
                    c(ui::muted())
                })
                .when(cell, |d| d.justify_center().px_0())
                .when(selected || chosen, |d| {
                    d.bg(c(ui::blue()).opacity(if selected { 0.28 } else { 0.14 }))
                })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(c(ui::blue()).opacity(0.24)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_workspace_command(command, window, cx)
                        }))
                });
            match command {
                Command::Color(color) => {
                    let cell = row
                        .w(px(21.))
                        .h(px(24.))
                        .tooltip(move |_, cx| menu_tooltip(name, cx));
                    grid = if let Some(hex) = color {
                        grid.child(cell.child(dot(c(hex), 14.)))
                    } else {
                        grid.child(cell.child("∅"))
                    };
                }
                Command::Icon(Some(slug)) => {
                    if let Some(path) = workspace_icon_path(slug) {
                        grid = grid.child(
                            row.w(px(53.))
                                .h(px(34.))
                                .tooltip(move |_, cx| menu_tooltip(name, cx))
                                .child(icon(path, 17., c(self.ws_color(state.workspace)))),
                        );
                    }
                }
                _ => {
                    if matches!(
                        command,
                        Command::MoveLeft
                            | Command::Close
                            | Command::Notify(WorkspaceNotify::Inherit)
                    ) {
                        panel =
                            panel.child(div().h(px(1.)).flex_shrink_0().bg(ui::divider()).my_1());
                    }
                    panel = panel.child(row.child(name).when(chosen, |d| d.child("✓")));
                }
            }
        }
        panel = panel
            .child(div().h(px(1.)).flex_shrink_0().bg(ui::divider()).my_1())
            .child(grid);

        Some(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .child(
                    div()
                        .id("workspace-context-backdrop")
                        .absolute()
                        .size_full()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.dismiss_workspace_context_menu(window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.dismiss_workspace_context_menu(window, cx);
                            }),
                        ),
                )
                .child(
                    deferred(
                        anchored()
                            .position(state.point)
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(2),
                )
                .into_any_element(),
        )
    }
}

struct MenuTooltip(SharedString);

impl Render for MenuTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::overlay_surface())
            .text_color(c(ui::text()))
            .child(self.0.clone())
    }
}

pub(crate) fn menu_tooltip(name: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
    let name = name.into();
    cx.new(|_| MenuTooltip(name)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;

    #[test]
    fn every_workspace_icon_resolves_to_an_embedded_svg() {
        for (slug, _, path) in ICONS {
            assert_eq!(workspace_icon_path(slug), Some(path));
            let svg = crate::assets::Assets.load(path).unwrap().expect(path);
            assert!(std::str::from_utf8(&svg).unwrap().contains("currentColor"));
        }
        assert_eq!(workspace_icon_path("branch"), Some("icons/git-branch.svg"));
        assert_eq!(workspace_icon_path("bolt"), Some("icons/zap.svg"));
        assert_eq!(workspace_icon_path("unknown"), None);
    }
}
