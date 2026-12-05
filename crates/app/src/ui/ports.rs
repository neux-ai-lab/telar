//! Ports section; no process or persistence I/O.
use super::*;

struct PortHoverCard(Vec<String>);

impl gpui::Render for PortHoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_w(px(360.))
            .px_3()
            .py(px(8.))
            .rounded(px(8.))
            .bg(theme::raised_surface(ui::popover()))
            .border_1()
            .border_color(theme::glass(0.12))
            .shadow_lg()
            .text_size(px(11.))
            .text_color(c(ui::text()))
            .children(self.0.iter().cloned())
    }
}

impl Telar {
    fn port_row(
        &self,
        scope: (i64, bool),
        p: &PortInfo,
        name: String,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let port = p.port;
        let owner = p.owner;
        let command = owner.and_then(|id| self.terms.get(&id)?.running_command.clone());
        let pinfo = p.clone();
        let mut details = vec![
            format!("Port: :{port}"),
            format!("Process: {} (PID {})", p.name, p.pid),
            format!("Executable: {}", p.cmd),
        ];
        if owner.is_some() {
            details.push(format!("Session: {name}"));
            if let Some(command) = &command {
                details.push(format!("Running: {command}"));
            }
        } else {
            details.push("Session: external".into());
        }
        if let Some(cwd) = &p.cwd {
            details.push(format!("Working directory: {}", cwd.display()));
        }
        let tooltip_details = details;
        let key = ((p.port as u64) << 32) | p.pid as u64;
        let green = c(ui::green());
        let row = div()
            .id(("port", key))
            .group("port-row")
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .min_h(px(30.))
            .px_2()
            .py(px(3.))
            .rounded(px(8.))
            .border_1()
            .border_color(if selected {
                green.opacity(0.35)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |d| d.bg(green.opacity(0.08)))
            .when(!selected, |d| d.hover(|s| s.bg(theme::glass(0.06))))
            .cursor_pointer()
            .child(glow_dot(
                if owner.is_some() {
                    green
                } else {
                    c(ui::faint())
                },
                7.,
            ))
            .child(
                div()
                    .w(px(46.))
                    .flex_shrink_0()
                    .font_family(theme::mono())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(":{port}")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .child(name),
            )
            .child(
                icon_button(("port-kill", key), icons::X, 20.)
                    .invisible()
                    .group_hover("port-row", |s| s.visible())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.kill_port(pinfo.clone(), window, cx);
                    })),
            )
            .child(icon(icons::SQUARE_TERMINAL, 14., c(ui::muted())))
            .tooltip(move |_, cx| cx.new(|_| PortHoverCard(tooltip_details.clone())).into())
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| match owner {
                    Some(id) => this.show_terminal(id, window, cx),
                    None => this.open_in_browser(port, cx),
                }),
            );
        self.reorder_row(
            row,
            reorder::Row::Port(scope.0, scope.1, p.into()),
            format!(":{port}"),
            reorder::List::Sidebar,
            cx,
        )
        .into_any_element()
    }

    pub(super) fn render_ports(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mine = self.ordered_ports(ws, false);
        let others = self.ordered_ports(ws, true);
        let active = ws.active_terminal();
        let rows: Vec<AnyElement> = mine
            .iter()
            .map(|p| {
                let name = p
                    .owner
                    .map(|id| self.display_name(id, cx))
                    .unwrap_or_else(|| "external".into());
                self.port_row(
                    (ws.rec.id, false),
                    p,
                    name,
                    p.owner.is_some() && p.owner == active,
                    cx,
                )
            })
            .collect();
        let show_others = self.show_other_ports;
        let other_rows: Vec<AnyElement> = if show_others {
            others
                .iter()
                .map(|p| self.port_row((ws.rec.id, true), p, "external".into(), false, cx))
                .collect()
        } else {
            vec![]
        };
        let count = mine.len();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                section("Ports").pb_1().child(
                    div()
                        .font_family(theme::mono())
                        .text_color(c(ui::green()))
                        .child(format!("{count} active")),
                ),
            )
            .when(rows.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No ports in use"),
                )
            })
            .children(rows)
            .when(!others.is_empty(), |d| {
                d.child(
                    div()
                        .id("other-ports")
                        .px_2()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .hover(|s| s.text_color(c(ui::text())))
                        .child(format!(
                            "{} other ports on this Mac {}",
                            others.len(),
                            if show_others { "▾" } else { "▸" }
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.show_other_ports = !this.show_other_ports;
                            cx.notify();
                        })),
                )
            })
            .children(other_rows)
    }
}
