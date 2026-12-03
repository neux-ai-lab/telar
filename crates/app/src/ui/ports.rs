//! Ports presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn port_row(
        &self,
        p: &PortInfo,
        owner_label: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let port = p.port;
        let owner = p.owner;
        let pinfo = p.clone();
        let key = ((p.port as u64) << 32) | p.pid as u64;
        div()
            .id(("port", key))
            .group("port-row")
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(3.))
            .mx_1()
            .rounded_md()
            .when(owner.is_some(), |d| {
                d.cursor_pointer().hover(|s| s.bg(theme::glass(0.06)))
            })
            .child(
                ico(
                    if owner.is_some() {
                        icon::TERMINAL
                    } else {
                        icon::PLUG
                    },
                    if owner.is_some() {
                        theme::p().green
                    } else {
                        theme::p().overlay0
                    },
                )
                .text_sm(),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(theme::p().peach))
                    .child(format!(":{port}")),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .child(owner_label.unwrap_or_else(|| "external".into())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(c(theme::p().overlay0))
                            .child(p.cmd.clone()),
                    ),
            )
            .child(
                icon_button(("port-open", key), icon::GLOBE, theme::p().overlay0).on_click(
                    cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        cx.stop_propagation();
                        this.open_in_browser(port, cx);
                    }),
                ),
            )
            .child(
                icon_button(("port-kill", key), icon::CLOSE, theme::p().surface2)
                    .invisible()
                    .group_hover("port-row", |s| s.visible())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.kill_port(pinfo.clone(), window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(id) = owner {
                    this.show_terminal(id, window, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn render_ports(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
        let others: Vec<&PortInfo> = self
            .ports
            .iter()
            .filter(|p| {
                p.owner.is_none() && !mine.iter().any(|m| m.port == p.port && m.pid == p.pid)
            })
            .collect();
        let rows: Vec<AnyElement> = mine
            .iter()
            .map(|p| {
                let label = p.owner.map(|id| format!("▸ {}", self.display_name(id, cx)));
                self.port_row(p, label, cx)
            })
            .collect();
        let show_others = self.show_other_ports;
        let other_rows: Vec<AnyElement> = if show_others {
            others.iter().map(|p| self.port_row(p, None, cx)).collect()
        } else {
            vec![]
        };

        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme::glass(0.08))
            .pt_2()
            .pb_1()
            .max_h(px(300.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pb_1()
                    .child(ico(icon::PLUG, theme::p().peach).text_xs())
                    .child(caption(format!("PORTS ({})", mine.len())))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("other-ports")
                            .cursor_pointer()
                            .text_xs()
                            .text_color(c(theme::p().overlay0))
                            .hover(|s| s.text_color(c(theme::p().text)))
                            .child(format!(
                                "{} others {}",
                                others.len(),
                                if show_others { "▾" } else { "▸" }
                            ))
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.show_other_ports = !this.show_other_ports;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("ports-list")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(rows.is_empty() && !show_others, |d| {
                        d.child(
                            div()
                                .px_3()
                                .text_xs()
                                .text_color(c(theme::p().overlay0))
                                .child("No active servers in this workspace"),
                        )
                    })
                    .children(rows)
                    .children(other_rows),
            )
    }
}
