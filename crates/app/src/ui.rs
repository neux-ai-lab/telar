//! Rendering: workspace switcher + active-workspace sidebar, tabs, panes, modal.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, MouseButton, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use telarterm_agents::AgentState;

use crate::app::*;
use crate::monitor::PortInfo;
use crate::theme::{self, c, icon};

fn ico(glyph: &str, color: u32) -> Div {
    div().font_family(theme::icon_font()).text_color(c(color)).flex_shrink_0().child(glyph.to_string())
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
        .hover(|s| s.bg(c(theme::p().surface0)).text_color(c(theme::p().text)))
        .child(glyph.to_string())
}

fn caption(text: impl Into<SharedString>) -> Div {
    div().text_xs().font_weight(FontWeight::BOLD).text_color(c(theme::p().overlay0)).child(text.into())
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

    fn render_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chips = self.workspaces.iter().enumerate().map(|(i, ws)| {
            let active = i == self.active;
            let initials: String = ws.rec.name.chars().filter(|c| c.is_alphanumeric()).take(2).collect::<String>().to_uppercase();
            let (running, waiting, done) = self.ws_attention(ws);
            let badge = if waiting > 0 {
                Some(theme::p().yellow)
            } else if done > 0 {
                Some(theme::p().green)
            } else if running > 0 {
                Some(theme::p().blue)
            } else {
                None
            };
            div()
                .id(("ws", ws.rec.id as u64))
                .relative()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .when(active, |d| d.bg(c(ws.accent())).text_color(c(theme::p().crust)))
                .when(!active, |d| {
                    d.bg(c(theme::p().surface0)).text_color(c(ws.accent())).hover(|s| s.bg(c(theme::p().surface1)))
                })
                .child(initials)
                .when_some(badge, |d, col| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .right(px(-2.))
                            .size(px(9.))
                            .rounded_full()
                            .border_1()
                            .border_color(c(theme::p().mantle))
                            .bg(c(col)),
                    )
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.activate_workspace(i, window, cx)))
        });
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .pb_2()
            .child(caption("WORKSPACES"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(chips)
                    .child(
                        div()
                            .id("ws-add")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .border_1()
                            .border_dashed()
                            .border_color(c(theme::p().surface1))
                            .hover(|s| s.border_color(c(theme::p().blue)))
                            .child(ico(icon::PLUS, theme::p().overlay0).text_xs())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_workspace_dialog(window, cx))),
                    ),
            )
            .when(!self.closed.is_empty(), |d| {
                let show = self.show_closed;
                d.child(
                    div()
                        .id("closed-toggle")
                        .cursor_pointer()
                        .text_xs()
                        .text_color(c(theme::p().overlay0))
                        .hover(|s| s.text_color(c(theme::p().text)))
                        .child(format!("{} Closed ({})", if show { "▾" } else { "▸" }, self.closed.len()))
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.show_closed = !this.show_closed;
                            cx.notify();
                        })),
                )
                .when(show, |d| {
                    d.children(self.closed.iter().map(|w| {
                        let id = w.id;
                        div()
                            .id(("closed-ws", id as u64))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py(px(3.))
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(c(theme::p().subtext0))
                            .hover(|s| s.bg(c(theme::p().surface0)).text_color(c(theme::p().text)))
                            .child(dot(c(theme::p().accents[(id as usize) % theme::p().accents.len()])))
                            .child(div().flex_1().truncate().child(w.name.clone()))
                            .child(div().text_xs().text_color(c(theme::p().overlay0)).child("reopen"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.reopen_workspace(id, window, cx)))
                    }))
                })
            })
    }

    fn render_ws_header(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        let idx = self.active;
        let id = ws.rec.id;
        let name = ws.rec.name.clone();
        let repos = self.ws_repos(ws).len();
        let summary = format!(
            "{} terminal{} · {} repo{}",
            ws.terminals.len(),
            if ws.terminals.len() == 1 { "" } else { "s" },
            repos,
            if repos == 1 { "" } else { "s" }
        );
        div()
            .flex()
            .flex_col()
            .px_3()
            .py_2()
            .border_t_1()
            .border_b_1()
            .border_color(c(theme::p().surface0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(dot(c(ws.accent())))
                    .child(
                        div()
                            .id("ws-name")
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .cursor_pointer()
                            .child(name.clone())
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if ev.click_count() >= 2 {
                                    this.open_modal(ModalKind::RenameWorkspace(id), "Rename workspace", "name", &name, window, cx);
                                }
                            })),
                    )
                    .child(
                        icon_button("ws-new-term", icon::TERMINAL, theme::p().overlay0)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_terminal(None, window, cx))),
                    )
                    .child(
                        icon_button("ws-open-folder", icon::FOLDER, theme::p().overlay0)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_folder_dialog(window, cx))),
                    )
                    .child(
                        icon_button("ws-close", icon::CLOSE, theme::p().overlay0)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.close_workspace(idx, window, cx))),
                    ),
            )
            .child(div().text_xs().text_color(c(theme::p().overlay0)).child(summary))
    }

    fn render_terminal_row(&self, id: i64, depth: usize, ws: &WorkspaceState, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.terms.get(&id) else { return div().into_any_element() };
        let name = self.display_name(id, cx);
        let visible = ws.panes.contains(&id);
        let focused = ws.active_terminal() == Some(id);
        let agent = e.tracker.agent_id.as_deref().and_then(|a| self.registry.get(a));
        let (glyph, gcolor) = match agent {
            Some(a) => (icon::ROBOT, a.color_u32()),
            None => (icon::TERMINAL, theme::p().subtext0),
        };
        let state = e.tracker.state;
        let indent = px(12. + depth as f32 * 14.);
        let rename_name = e.rec.name.clone().unwrap_or_default();
        let mut col = div().flex().flex_col();
        col = col.child(
            div()
                .id(("term", id as u64))
                .group("term-row")
                .flex()
                .items_center()
                .gap_2()
                .pl(indent)
                .pr_2()
                .py(px(3.))
                .mx_1()
                .rounded_md()
                .cursor_pointer()
                .when(focused, |d| d.bg(c(theme::p().surface0)))
                .when(!focused && visible, |d| d.bg(c(theme::p().surface0).opacity(0.5)))
                .hover(|s| s.bg(c(theme::p().surface0)))
                .child(ico(glyph, gcolor).text_sm())
                .child(div().flex_1().truncate().text_sm().child(name))
                .when(agent.is_none() && depth <= 1, |d| {
                    let home = dirs::home_dir().unwrap_or_default();
                    let short = e.cwd.strip_prefix(&home).map(|p| format!("~/{}", p.display())).unwrap_or_else(|_| e.cwd.display().to_string());
                    d.child(div().max_w(px(110.)).truncate().text_xs().text_color(c(theme::p().overlay0)).child(short))
                })
                .when(agent.is_some(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(dot(c(state_color(state))))
                            .child(div().text_xs().text_color(c(state_color(state))).child(state.label())),
                    )
                })
                .child(
                    icon_button(("term-close", id as u64), icon::CLOSE, theme::p().surface2)
                        .invisible()
                        .group_hover("term-row", |s| s.visible())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_terminal(id, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        this.open_modal(ModalKind::RenameTerminal(id), "Rename terminal", "name (empty = automatic)", &rename_name, window, cx);
                    } else {
                        this.show_terminal(id, window, cx);
                    }
                })),
        );
        if let Some(detail) = e.tracker.detail.clone().filter(|_| matches!(state, AgentState::Waiting | AgentState::Error)) {
            col = col.child(
                div().pl(indent + px(22.)).pr_2().text_xs().text_color(c(state_color(state))).truncate().child(detail),
            );
        }
        for s in e.tracker.visible_subagents() {
            let color = if s.running { theme::p().blue } else { theme::p().overlay0 };
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(indent + px(16.))
                    .pr_2()
                    .py(px(1.))
                    .text_xs()
                    .child(ico(icon::SUBAGENT, color))
                    .child(div().flex_1().truncate().text_color(c(if s.running { theme::p().text } else { theme::p().overlay0 })).child(s.label.clone()))
                    .when_some(s.kind.clone(), |d, k| d.child(div().text_color(c(theme::p().overlay0)).child(k)))
                    .child(ico(if s.running { "●" } else { icon::CHECK }, color)),
            );
        }
        col.into_any_element()
    }

    fn render_tree(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        // Terminals serving a port are shown in the Ports section instead.
        let listed: Vec<i64> = ws.terminals.iter().copied().filter(|id| self.ports_of(*id).is_empty()).collect();
        let mut placed = std::collections::HashSet::new();
        let mut rows: Vec<AnyElement> = vec![];

        for (ri, repo) in self.ws_repos(ws).into_iter().enumerate() {
            let repo_name = repo.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let worktrees = self.repos.get(&repo).cloned().unwrap_or_default();
            let repo_add = repo.clone();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pt_2()
                    .pb_0p5()
                    .child(ico(icon::REPO, theme::p().subtext0).text_sm())
                    .child(div().flex_1().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(repo_name))
                    .child(
                        icon_button(("wt-add", ri as u64), icon::PLUS, theme::p().overlay0).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_modal(
                                ModalKind::NewWorktree { repo: repo_add.clone() },
                                "New worktree",
                                "branch name (e.g. feat/login)",
                                "",
                                window,
                                cx,
                            )
                        })),
                    )
                    .into_any_element(),
            );
            // Terminals of this repo go under the worktree whose path contains their cwd.
            let wt_of = |id: &i64| -> Option<usize> {
                let e = self.terms.get(id)?;
                worktrees
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| e.cwd.starts_with(&w.path))
                    .max_by_key(|(_, w)| w.path.as_os_str().len())
                    .map(|(i, _)| i)
            };
            let in_repo: Vec<i64> = listed
                .iter()
                .copied()
                .filter(|id| self.terms.get(id).is_some_and(|e| self.repo_of.get(&e.cwd) == Some(&Some(repo.clone()))))
                .collect();
            for (wi, wt) in worktrees.iter().enumerate() {
                let path = wt.path.clone();
                let repo2 = repo.clone();
                let wt_path = wt.path.clone();
                let is_main = wt.is_main;
                let key = (ri * 1000 + wi) as u64;
                rows.push(
                    div()
                        .group("wt-row")
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(26.))
                        .pr_2()
                        .pt_1()
                        .pb_0p5()
                        .child(ico(icon::BRANCH, if is_main { theme::p().green } else { theme::p().mauve }).text_sm())
                        .child(div().flex_1().truncate().text_sm().text_color(c(theme::p().subtext0)).child(wt.label()))
                        .child(
                            icon_button(("wt-term", key), icon::TERMINAL, theme::p().overlay0)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.new_terminal(Some(path.clone()), window, cx))),
                        )
                        .when(!is_main, |d| {
                            d.child(
                                icon_button(("wt-rm", key), icon::CLOSE, theme::p().surface2)
                                    .invisible()
                                    .group_hover("wt-row", |s| s.visible())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.remove_worktree(repo2.clone(), wt_path.clone(), window, cx)
                                    })),
                            )
                        })
                        .into_any_element(),
                );
                for id in in_repo.iter().filter(|id| wt_of(id) == Some(wi)) {
                    placed.insert(*id);
                    rows.push(self.render_terminal_row(*id, 2, ws, cx));
                }
            }
            // In the repo but outside every listed worktree (or worktrees not loaded yet).
            let rest: Vec<i64> = in_repo.iter().copied().filter(|id| !placed.contains(id)).collect();
            for id in rest {
                placed.insert(id);
                rows.push(self.render_terminal_row(id, 1, ws, cx));
            }
        }

        let loose: Vec<i64> = listed.iter().copied().filter(|id| !placed.contains(id)).collect();
        if !loose.is_empty() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pt_2()
                    .pb_0p5()
                    .child(ico(icon::FOLDER, theme::p().subtext0).text_sm())
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::p().subtext0)).child("Other folders"))
                    .into_any_element(),
            );
            for id in loose {
                rows.push(self.render_terminal_row(id, 1, ws, cx));
            }
        }

        div().id("tree").flex_1().overflow_y_scroll().flex().flex_col().pb_2().children(rows)
    }

    fn port_row(&self, p: &PortInfo, owner_label: Option<String>, cx: &mut Context<Self>) -> AnyElement {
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
            .when(owner.is_some(), |d| d.cursor_pointer().hover(|s| s.bg(c(theme::p().surface0))))
            .child(ico(if owner.is_some() { icon::TERMINAL } else { icon::PLUG }, if owner.is_some() { theme::p().green } else { theme::p().overlay0 }).text_sm())
            .child(div().text_sm().font_weight(FontWeight::BOLD).text_color(c(theme::p().peach)).child(format!(":{port}")))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(div().text_xs().truncate().child(owner_label.unwrap_or_else(|| "external".into())))
                    .child(div().text_xs().truncate().text_color(c(theme::p().overlay0)).child(p.cmd.clone())),
            )
            .child(
                icon_button(("port-open", key), icon::GLOBE, theme::p().overlay0).on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.stop_propagation();
                    this.open_in_browser(port);
                })),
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

    fn render_ports(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        let ws_dirs: Vec<std::path::PathBuf> = self
            .ws_repos(ws)
            .into_iter()
            .flat_map(|r| {
                let mut v = vec![r.clone()];
                v.extend(self.repos.get(&r).into_iter().flatten().map(|w| w.path.clone()));
                v
            })
            .collect();
        let mine: Vec<&PortInfo> = self
            .ports
            .iter()
            .filter(|p| match p.owner {
                Some(id) => ws.terminals.contains(&id),
                None => p.cwd.as_ref().is_some_and(|c| ws_dirs.iter().any(|d| c.starts_with(d))),
            })
            .collect();
        let others: Vec<&PortInfo> = self
            .ports
            .iter()
            .filter(|p| p.owner.is_none() && !mine.iter().any(|m| m.port == p.port && m.pid == p.pid))
            .collect();
        let rows: Vec<AnyElement> = mine
            .iter()
            .map(|p| {
                let label = p.owner.map(|id| format!("▸ {}", self.display_name(id, cx)));
                self.port_row(p, label, cx)
            })
            .collect();
        let show_others = self.show_other_ports;
        let other_rows: Vec<AnyElement> =
            if show_others { others.iter().map(|p| self.port_row(p, None, cx)).collect() } else { vec![] };

        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c(theme::p().surface0))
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
                            .child(format!("{} others {}", others.len(), if show_others { "▾" } else { "▸" }))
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
                        d.child(div().px_3().text_xs().text_color(c(theme::p().overlay0)).child("No active servers in this workspace"))
                    })
                    .children(rows)
                    .children(other_rows),
            )
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hs = self.hooks_status;
        let mark = |ok: bool, name: &str| format!("{}{}", if ok { "✓ " } else { "· " }, name);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(c(theme::p().surface0))
            .when_some(self.banner.clone(), |d, (err, msg)| {
                d.child(
                    div()
                        .id("banner")
                        .cursor_pointer()
                        .p_2()
                        .rounded_md()
                        .text_xs()
                        .bg(c(if err { theme::p().red } else { theme::p().green }).opacity(0.15))
                        .text_color(c(if err { theme::p().red } else { theme::p().green }))
                        .child(msg)
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.banner = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(c(theme::p().overlay0))
                    .child(ico(icon::HOOK, if hs.all() { theme::p().green } else { theme::p().yellow }))
                    .child(format!("{}  {}  {}", mark(hs.claude, "claude"), mark(hs.codex, "codex"), mark(hs.opencode, "opencode")))
                    .when(!hs.all(), |d| {
                        d.child(div().flex_1()).child(
                            div()
                                .id("install-hooks")
                                .cursor_pointer()
                                .px_1p5()
                                .rounded_sm()
                                .bg(c(theme::p().surface0))
                                .text_color(c(theme::p().text))
                                .hover(|s| s.bg(c(theme::p().surface1)))
                                .child("Install")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_hooks(window, cx))),
                        )
                    }),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sb = div()
            .w(px(272.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::surface(theme::p().mantle))
            .border_r_1()
            .border_color(c(theme::p().surface0))
            // Room for the traffic lights; also drags the window.
            .child(div().h(px(38.)).w_full().on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()))
            .child(self.render_switcher(cx));
        if let Some(ws) = self.active_ws() {
            sb = sb.child(self.render_ws_header(ws, cx)).child(self.render_tree(ws, cx)).child(self.render_ports(ws, cx));
        }
        sb.child(self.render_footer(cx))
    }

    fn render_tabs(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = ws.terminals.iter().map(|id| {
            let id = *id;
            let focused = ws.active_terminal() == Some(id);
            let visible = ws.panes.contains(&id);
            let e = self.terms.get(&id);
            let state = e.filter(|e| e.tracker.agent_id.is_some()).map(|e| e.tracker.state);
            div()
                .id(("tab", id as u64))
                .group("tab")
                .flex()
                .items_center()
                .gap_1p5()
                .h_full()
                .px_3()
                .max_w(px(200.))
                .cursor_pointer()
                .border_r_1()
                .border_color(c(theme::p().surface0))
                .text_sm()
                .when(focused, |d| d.bg(theme::surface(theme::p().base)).text_color(c(theme::p().text)).border_t_2().border_color(c(ws.accent())))
                .when(!focused, |d| d.text_color(c(if visible { theme::p().subtext0 } else { theme::p().overlay0 })).hover(|s| s.bg(c(theme::p().surface0))))
                .when_some(state, |d, s| d.child(dot(c(state_color(s)))))
                .child(div().truncate().child(self.display_name(id, cx)))
                .child(
                    icon_button(("tab-close", id as u64), icon::CLOSE, theme::p().surface2)
                        .invisible()
                        .group_hover("tab", |s| s.visible())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_terminal(id, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show_terminal(id, window, cx)))
        });
        div()
            .h(px(36.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(theme::surface(theme::p().mantle))
            .border_b_1()
            .border_color(c(theme::p().surface0))
            .child(div().id("tabs").flex().h_full().overflow_x_scroll().children(tabs))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        if ev.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .px_2()
                    .child(
                        icon_button("tab-new", icon::PLUS, theme::p().subtext0)
                            .text_sm()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_terminal(None, window, cx))),
                    )
                    .child(
                        icon_button("tab-split", icon::SPLIT, theme::p().subtext0)
                            .text_sm()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.split_right(window, cx))),
                    ),
            )
    }

    fn render_panes(&self, ws: &WorkspaceState, cx: &mut Context<Self>) -> impl IntoElement {
        if ws.panes.is_empty() {
            return div()
                .flex_1()
                .bg(theme::surface(theme::p().base))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(c(theme::p().overlay0))
                .child(ico(icon::TERMINAL, theme::p().surface2).text_3xl())
                .child("No terminals in this workspace")
                .child(
                    div()
                        .id("empty-new")
                        .cursor_pointer()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(c(theme::p().surface0))
                        .text_color(c(theme::p().text))
                        .hover(|s| s.bg(c(theme::p().surface1)))
                        .child("New terminal  ⌘T")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_terminal(None, window, cx))),
                );
        }
        let multi = ws.panes.len() > 1;
        let panes = ws.panes.iter().enumerate().filter_map(|(i, id)| {
            let e = self.terms.get(id)?;
            let focused = i == ws.focused_pane;
            let accent = ws.accent();
            Some(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(120.))
                    .flex()
                    .flex_col()
                    .when(i > 0, |d| d.border_l_1().border_color(c(theme::p().surface0)))
                    .when(multi, |d| {
                        d.child(
                            div()
                                .h(px(24.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .text_xs()
                                .bg(theme::surface(theme::p().mantle))
                                .border_b_1()
                                .border_color(c(if focused { accent } else { theme::p().surface0 }))
                                .text_color(c(if focused { theme::p().text } else { theme::p().overlay0 }))
                                .child(div().flex_1().truncate().child(self.display_name(*id, cx)))
                                .child(
                                    icon_button(("pane-close", i as u64), icon::CLOSE, theme::p().overlay0)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.close_pane(i, window, cx))),
                                ),
                        )
                    })
                    .child(div().flex_1().overflow_hidden().child(e.view.clone())),
            )
        });
        div().flex_1().flex().flex_row().overflow_hidden().children(panes)
    }

    fn render_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.modal.as_ref()?;
        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .pt(px(140.))
                .bg(c(theme::p().crust).opacity(0.6))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss_modal(window, cx)))
                .child(
                    div()
                        .id("modal")
                        .w(px(440.))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .bg(c(theme::p().base))
                        .border_1()
                        .border_color(c(theme::p().surface1))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().font_weight(FontWeight::BOLD).child(m.title.clone()))
                        .child(m.input.clone())
                        .child(div().text_xs().text_color(c(theme::p().overlay0)).child("Enter to confirm · Esc to cancel")),
                ),
        )
    }
}

