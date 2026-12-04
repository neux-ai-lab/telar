//! Terminal panes and the port notice; no process or persistence I/O.
use super::*;

impl Telar {
    /// Keep the foreground process visible while it owns terminal input.
    pub(super) fn render_process_status(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let status = ws.active_terminal().and_then(|id| self.terms.get(&id));
        let (command, idle) = status
            .map(|entry| {
                let command = entry
                    .running_command
                    .clone()
                    .or_else(|| {
                        entry.fg.as_ref().map(|fg| {
                            fg.name
                                .chars()
                                .filter(|ch| !ch.is_control())
                                .take(48)
                                .collect()
                        })
                    })
                    .unwrap_or_else(|| "foreground process".into());
                (command, entry.view.read(cx).last_output.elapsed().as_secs())
            })
            .unwrap_or_else(|| ("foreground process".into(), 0));
        div()
            .id("foreground-process-status")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .mx(px(10.))
            .mt(px(8.))
            .px_3()
            .py_2()
            .rounded(px(8.))
            .bg(theme::glass(0.04))
            .text_size(px(11.))
            .text_color(c(ui::muted()))
            .child(dot(c(ui::orange()), 6.))
            .child(format!("Running: {command}"))
            .child(div().flex_1())
            .child(format!("last output {idle}s ago · Ctrl+C to interrupt"))
    }

    /// Green notice when the focused session serves a port.
    pub(super) fn render_port_notice(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let port = ws
            .active_terminal()
            .and_then(|id| self.ports_of(id).first().map(|p| p.port))?;
        let green = c(ui::green());
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(10.))
                .mx(px(10.))
                .mt(px(10.))
                .px_3()
                .py_2()
                .rounded(px(10.))
                .bg(green.opacity(0.08))
                .border_1()
                .border_color(green.opacity(0.22))
                .text_size(px(12.))
                .child(dot(green, 7.))
                .child("Serving on")
                .child(
                    div()
                        .id("port-link")
                        .font_family(theme::mono())
                        .text_color(c(ui::blue()))
                        .cursor_pointer()
                        .hover(|s| s.text_color(c(0xc4d9ff)))
                        .child(format!("localhost:{port}"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_in_browser(port, cx)),
                        ),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_color(c(ui::muted()))
                        .child("This session lives in Ports"),
                ),
        )
    }

    pub(super) fn render_panes(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if ws.panes.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(c(ui::muted()))
                .child(icon(icons::TERMINAL, 32., c(ui::faint())))
                .child("No terminals in this workspace")
                .child(
                    button("empty-new", "New terminal  ⌘T").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| this.new_terminal(None, window, cx),
                    )),
                );
        }
        let multi = ws.panes.len() > 1;
        let panes = ws.panes.iter().enumerate().filter_map(|(i, id)| {
            let e = self.terms.get(id)?;
            let terminal = *id;
            Some(attachments::file_drop_target(
                div()
                    .id(("pane", i as u64))
                    .group("pane")
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w(px(120.))
                    .pt(px(10.))
                    .when(i > 0, |d| d.border_l_1().border_color(ui::divider()))
                    .child(div().size_full().overflow_hidden().child(e.view.clone()))
                    .when(multi, |d| {
                        d.child(
                            icon_button(("pane-close", i as u64), icons::X, 22.)
                                .absolute()
                                .top(px(8.))
                                .right(px(8.))
                                .invisible()
                                .group_hover("pane", |s| s.visible())
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.close_pane(i, window, cx)
                                })),
                        )
                    }),
                Some(terminal),
                cx,
            ))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .overflow_hidden()
            .children(panes)
    }
}
