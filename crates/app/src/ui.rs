//! Rendering: the Telar glass shell (top bar, workspace detail, sessions, agent panel).
mod agent_hooks;
mod attachments;
pub(crate) mod onboarding;
mod overlays;
mod palette;
mod panes;
mod port_dialog;
mod ports;
pub(crate) mod reorder;
pub(crate) mod settings;
mod sidebar;
mod toasts;
mod tree;
pub(crate) mod workspace_menu;
mod workspaces;

mod chrome;
mod completions;
pub(crate) mod dashboard;
mod editor;
mod files;
mod home;
mod inbox;
mod inspector;
mod keep_awake;

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, MouseButton, SharedString,
    Stateful, Svg, Window, div, prelude::*, px, svg,
};
use telarterm_agents::AgentState;

use crate::app::*;
use crate::monitor::PortInfo;
use crate::theme::{self, c, svg as icons, ui};

/// Stroke icon from the embedded asset set, tinted with `color`.
fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Square, borderless icon button (toolbar / row actions).
fn icon_button(id: impl Into<ElementId>, path: &'static str, size: f32) -> Stateful<Div> {
    icon_button_shape(id, path, size)
        .cursor_pointer()
        .hover(|s| s.bg(theme::glass(0.06)).text_color(c(ui::text())))
}

/// An icon button's look without its hover and pointer, for disabled actions:
/// GPUI allows one hover style per element, so it cannot be removed later.
fn icon_button_shape(id: impl Into<ElementId>, path: &'static str, size: f32) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(7.))
        .text_color(c(ui::muted()))
        .child(
            svg()
                .path(path)
                .size(px((size * 0.46).round()))
                .text_color(c(ui::muted())),
        )
}

/// Uppercase section heading with an optional right-hand slot.
fn section(title: &str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(ui::muted()))
        .child(title.to_uppercase())
}

fn kbd(keys: impl Into<SharedString>) -> Div {
    div()
        .font_family(theme::mono())
        .text_size(px(11.))
        .text_color(c(ui::muted()))
        .child(keys.into())
}

pub fn state_color(state: AgentState) -> u32 {
    match state {
        AgentState::Idle => ui::faint(),
        AgentState::Running => ui::purple(),
        AgentState::Waiting => ui::orange(),
        AgentState::Done => ui::green(),
        AgentState::Error => ui::red(),
    }
}

fn dot(color: Hsla, size: f32) -> Div {
    div()
        .size(px(size))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
}

/// Status dot with the soft glow of the design.
fn glow_dot(color: Hsla, size: f32) -> Div {
    dot(color, size).shadow(ui::glow(color, size - 1.))
}

/// Rounded-square color swatch of a workspace.
fn swatch(color: u32, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(if size > 10. { 5. } else { 3. }))
        .bg(c(color))
}

