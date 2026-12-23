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
        piece(theme::raised())
            .id("foreground-process-status")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
            .text_size(px(11.))
            .text_color(c(ui::muted()))
            .child(format!("Running: {command}"))
            .child(div().flex_1())
            .child(format!("last output {idle}s ago"))
            .child("Ctrl+C to interrupt")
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
                .px(px(14.))
                .py(px(6.))
                .rounded(px(theme::PIECE_RADIUS))
                .bg(green.opacity(0.10))
                .text_size(px(12.))
                .child(format!("Server running on localhost:{port}"))
                .child(div().flex_1())
                .child(
                    div()
                        .id("open-port-in-browser")
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_color(c(ui::blue()))
                        .underline()
                        .hover(|style| style.bg(green.opacity(0.12)))
                        .child("Open in browser")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_in_browser(port, cx)),
                        ),
                ),
        )
    }

    pub(super) fn render_panes(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if ws.panes.is_empty() {
            return piece(theme::pane())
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
            let focused = multi && i == ws.focused_pane;
            Some(attachments::file_drop_target(
                piece(theme::pane())
                    .id(("pane", i as u64))
                    .group("pane")
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w(px(120.))
                    // Keeps text and cell backgrounds clear of the rounded corners.
                    .py(px(8.))
                    .px(px(4.))
                    // Where typing goes. Always there, so moving focus between
                    // panes does not resize their grids.
                    .border(px(1.5))
                    .border_color(if focused {
                        c(ui::blue())
                    } else {
                        gpui::transparent_black()
                    })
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
            .gap(px(theme::GAP))
            .children(panes)
    }
}
