//! Rendering: reference-inspired terminal shell with live workspaces and agents.
mod overlays;
mod panes;
mod ports;
mod sidebar;
mod tree;
mod workspaces;

mod chrome;
mod inspector;

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, MouseButton, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use telarterm_agents::AgentState;

use crate::app::*;
use crate::monitor::PortInfo;
use crate::theme::{self, c, icon};

fn ico(glyph: &str, color: u32) -> Div {
    div()
        .font_family(theme::icon_font())
        .text_color(c(color))
        .flex_shrink_0()
        .child(glyph.to_string())
}

fn icon_button(id: impl Into<ElementId>, glyph: &str, tooltip_color: u32) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .px_1()
        .rounded_sm()
        .cursor_pointer()
        .font_family(theme::icon_font())
        .text_xs()
        .text_color(c(tooltip_color))
        .hover(|s| s.bg(theme::glass(0.06)).text_color(c(theme::p().text)))
        .child(glyph.to_string())
}

fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(c(theme::p().overlay0))
        .child(text.into())
}

pub fn state_color(state: AgentState) -> u32 {
    match state {
        AgentState::Idle => theme::p().overlay0,
        AgentState::Running => theme::p().blue,
        AgentState::Waiting => theme::p().yellow,
        AgentState::Done => theme::p().green,
        AgentState::Error => theme::p().red,
    }
}

fn dot(color: Hsla) -> Div {
    div().size(px(7.)).rounded_full().bg(color).flex_shrink_0()
}

fn badge(text: impl Into<SharedString>) -> Div {
    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(theme::glass(0.05))
        .border_1()
        .border_color(theme::glass(0.10))
        .text_size(px(10.))
        .text_color(c(theme::p().subtext0))
        .child(text.into())
}

fn button(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .border_color(theme::glass(0.10))
        .bg(theme::glass(0.025))
        .text_xs()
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
        let color = c(if error {
            theme::p().red
        } else {
            theme::p().green
        });
        Some(
            div()
                .id("banner")
                .flex_shrink_0()
                .px_3()
                .py_2()
                .max_h(px(80.))
                .overflow_y_scroll()
                .bg(color.opacity(0.12))
                .text_color(color)
                .text_xs()
                .cursor_pointer()
                .child(message)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.banner = None;
                    cx.notify();
                })),
        )
    }
}

impl Telar {
    fn ws_attention(&self, ws: &WorkspaceState) -> (usize, usize, usize) {
        let (mut running, mut waiting, mut done) = (0, 0, 0);
        for id in &ws.terminals {
            if let Some(e) = self.terms.get(id) {
                if e.tracker.agent_id.is_none() {
                    continue;
                }
                match e.tracker.state {
                    AgentState::Running => running += 1,
                    AgentState::Waiting | AgentState::Error => waiting += 1,
                    AgentState::Done => done += 1,
                    AgentState::Idle => {}
                }
            }
        }
        (running, waiting, done)
    }
}

impl Render for Telar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_focused_pane(window, cx);
        let main = match self.active_ws() {
            Some(ws) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(self.render_tabs(ws, cx))
                .child(self.render_panes(ws, cx))
                .child(self.render_composer(ws, cx)),
            None => div()
                .flex_1()
                .bg(theme::surface(theme::p().base))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(c(theme::p().overlay0))
                .child("No open workspaces")
                .child(
                    div()
                        .id("empty-new-ws")
                        .cursor_pointer()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme::glass(0.06))
                        .text_color(c(theme::p().text))
                        .hover(|s| s.bg(theme::glass(0.10)))
                        .child("New workspace  ⌘N")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.new_workspace_dialog(window, cx)
                        })),
                )
                .when(!self.closed.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .child("or reopen one from «Closed» in the workspace menu"),
                    )
                }),
        };
        div()
            .id("telar")
            .key_context("Telar")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface(0))
            .text_color(c(theme::p().text))
            .text_size(px(13.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && (this.show_commands || this.show_workspace_menu)
                {
                    this.show_commands = false;
                    this.show_workspace_menu = false;
                    this.focus_active_pane(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_action(
                cx.listener(|this, _: &NewTerminal, window, cx| {
                    this.new_terminal(None, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &CloseTerminal, window, cx| {
                if let Some(id) = this.active_ws().and_then(|w| w.active_terminal()) {
                    this.close_terminal(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| this.split_right(window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle_tab(-1, window, cx)))
            .on_action(cx.listener(|this, _: &NextWorkspace, window, cx| {
                this.cycle_workspace(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PrevWorkspace, window, cx| {
                this.cycle_workspace(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AddWorkspace, window, cx| {
                this.new_workspace_dialog(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenFolder, window, cx| this.open_folder_dialog(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenCommands, window, cx| this.open_commands(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| this.toggle_inspector(cx)))
            .child(self.render_toolbar(cx))
            .children(self.render_banner(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .when(self.show_sidebar, |d| d.child(self.render_sidebar(cx)))
                    .child(main)
                    .when(self.show_inspector, |d| d.child(self.render_inspector(cx))),
            )
            .child(self.render_statusbar(cx))
            .children(self.render_workspace_menu(cx))
            .children(self.render_commands(cx))
            .children(self.render_modal(cx))
    }
}
