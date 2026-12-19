//! Workspace detail panel (left); no process or persistence I/O.
use super::*;

impl Telar {
    fn render_ws_header(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        let id = ws.rec.id;
        let name = ws.rec.name.clone();
        let color = self.ws_color(id);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .pt(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .id(("workspace-header", id as u64))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                            this.open_workspace_context_menu(id, ev.position, window, cx);
                        }),
                    )
                    .child(self.workspace_marker(&ws.rec, 14.))
                    .child(
                        div()
                            .id("ws-name")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .child(name.clone())
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if ev.click_count() >= 2 {
                                    this.open_modal(
                                        ModalKind::RenameWorkspace(id),
                                        "Rename workspace",
                                        "name",
                                        &name,
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        button("ws-color", "")
                            .h(px(28.))
                            .px_2()
                            .gap_1p5()
                            .rounded(px(7.))
                            .bg(gpui::transparent_black())
                            .text_size(px(12.))
                            .when(self.show_color_menu, |d| d.bg(theme::glass(0.06)))
                            .child(icon(icons::PALETTE, 13., c(ui::text2())))
                            .child("Color")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_color_menu = !this.show_color_menu;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.show_color_menu, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .p(px(10.))
                        .rounded(px(10.))
                        .bg(theme::glass(0.04))
                        .border_1()
                        .border_color(theme::glass(0.08))
                        .children(ui::WS_COLORS.iter().enumerate().map(|(i, (hex, _label))| {
                            let hex = *hex;
                            div()
                                .id(("ws-swatch", i as u64))
                                .size(px(26.))
                                .rounded_full()
                                .cursor_pointer()
                                .bg(c(hex))
                                .border_2()
                                .border_color(if hex == color {
                                    c(0xffffff)
                                } else {
                                    gpui::transparent_black()
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_ws_color(id, hex, cx)
                                    }),
                                )
                        })),
                )
            })
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("sidebar")
            .w(px(272.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_4()
            .px_2()
            .py_3()
            // In Files mode the virtualized list scrolls itself, and it needs a
            // bounded height to do it: a scrolling parent would give it none.
            .when(!self.files.open, |d| {
                d.overflow_y_scroll().track_scroll(&self.reorder.sidebar)
            })
            .bg(theme::panel_surface())
            .border_r_1()
            .border_color(ui::divider());
        let Some(ws) = self.active_ws() else {
            return panel.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(c(ui::muted()))
                    .child("Create or reopen a workspace from the top bar."),
            );
        };
        panel
            .child(self.render_ws_header(ws, cx))
            .child(self.render_sidebar_tabs(cx))
            .when(self.files.open, |d| d.child(self.render_files(cx)))
            .when(!self.files.open, |d| {
                // Agents and ports stay pinned to the bottom of the panel.
                d.child(self.render_tree(ws, cx)).child(div().flex_1())
            })
            .child(self.render_agents(ws, cx))
            .child(self.render_ports(ws, cx))
    }
}