/// Bordered secondary button.
fn button(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px(px(10.))
        .h(px(30.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::glass(0.10))
        .bg(theme::glass(0.04))
        .text_color(c(ui::text2()))
        .cursor_pointer()
        .hover(|s| s.bg(theme::glass(0.08)))
        .when(!text.is_empty(), |d| d.child(text.to_string()))
}

fn elapsed(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

impl Telar {
    fn render_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (error, message) = self.banner.clone()?;
        let color = c(if error { ui::orange() } else { ui::green() });
        Some(
            div()
                .id("banner")
                .flex_shrink_0()
                .mx(px(10.))
                .mt(px(10.))
                .px_3()
                .py_2()
                .max_h(px(80.))
                .overflow_y_scroll()
                .rounded(px(10.))
                .bg(color.opacity(0.08))
                .border_1()
                .border_color(color.opacity(0.22))
                .text_color(color)
                .text_xs()
                .flex()
                .items_start()
                .gap_2()
                .child(div().flex_1().child(message))
                .child(
                    div()
                        .id("dismiss-banner")
                        .px_1()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_size(px(14.))
                        .hover(|s| s.bg(color.opacity(0.12)))
                        .child("×")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.banner = None;
                            cx.notify();
                        })),
                ),
        )
    }

    /// Color of a workspace: the user's pick, else a stable default.
    pub(crate) fn ws_color(&self, ws_id: i64) -> u32 {
        self.ws_colors
            .get(&ws_id)
            .copied()
            .unwrap_or(ui::WS_COLORS[ws_id.rem_euclid(ui::WS_COLORS.len() as i64) as usize].0)
    }

    fn set_ws_color(&mut self, ws_id: i64, color: u32, cx: &mut Context<Self>) {
        match self
            .store
            .set(&format!("ws_color:{ws_id}"), &format!("#{color:06x}"))
        {
            Ok(()) => {
                self.ws_colors.insert(ws_id, color);
            }
            Err(err) => {
                self.banner = Some((true, format!("Could not save workspace color: {err}")))
            }
        }
        cx.notify();
    }

    fn set_tabs_grouped(&mut self, grouped: bool, cx: &mut Context<Self>) {
        match self
            .store
            .set("tab_mode", if grouped { "group" } else { "all" })
        {
            Ok(()) => self.tabs_grouped = grouped,
            Err(err) => self.banner = Some((true, format!("Could not save tab mode: {err}"))),
        }
        if !grouped {
            self.show_workspace_menu = false;
        }
        cx.notify();
    }

    /// A TUI/agent/server runs in the focused terminal: it takes the keyboard directly.
    fn program_owns_active(&self, ws: &WorkspaceState) -> bool {
        ws.active_terminal()
            .is_some_and(|id| self.takes_raw_keys(id))
    }

    /// Agent terminals of a workspace, in tab order.
    fn ws_agents<'a>(&'a self, ws: &WorkspaceState) -> Vec<(i64, &'a TermEntry)> {
        ws.terminals
            .iter()
            .filter_map(|id| {
                self.terms
                    .get(id)
                    .filter(|e| e.tracker.agent_id.is_some())
                    .map(|e| (*id, e))
            })
            .collect()
    }

    fn color_for_agent(&self, id: &str) -> u32 {
        self.appearance
            .agents
            .get(id)
            .copied()
            .filter(|c| *c <= 0xffffff)
            .or_else(|| self.registry.get(id).map(|a| a.color_u32()))
            .unwrap_or(ui::purple())
    }

    fn agent_color(&self, entry: &TermEntry) -> u32 {
        entry
            .tracker
            .agent_id
            .as_deref()
            .map(|id| self.color_for_agent(id))
            .unwrap_or(ui::purple())
    }

    /// One glowing dot per agent in the workspace, in its agent color.
    fn agent_dots(&self, ws: &WorkspaceState) -> Vec<Div> {
        self.ws_agents(ws)
            .into_iter()
            .map(|(_, e)| glow_dot(c(self.agent_color(e)), 7.))
            .collect()
    }

    /// Listening ports that belong to a workspace, and the unowned rest.
    fn ws_ports<'a>(&'a self, ws: &WorkspaceState) -> (Vec<&'a PortInfo>, Vec<&'a PortInfo>) {
        let ws_dirs: Vec<std::path::PathBuf> = self
            .ws_repos(ws)
            .into_iter()
            .flat_map(|r| {
                let mut v = vec![r.clone()];
                v.extend(
                    self.repos
                        .get(&r)
                        .into_iter()
                        .flatten()
                        .map(|w| w.path.clone()),
                );
                v
            })
            .collect();
        let mine: Vec<&PortInfo> = self
            .ports
            .iter()
            .filter(|p| match p.owner {
                Some(id) => ws.terminals.contains(&id),
                None => p
                    .cwd
                    .as_ref()
                    .is_some_and(|c| ws_dirs.iter().any(|d| c.starts_with(d))),
            })
            .collect();
        let others = self
            .ports
            .iter()
            .filter(|p| {
                p.owner.is_none() && !mine.iter().any(|m| m.port == p.port && m.pid == p.pid)
            })
            .collect();
        (mine, others)
    }
}

