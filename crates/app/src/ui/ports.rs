//! Ports section; no process or persistence I/O.
use super::*;
use gpui::{InteractiveElement, anchored, deferred, relative};

struct PortHoverCard {
    port: u16,
    location: String,
    process: String,
    pid: u32,
    executable: String,
    session: String,
    agent: Option<(String, u32)>,
    shell: Option<String>,
    running: Option<String>,
    cwd: Option<String>,
}

fn port_detail(icon_path: &'static str, label: &'static str, value: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .child(icon(icon_path, 13., c(ui::muted())))
        .child(
            div()
                .min_w_0()
                .flex()
                .gap(px(5.))
                .text_size(px(11.5))
                .child(div().text_color(c(ui::muted())).child(format!("{label}:")))
                .child(div().min_w_0().text_color(c(ui::text())).child(value)),
        )
}

impl gpui::Render for PortHoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w(px(250.))
            .max_w(px(390.))
            .px_3()
            .py(px(11.))
            .rounded(px(10.))
            .bg(theme::raised_surface(ui::popover()))
            .border_1()
            .border_color(theme::glass(0.12))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(theme::glass(0.1))
                    .child(icon(icons::FOLDER, 15., c(ui::blue())))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .text_color(c(ui::text()))
                            .child(self.location.clone()),
                    ),
            )
            .child(port_detail(icons::GLOBE, "Port", format!(":{}", self.port)))
            .child(port_detail(
                icons::SERVER,
                "Process",
                format!("{} · PID {}", self.process, self.pid),
            ))
            .child(port_detail(
                icons::CODE,
                "Executable",
                self.executable.clone(),
            ))
            .child(port_detail(
                icons::TERMINAL,
                "Session",
                self.session.clone(),
            ))
            .when_some(self.agent.clone(), |card, (agent, color)| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(icons::BOT, 13., c(color)))
                        .child(
                            div()
                                .flex()
                                .gap(px(5.))
                                .text_size(px(11.5))
                                .child(div().text_color(c(ui::muted())).child("Agent:"))
                                .child(div().text_color(c(color)).child(agent)),
                        ),
                )
            })
            .when_some(self.shell.clone(), |card, shell| {
                card.child(port_detail(icons::TERMINAL, "Shell", shell))
            })
            .when_some(self.running.clone(), |card, command| {
                card.child(port_detail(icons::TERMINAL, "Running", command))
            })
            .when_some(self.cwd.clone(), |card, cwd| {
                card.child(port_detail(icons::FOLDER, "Directory", cwd))
            })
    }
}

fn port_location(cwd: Option<&std::path::Path>) -> String {
    cwd.map_or_else(
        || "external".into(),
        |cwd| {
            let components: Vec<String> = cwd
                .components()
                .filter_map(|component| match component {
                    std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            let start = components.len().saturating_sub(2);
            if components.is_empty() {
                "external".into()
            } else {
                components[start..].join("/")
            }
        },
    )
}

impl Telar {
    fn agent_for_port(&self, p: &PortInfo) -> Option<(i64, &TermEntry)> {
        if let Some(id) = p.owner
            && let Some(entry) = self.terms.get(&id)
            && entry.tracker.agent_id.is_some()
        {
            return Some((id, entry));
        }

        let cwd = p.cwd.as_ref()?;
        self.terms
            .iter()
            .filter(|(_, entry)| entry.tracker.agent_id.is_some())
            .filter_map(|(id, entry)| {
                let agent_cwd = entry.agent_cwd.as_ref()?;
                cwd.starts_with(agent_cwd)
                    .then_some((agent_cwd.components().count(), *id, entry))
            })
            .max_by_key(|(depth, _, _)| *depth)
            .map(|(_, id, entry)| (id, entry))
    }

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
        let owner_entry = owner.and_then(|id| self.terms.get(&id));
        let agent_entry = self.agent_for_port(p);
        let source_entry = owner_entry.or_else(|| agent_entry.map(|(_, entry)| entry));
        let command = source_entry.and_then(|entry| entry.running_command.clone());
        let pinfo = p.clone();
        let location = port_location(p.cwd.as_deref());
        let agent = agent_entry.and_then(|(_, entry)| {
            Some((
                entry.agent_name(&self.registry)?.to_string(),
                self.agent_color(entry),
            ))
        });
        let shell = source_entry.and_then(|entry| {
            entry
                .shell
                .as_ref()
                .map(|context| context.shell.name().to_string())
        });
        let is_bash = shell.as_deref() == Some("bash");
        let session = if let Some((id, _)) = agent_entry {
            self.display_name(id, cx)
        } else if owner.is_some() {
            name
        } else {
            "External".into()
        };
        let key = ((p.port as u64) << 32) | p.pid as u64;
        let hover_key = format!("port:{key}");
        let popup_hover_key = hover_key.clone();
        let location_for_row = location.clone();
        let popover = (self.hovered_row.as_deref() == Some(hover_key.as_str())).then(|| {
            let card = cx.new(|_| PortHoverCard {
                port,
                location: location.clone(),
                process: p.name.clone(),
                pid: p.pid,
                executable: p.cmd.clone(),
                session: session.clone(),
                agent: agent.clone(),
                shell: shell.clone(),
                running: command.clone(),
                cwd: p.cwd.as_ref().map(|cwd| cwd.display().to_string()),
            });
            div()
                .id(("port-popover", key))
                .absolute()
                .top_0()
                .left(relative(1.))
                .child(deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        div()
                            .id(("port-popover-hit", key))
                            .ml(px(10.))
                            .child(card)
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                set_port_hover(this, &popup_hover_key, *hovered, cx)
                            })),
                    ),
                ))
                .into_any_element()
        });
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
            .child(
                div()
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_bash, |d| {
                        d.child(icon(icons::TERMINAL, 13., c(ui::text2())))
                    })
                    .when_some(agent.clone().filter(|_| !is_bash), |d, (_, color)| {
                        d.child(icon(icons::BOT, 13., c(color)))
                    })
                    .when(!is_bash && agent.is_none(), |d| {
                        d.child(glow_dot(
                            if owner.is_some() {
                                green
                            } else {
                                c(ui::faint())
                            },
                            7.,
                        ))
                    }),
            )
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
                    .child(location_for_row),
            )
            .when_some(agent.clone(), |row, (agent, color)| {
                row.child(
                    div()
                        .max_w(px(84.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(10.))
                        .text_color(c(color))
                        .child(agent),
                )
            })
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
            .children(popover)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                set_port_hover(this, &hover_key, *hovered, cx)
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_port_modal(port, window, cx)
            }));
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

fn set_port_hover(this: &mut Telar, key: &str, hovered: bool, cx: &mut Context<Telar>) {
    if hovered && this.hovered_row.as_deref() != Some(key) {
        this.hovered_row = Some(key.to_string());
        cx.notify();
    } else if !hovered && this.hovered_row.as_deref() == Some(key) {
        this.hovered_row = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::port_location;
    use std::path::Path;

    #[test]
    fn port_location_shows_the_two_deepest_directory_names() {
        assert_eq!(
            port_location(Some(Path::new("/repo/apps/petlovehub"))),
            "apps/petlovehub"
        );
        assert_eq!(port_location(Some(Path::new("/repo"))), "repo");
        assert_eq!(port_location(None), "external");
    }
}
