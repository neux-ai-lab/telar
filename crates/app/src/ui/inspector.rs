//! Live agent cards and session inspector.
use super::*;

impl Telar {
    pub(super) fn render_agents(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agents: Vec<_> = ws
            .terminals
            .iter()
            .filter_map(|id| {
                self.terms
                    .get(id)
                    .filter(|e| e.tracker.agent_id.is_some())
                    .map(|e| (*id, e))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3()
            .child(caption(format!("AGENTS  {}", agents.len())))
            .when(agents.is_empty(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(c(theme::p().overlay0))
                        .child("Run a coding agent in any terminal to see it here."),
                )
            })
            .children(agents.into_iter().map(|(id, entry)| {
                let focused = ws.active_terminal() == Some(id);
                let tracker = &entry.tracker;
                let color = tracker
                    .agent_id
                    .as_deref()
                    .and_then(|a| self.registry.get(a))
                    .map(|a| a.color_u32())
                    .unwrap_or(theme::p().blue);
                let (_, branch) = self.terminal_context(id);
                div()
                    .id(("agent-card", id as u64))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(if focused {
                        c(color).opacity(0.40)
                    } else {
                        theme::glass(0.10)
                    })
                    .bg(if focused {
                        c(color).opacity(0.07)
                    } else {
                        theme::glass(0.02)
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::glass(0.06)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(c(color)))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.display_name(id, cx)),
                            )
                            .when_some(tracker.pid, |d, pid| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .font_family(theme::mono())
                                        .text_color(c(theme::p().overlay0))
                                        .child(format!("pid {pid}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(c(theme::p().subtext0))
                            .child(
                                tracker
                                    .detail
                                    .clone()
                                    .unwrap_or_else(|| tracker.state.label().into()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().overlay0))
                            .child(format!(
                                "{} · {} subagents",
                                branch.unwrap_or_else(|| "no worktree".into()),
                                tracker.visible_subagents().count()
                            )),
                    )
                    .children(tracker.visible_subagents().map(|sub| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pl_2()
                            .border_l_1()
                            .border_color(theme::glass(0.12))
                            .text_xs()
                            .child(dot(c(if sub.running {
                                theme::p().mauve
                            } else {
                                theme::p().green
                            })))
                            .child(div().flex_1().truncate().child(sub.label.clone()))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(c(theme::p().overlay0))
                                    .child(if sub.running { "running" } else { "done" }),
                            )
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.show_terminal(id, window, cx)),
                    )
            }))
    }

    fn open_in_zed(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    telarterm_sys::command::run(
                        std::process::Command::new("/usr/bin/open")
                            .args(["-a", "Zed"])
                            .arg(path),
                        std::time::Duration::from_secs(5),
                        &telarterm_sys::command::Cancellation::default(),
                    )
                })
                .await;
            let error = match result {
                Ok(output) if output.status.success() => None,
                Ok(output) => Some(format!(
                    "Could not open Zed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
                Err(error) => Some(format!("Could not open Zed: {error}")),
            };
            if let Some(error) = error {
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some((true, error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_ws().and_then(|ws| ws.active_terminal());
        let entry = active.and_then(|id| self.terms.get(&id));
        let mut panel = div()
            .w(px(276.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme::glass(0.08));
        let Some(entry) = entry else {
            return panel.child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(caption("INSPECTOR"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(theme::p().overlay0))
                            .child("Select a terminal to inspect its session."),
                    ),
            );
        };
        let tracker = &entry.tracker;
        let id = active.unwrap();
        let (cwd, branch) = self.terminal_context(id);
        let is_agent = tracker.agent_id.is_some();
        let title = entry
            .agent_name(&self.registry)
            .unwrap_or("Terminal")
            .to_string();
        let mut contents = div()
            .id("inspector-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_5()
            .p_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(caption(if is_agent { "AGENT" } else { "TERMINAL" }))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().text_sm().text_color(c(theme::p().subtext0)).child(
                        tracker.detail.clone().unwrap_or_else(|| {
                            if is_agent {
                                tracker.state.label().into()
                            } else {
                                "Interactive terminal session".into()
                            }
                        }),
                    ))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_family(theme::mono())
                            .text_color(c(theme::p().overlay0))
                            .child(if tracker.hooks_active {
                                format!(
                                    "hook · {}",
                                    tracker.last_hook.as_deref().unwrap_or("connected")
                                )
                            } else if is_agent {
                                "detected via process / screen".into()
                            } else {
                                "live PTY session".into()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("SESSION"))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().subtext0))
                            .child(cwd),
                    )
                    .when_some(branch, |d, branch| {
                        d.child(
                            badge(format!("{}  {branch}", icon::BRANCH)).font_family(theme::mono()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(c(state_color(tracker.state))))
                            .child(div().text_xs().child(if is_agent {
                                tracker.state.label()
                            } else {
                                "connected"
                            }))
                            .when(is_agent, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(c(theme::p().overlay0))
                                        .child(elapsed(tracker.since.elapsed().as_secs())),
                                )
                            }),
                    ),
            );
        if is_agent {
            contents =
                contents.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(caption("SUBAGENTS"))
                        .when(tracker.omitted_subagents > 0, |d| {
                            d.child(div().text_xs().text_color(c(theme::p().yellow)).child(
                                format!(
                                    "{} additional subagents omitted (tracking limit)",
                                    tracker.omitted_subagents
                                ),
                            ))
                        })
                        .when(tracker.visible_subagents().count() == 0, |d| {
                            d.child(div().text_xs().text_color(c(theme::p().overlay0)).child(
                                if tracker.hooks_active {
                                    "No subagents reported."
                                } else {
                                    "Install hooks to receive subagent events."
                                },
                            ))
                        })
                        .children(tracker.visible_subagents().map(|sub| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .p_2()
                                .rounded_md()
                                .bg(theme::glass(0.04))
                                .child(dot(c(if sub.running {
                                    theme::p().mauve
                                } else {
                                    theme::p().green
                                })))
                                .child(div().flex_1().truncate().text_xs().child(sub.label.clone()))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(c(theme::p().overlay0))
                                        .child(if sub.running { "running" } else { "done" }),
                                )
                        })),
                );
            contents = contents.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(caption("FILES TOUCHED"))
                    .when(tracker.touched_files.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(c(theme::p().overlay0))
                                .child("No file edits reported by hooks yet."),
                        )
                    })
                    .children(tracker.touched_files.iter().map(|path| {
                        let label = std::path::Path::new(path)
                            .strip_prefix(&entry.cwd)
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| path.clone());
                        div()
                            .text_xs()
                            .truncate()
                            .font_family(theme::mono())
                            .text_color(c(theme::p().subtext0))
                            .child(label)
                    }))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c(theme::p().overlay0))
                            .child("Observed edit hooks, not a Git diff."),
                    ),
            );
        }
        let path = entry.cwd.clone();
        panel = panel.child(contents).child(
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(button("open-in-zed", "Open in Zed").w_full().on_click(
                    cx.listener(move |this, _, _, cx| this.open_in_zed(path.clone(), cx)),
                ))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_center()
                        .text_color(c(theme::p().overlay0))
                        .child("Diff review · coming soon"),
                ),
        );
        panel
    }
}
