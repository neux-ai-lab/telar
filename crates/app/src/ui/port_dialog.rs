//! Port dialog: what a listening server is and what Telar can do with it.
//! Presentation only; the actions live in `app::port_actions`.
use super::overlays::accent_foreground;
use super::*;
use crate::app::port_actions::{Ownership, PortAction, PortMenu, menu_actions, port_url};

/// Title of the dialog: the server, or the question being confirmed.
pub(super) fn title(menu: &PortMenu) -> String {
    match menu.confirm.as_ref().map(|(action, _)| *action) {
        Some(PortAction::Stop) => format!("Stop server on :{}?", menu.port.port),
        Some(PortAction::Restart) => format!("Restart server on :{}?", menu.port.port),
        _ => format!("localhost:{}", menu.port.port),
    }
}

/// `~/…` for paths under the home folder.
fn home_relative(path: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|home| {
        path.strip_prefix(home)
            .ok()
            .map(std::path::Path::to_path_buf)
    }) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn hint(text: &'static str) -> Div {
    div()
        .text_size(px(11.))
        .text_color(c(ui::muted()))
        .child(text)
}

impl Telar {
    /// Where the server comes from, under its name.
    fn port_origin(&self, menu: &PortMenu, cx: &gpui::App) -> String {
        match self.port_ownership(&menu.port) {
            Ownership::Owned(id) => {
                let terminal = self.display_name(id, cx);
                let command = self
                    .completion
                    .running_submission(id)
                    .map(|submission| submission.command.clone())
                    .or_else(|| self.terms.get(&id)?.running_command.clone())
                    // An agent's terminal is named after the agent it runs.
                    .filter(|command| *command != terminal);
                match command {
                    Some(command) => format!("Started in {terminal} · {command}"),
                    None => format!("Started in {terminal}"),
                }
            }
            Ownership::Unverified(_) => "Ownership cannot be verified".into(),
            Ownership::External => "Not started by Telar".into(),
        }
    }

    pub(super) fn render_port_dialog(&self, menu: &PortMenu, cx: &mut Context<Self>) -> AnyElement {
        match &menu.confirm {
            Some((action, submission)) => self
                .render_port_confirm(menu, *action, submission.as_ref(), cx)
                .into_any_element(),
            None => self.render_port_actions(menu, cx).into_any_element(),
        }
    }

    fn render_port_actions(&self, menu: &PortMenu, cx: &mut Context<Self>) -> Div {
        let actions = menu_actions(self.port_terminal_target(&menu.port).is_some());
        let copied = menu.copied.is_some();
        let rows: Vec<AnyElement> = actions
            .iter()
            .map(|&action| {
                let state = self.port_action_state(&menu.port, action);
                let enabled = state.is_ok();
                let selected = menu.selected == action;
                let label_color = match action {
                    PortAction::Stop if enabled => ui::red(),
                    _ => ui::text(),
                };
                let detail = match (&state, action) {
                    (Err(reason), _) => Some((reason.clone(), ui::muted())),
                    (Ok(()), PortAction::Copy) if copied => Some(("Copied".into(), ui::green())),
                    (Ok(()), PortAction::Copy) => Some((port_url(menu.port.port), ui::muted())),
                    _ => None,
                };
                let row = div()
                    .id(("port-dialog-action", action as u64))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(8.))
                    .text_size(px(13.))
                    .when(selected && enabled, |d| d.bg(theme::glass(0.10)))
                    .when(!enabled, |d| d.opacity(0.45))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme::glass(0.06)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_port_action(action, window, cx)
                            }))
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .font_family(theme::mono())
                            .text_size(px(12.))
                            .text_color(c(ui::muted()))
                            .child(action.key_hint()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(c(label_color))
                            .child(action.label()),
                    )
                    .when_some(detail, |d, (text, color)| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_right()
                                .text_size(px(11.5))
                                .text_color(c(color))
                                .child(text),
                        )
                    });
                // Process-ending actions sit apart from the harmless ones.
                if action == PortAction::Restart {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().h(px(1.)).mx_2().my_1().bg(theme::glass(0.10)))
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .text_color(c(ui::muted()))
                    .child(super::ports::port_summary(&menu.port))
                    .child(self.port_origin(menu, cx)),
            )
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(hint("↑↓ to choose · Enter to run · Esc to close"))
    }

    fn render_port_confirm(
        &self,
        menu: &PortMenu,
        action: PortAction,
        submission: Option<&crate::app::completion::Submission>,
        cx: &mut Context<Self>,
    ) -> Div {
        let port = &menu.port;
        let terminal = port
            .owner
            .map(|id| self.display_name(id, cx))
            .unwrap_or_else(|| "its terminal".into());
        let (body, command, primary, primary_color, keys) = match action {
            PortAction::Restart => (
                format!("Interrupts the job in {terminal} and runs again:"),
                submission.map(|s| (s.command.clone(), home_relative(&s.cwd))),
                "Restart server",
                ui::blue(),
                "Enter to restart · Esc to go back",
            ),
            _ => (
                format!(
                    "Sends SIGTERM to {} (PID {}) in {terminal}.",
                    port.name, port.pid
                ),
                None,
                "Stop server",
                ui::red(),
                "Enter to stop · Esc to go back",
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(ui::muted()))
                    .child(body),
            )
            .when_some(command, |d, (command, cwd)| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(theme::glass(0.06))
                        .font_family(theme::mono())
                        .text_size(px(12.))
                        .child(div().text_color(c(ui::text())).child(command))
                        .child(div().text_color(c(ui::muted())).child(format!("in {cwd}"))),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("port-dialog-back")
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::glass(0.22))
                            .cursor_pointer()
                            .bg(c(ui::panel()))
                            .text_color(c(ui::text()))
                            .child("Back")
                            .hover(|s| s.bg(theme::glass(0.12)))
                            .on_click(cx.listener(|this, _, _, cx| this.port_menu_back(cx))),
                    )
                    .child(
                        div()
                            .id("port-dialog-confirm")
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(c(primary_color))
                            .cursor_pointer()
                            .bg(c(primary_color))
                            .text_color(c(accent_foreground(primary_color)))
                            .child(primary)
                            .hover(|s| s.opacity(0.88))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_port_action(window, cx)
                            })),
                    ),
            )
            .child(hint(keys))
    }
}
