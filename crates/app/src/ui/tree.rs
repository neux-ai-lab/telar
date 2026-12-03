//! Tree presentation; no process or persistence I/O.
use super::*;

impl Telar {
    pub(super) fn render_terminal_row(
        &self,
        id: i64,
        depth: usize,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(e) = self.terms.get(&id) else {
            return div().into_any_element();
        };
        let name = self.display_name(id, cx);
        let visible = ws.panes.contains(&id);
        let focused = ws.active_terminal() == Some(id);
        let agent = e
            .tracker
            .agent_id
            .as_deref()
            .and_then(|a| self.registry.get(a));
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
                .when(focused, |d| d.bg(theme::glass(0.06)))
                .when(!focused && visible, |d| d.bg(theme::glass(0.03)))
                .hover(|s| s.bg(theme::glass(0.06)))
                .child(ico(glyph, gcolor).text_sm())
                .child(div().flex_1().truncate().text_sm().child(name))
                .when(agent.is_none() && depth <= 1, |d| {
                    let home = dirs::home_dir().unwrap_or_default();
                    let short = e
                        .cwd
                        .strip_prefix(&home)
                        .map(|p| format!("~/{}", p.display()))
                        .unwrap_or_else(|_| e.cwd.display().to_string());
                    d.child(
                        div()
                            .max_w(px(110.))
                            .truncate()
                            .text_xs()
                            .text_color(c(theme::p().overlay0))
                            .child(short),
                    )
                })
                .when(agent.is_some(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(dot(c(state_color(state))))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c(state_color(state)))
                                    .child(state.label()),
                            ),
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
                        this.open_modal(
                            ModalKind::RenameTerminal(id),
                            "Rename terminal",
                            "name (empty = automatic)",
                            &rename_name,
                            window,
                            cx,
                        );
                    } else {
                        this.show_terminal(id, window, cx);
                    }
                })),
        );
        if let Some(detail) = e
            .tracker
            .detail
            .clone()
            .filter(|_| matches!(state, AgentState::Waiting | AgentState::Error))
        {
            col = col.child(
                div()
                    .pl(indent + px(22.))
                    .pr_2()
                    .text_xs()
                    .text_color(c(state_color(state)))
                    .truncate()
                    .child(detail),
            );
        }
        for s in e.tracker.visible_subagents() {
            let color = if s.running {
                theme::p().blue
            } else {
                theme::p().overlay0
            };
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
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(c(if s.running {
                                theme::p().text
                            } else {
                                theme::p().overlay0
                            }))
                            .child(s.label.clone()),
                    )
                    .when_some(s.kind.clone(), |d, k| {
                        d.child(div().text_color(c(theme::p().overlay0)).child(k))
                    })
                    .child(ico(if s.running { "●" } else { icon::CHECK }, color)),
            );
        }
        col.into_any_element()
    }

    pub(super) fn render_tree(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Port owners and agents have their own sections, avoiding duplicate rows.
        let listed: Vec<i64> = ws
            .terminals
            .iter()
            .copied()
            .filter(|id| {
                self.ports_of(*id).is_empty()
                    && self
                        .terms
                        .get(id)
                        .is_some_and(|e| e.tracker.agent_id.is_none())
            })
            .collect();
        let mut placed = std::collections::HashSet::new();
        let mut rows: Vec<AnyElement> = vec![];

        for (ri, repo) in self.ws_repos(ws).into_iter().enumerate() {
            let repo_name = repo
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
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
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(repo_name),
                    )
                    .child(
                        icon_button(("wt-add", ri as u64), icon::PLUS, theme::p().overlay0)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_modal(
                                    ModalKind::NewWorktree {
                                        repo: repo_add.clone(),
                                    },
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
                .filter(|id| {
                    self.terms
                        .get(id)
                        .is_some_and(|e| self.repo_of.get(&e.cwd) == Some(&Some(repo.clone())))
                })
                .collect();
            for (wi, wt) in worktrees.iter().enumerate() {
                let path = wt.path.clone();
                let repo2 = repo.clone();
                let wt_path = wt.path.clone();
                let row_path = wt.path.clone();
                let selected = ws
                    .terminals
                    .iter()
                    .copied()
                    .find(|id| wt_of(id) == Some(wi));
                let is_main = wt.is_main;
                let active = ws
                    .active_terminal()
                    .and_then(|id| self.terms.get(&id))
                    .is_some_and(|e| {
                        worktrees
                            .iter()
                            .filter(|w| e.cwd.starts_with(&w.path))
                            .max_by_key(|w| w.path.as_os_str().len())
                            .is_some_and(|w| w.path == wt.path)
                    });
                let key = (ri * 1000 + wi) as u64;
                rows.push(
                    div()
                        .id(("worktree-row", key))
                        .group("wt-row")
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::glass(0.05)))
                        .mx_2()
                        .rounded_md()
                        .when(active, |d| d.bg(theme::glass(0.06)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(26.))
                        .pr_2()
                        .pt_1()
                        .pb_0p5()
                        .child(
                            ico(
                                icon::BRANCH,
                                if is_main {
                                    theme::p().green
                                } else {
                                    theme::p().mauve
                                },
                            )
                            .text_sm(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_sm()
                                .text_color(c(theme::p().subtext0))
                                .child(wt.label()),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(c(theme::p().overlay0))
                                .child(if is_main { "main" } else { "worktree" }),
                        )
                        .child(
                            icon_button(("wt-term", key), icon::TERMINAL, theme::p().overlay0)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.new_terminal(Some(path.clone()), window, cx);
                                })),
                        )
                        .when(!is_main, |d| {
                            d.child(
                                icon_button(("wt-rm", key), icon::CLOSE, theme::p().surface2)
                                    .invisible()
                                    .group_hover("wt-row", |s| s.visible())
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.remove_worktree(
                                                repo2.clone(),
                                                wt_path.clone(),
                                                window,
                                                cx,
                                            )
                                        },
                                    )),
                            )
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| match selected {
                                Some(id) => this.show_terminal(id, window, cx),
                                None => this.new_terminal(Some(row_path.clone()), window, cx),
                            },
                        ))
                        .into_any_element(),
                );
                for id in in_repo.iter().filter(|id| wt_of(id) == Some(wi)) {
                    placed.insert(*id);
                    rows.push(self.render_terminal_row(*id, 2, ws, cx));
                }
            }
            // In the repo but outside every listed worktree (or worktrees not loaded yet).
            let rest: Vec<i64> = in_repo
                .iter()
                .copied()
                .filter(|id| !placed.contains(id))
                .collect();
            for id in rest {
                placed.insert(id);
                rows.push(self.render_terminal_row(id, 1, ws, cx));
            }
        }

        let loose: Vec<i64> = listed
            .iter()
            .copied()
            .filter(|id| !placed.contains(id))
            .collect();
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
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(theme::p().subtext0))
                            .child("Other folders"),
                    )
                    .into_any_element(),
            );
            for id in loose {
                rows.push(self.render_terminal_row(id, 1, ws, cx));
            }
        }

        div()
            .id("tree")
            .flex_shrink_0()
            .flex()
            .flex_col()
            .pb_2()
            .children(rows)
    }
}