impl Render for Telar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_focused_pane(window, cx);
        let main = match self.active_ws() {
            Some(ws) => div().flex_1().h_full().flex().flex_col().overflow_hidden().child(self.render_tabs(ws, cx)).child(self.render_panes(ws, cx)),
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
                        .bg(c(theme::p().surface0))
                        .text_color(c(theme::p().text))
                        .hover(|s| s.bg(c(theme::p().surface1)))
                        .child("New workspace  ⌘N")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_workspace_dialog(window, cx))),
                )
                .when(!self.closed.is_empty(), |d| d.child(div().text_xs().child("or reopen one from «Closed» in the sidebar"))),
        };
        div()
            .id("telar")
            .key_context("Telar")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .text_color(c(theme::p().text))
            .text_sm()
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| this.new_terminal(None, window, cx)))
            .on_action(cx.listener(|this, _: &CloseTerminal, window, cx| {
                if let Some(id) = this.active_ws().and_then(|w| w.active_terminal()) {
                    this.close_terminal(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| this.split_right(window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle_tab(-1, window, cx)))
            .on_action(cx.listener(|this, _: &NextWorkspace, window, cx| this.cycle_workspace(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevWorkspace, window, cx| this.cycle_workspace(-1, window, cx)))
            .on_action(cx.listener(|this, _: &AddWorkspace, window, cx| this.new_workspace_dialog(window, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| this.open_folder_dialog(window, cx)))
            .child(self.render_sidebar(cx))
            .child(main)
            .children(self.render_modal(cx))
    }
}