impl Render for Telar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.maybe_start_onboarding(window, cx);
        self.sync_focused_pane(window, cx);
        self.remember_visible_sidebar_rows();
        // Home replaces the workspace body: skip building it (panes, composer
        // and its completions) while Home is open.
        // The editor replaces the panes and the composer, and is built before the
        // body because it needs the whole state, not just the workspace.
        let editor = self.editor_open().then(|| self.render_editor(cx));
        let main = (!self.home_open()).then(|| match self.active_ws() {
            Some(ws) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .children(self.render_port_notice(ws, cx))
                .children(self.render_banner(cx))
                .map(|d| match editor {
                    Some(editor) => d.child(editor),
                    None => d
                        .child(self.render_panes(ws, cx))
                        .when(self.program_owns_active(ws), |d| {
                            d.child(self.render_process_status(ws, cx))
                        })
                        .when(!self.program_owns_active(ws), |d| {
                            d.child(self.render_composer(ws, window, cx))
                        }),
                }),
            None => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(c(ui::muted()))
                .children(self.render_banner(cx))
                .child("No open workspaces")
                .child(
                    button("empty-new-ws", "New workspace  ⌘N").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| this.new_workspace_dialog(window, cx),
                    )),
                )
                .when(!self.closed.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .child("or reopen one from «Closed» in the workspace menu"),
                    )
                }),
        });
        div()
            .id("telar")
            .key_context("Telar")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(c(ui::text()))
            .text_size(px(13.))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.onboarding_open() {
                    this.dismiss_onboarding(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && this.settings_panel.is_some() {
                    this.close_settings(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && this.show_hook_picker {
                    this.close_agent_hook_picker(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
                    this.reorder.cancel();
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && (this.show_commands || this.show_workspace_menu || this.show_color_menu)
                {
                    this.show_workspace_menu = false;
                    this.show_color_menu = false;
                    this.close_commands(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.toggle_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.request_quit(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| {
                if this.settings_panel.is_none() {
                    this.new_terminal(None, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTerminal, window, cx| {
                if this.settings_panel.is_some() {
                    this.close_settings(window, cx);
                    return;
                }
                if let Some(id) = this.active_ws().and_then(|w| w.active_terminal()) {
                    this.close_terminal(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                if this.settings_panel.is_none() {
                    this.split_right(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                if this.settings_panel.is_none() {
                    this.cycle_tab(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                if this.settings_panel.is_none() {
                    this.cycle_tab(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextWorkspace, window, cx| {
                if this.settings_panel.is_none() {
                    this.cycle_workspace(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PrevWorkspace, window, cx| {
                if this.settings_panel.is_none() {
                    this.cycle_workspace(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &AddWorkspace, window, cx| {
                if this.settings_panel.is_none() {
                    this.new_workspace_dialog(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                if this.settings_panel.is_none() {
                    this.open_folder_dialog(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenCommands, window, cx| {
                if this.settings_panel.is_none() {
                    this.open_commands(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                if this.settings_panel.is_none() {
                    this.toggle_sidebar(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                if this.settings_panel.is_none() {
                    this.toggle_inspector(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleDashboard, window, cx| {
                if this.settings_panel.is_none() {
                    this.toggle_dashboard(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenInZed, _, cx| {
                if this.settings_panel.is_none() {
                    this.open_active_in_zed(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleEditor, _, cx| {
                if this.settings_panel.is_none() {
                    this.toggle_editor(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleRawInput, window, cx| {
                if this.settings_panel.is_none() {
                    this.toggle_raw_input(window, cx);
                }
            }))
            .child(self.render_toolbar(cx))
            .children(self.render_home(cx))
            .when_some(main, |d, main| {
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .overflow_hidden()
                        .when(self.show_sidebar, |d| d.child(self.render_sidebar(cx)))
                        // Each column paints its own tint exactly once. Leaving the
                        // root clear keeps the sidebar tints from stacking over the
                        // terminal tint and masking the native window blur.
                        .child(main.bg(theme::surface(ui::glass())))
                        .when(self.show_inspector, |d| {
                            d.children(self.render_right_panel(cx))
                        }),
                )
            })
            .child(self.render_statusbar(cx))
            .children(self.render_dashboard(cx))
            .children(self.render_workspace_menu(cx))
            .children(self.render_workspace_context_menu(window, cx))
            .children(self.render_commands(cx))
            .children(self.render_agent_hook_picker(cx))
            .children(self.render_toasts(cx))
            .children(self.render_hook_nudge(cx))
            .children(self.render_update_nudge(cx))
            .children(self.render_tree_menu(cx))
            .children(self.render_attachments(cx))
            .children(self.render_settings(cx))
            .children(self.render_onboarding(window, cx))
            .children(self.render_modal(cx))
    }
}
