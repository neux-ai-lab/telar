//! Agents section (left) and agent detail panel (right).
use super::*;

fn sub_dot(running: bool) -> Div {
    dot(c(if running { ui::PURPLE } else { ui::GREEN }), 6.)
}

impl Telar {
    /// Shown in Agents while no agent has hooks installed: hooks feed live status.
    fn render_hooks_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.hooks_status.any() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p(px(10.))
                .rounded(px(9.))
                .border_1()
                .border_color(c(ui::ORANGE).opacity(0.22))
                .bg(c(ui::ORANGE).opacity(0.06))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Install agent hooks"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(ui::TEXT2))
                        .child("See live status and sub-agents of your coding agents."),
                )
                .child(
                    button("install-hooks", "Install hooks")
                        .w_full()
                        .h(px(28.))
                        .text_size(px(12.))
                        .text_color(c(ui::TEXT))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.install_hooks(window, cx)
                        })),
                ),
        )
    }

    pub(super) fn render_agents(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agents = self.ordered_agents(ws);
        let selected = self.inspected_agent(ws);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section("Agents"))
            .children(self.render_hooks_banner(cx))
            .when(agents.is_empty() && self.hooks_status.any(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(c(ui::MUTED))
                        .child("No active agents"),
                )
            })
            .children(agents.into_iter().map(|(id, entry)| {
                let on = selected == Some(id);
                let tracker = &entry.tracker;
                let color = c(self.agent_color(entry));
                let (_, branch) = self.terminal_context(id);
                let subs = tracker.visible_subagents().count();
                let purple = c(ui::PURPLE);
                let row = div()
                    .id(("agent-card", id as u64))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .w_full()
                    .p(px(10.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if on {
                        purple.opacity(0.35)
                    } else {
                        theme::glass(0.07)
                    })
                    .bg(if on {
                        purple.opacity(0.08)
                    } else {
                        theme::glass(0.025)
                    })
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(theme::glass(0.06))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(glow_dot(color, 8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        entry
                                            .agent_name(&self.registry)
                                            .map(str::to_string)
                                            .unwrap_or_else(|| self.display_name(id, cx)),
                                    ),
                            )
                            .when_some(tracker.pid, |d, pid| {
                                d.child(
                                    div()
                                        .font_family(theme::mono())
                                        .text_size(px(10.))
                                        .text_color(c(ui::MUTED))
                                        .child(format!("pid {pid}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(c(ui::TEXT2))
                            .child(
                                tracker
                                    .detail
                                    .clone()
                                    .unwrap_or_else(|| tracker.state.label().into()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(11.))
                            .text_color(c(ui::MUTED))
                            .child(format!(
                                "{} · {}",
                                branch.unwrap_or_else(|| "no worktree".into()),
                                if subs == 0 {
                                    "no sub-agents".to_string()
                                } else {
                                    format!("{subs} sub-agents")
                                }
                            )),
                    )
                    .children(tracker.visible_subagents().map(|sub| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .ml_1()
                            .py(px(3.))
                            .pl(px(10.))
                            .border_l_1()
                            .border_color(theme::glass(0.12))
                            .text_size(px(12.))
                            .child(sub_dot(sub.running))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(c(ui::TEXT2))
                                    .child(sub.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::MUTED))
                                    .child(if sub.running { "running" } else { "done" }),
                            )
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_inspector(true, cx);
                        this.show_terminal(id, window, cx)
                    }));
                let label = entry
                    .agent_name(&self.registry)
                    .unwrap_or("Agent")
                    .to_owned();
                self.reorder_row(
                    row,
                    reorder::Row::Agent(ws.rec.id, id),
                    label,
                    reorder::List::Sidebar,
                    cx,
                )
            }))
    }

    /// The agent shown in the right panel: the focused terminal's, else the workspace's first.
    fn inspected_agent(&self, ws: &WorkspaceState) -> Option<i64> {
        ws.active_terminal()
            .filter(|id| {
                self.terms
                    .get(id)
                    .is_some_and(|e| e.tracker.agent_id.is_some())
            })
            .or_else(|| self.ws_agents(ws).first().map(|(id, _)| *id))
    }

    pub(crate) fn open_in_zed(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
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

    /// Opens the inspected session's folder (agent, else focused terminal) in Zed.
    pub(super) fn open_active_in_zed(&mut self, cx: &mut Context<Self>) {
        let path = self
            .active_ws()
            .and_then(|ws| self.inspected_agent(ws).or(ws.active_terminal()))
            .and_then(|id| self.terms.get(&id))
            .map(|e| e.cwd.clone());
        match path {
            Some(path) => self.open_in_zed(path, cx),
            None => {
                self.banner = Some((true, "Open a terminal first".into()));
                cx.notify();
            }
        }
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let agent = ws
            .and_then(|ws| self.inspected_agent(ws))
            .and_then(|id| self.terms.get(&id).map(|e| (id, e)));
        let has_target = ws.and_then(|ws| ws.active_terminal()).is_some() || agent.is_some();
        let body = match agent {
            None => div()
                .text_color(c(ui::MUTED))
                .child("No active agents in this workspace."),
            Some((id, entry)) => {
                let tracker = &entry.tracker;
                let subs: Vec<_> = tracker.visible_subagents().collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(section("Agent").px_0())
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        entry
                                            .agent_name(&self.registry)
                                            .map(str::to_string)
                                            .unwrap_or_else(|| self.display_name(id, cx)),
                                    ),
                            )
                            .child(
                                div().text_color(c(ui::TEXT2)).child(
                                    tracker
                                        .detail
                                        .clone()
                                        .unwrap_or_else(|| tracker.state.label().into()),
                                ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .font_family(theme::mono())
                                    .text_size(px(11.))
                                    .text_color(c(ui::MUTED))
                                    .child(dot(c(state_color(tracker.state)), 6.))
                                    .child(format!(
                                        "{} · {}",
                                        tracker.state.label(),
                                        elapsed(tracker.since.elapsed().as_secs())
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(theme::mono())
                                    .text_size(px(11.))
                                    .text_color(c(ui::MUTED))
                                    .child(if tracker.hooks_active {
                                        format!(
                                            "detected by hook {}",
                                            tracker.last_hook.as_deref().unwrap_or("connected")
                                        )
                                    } else {
                                        "detected by process tree".into()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(section("Sub-agents").px_0())
                            .when(tracker.omitted_subagents > 0, |d| {
                                d.child(div().text_size(px(11.)).text_color(c(ui::ORANGE)).child(
                                    format!(
                                        "{} more omitted (tracking limit)",
                                        tracker.omitted_subagents
                                    ),
                                ))
                            })
                            .when(subs.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .px(px(10.))
                                        .py_2()
                                        .rounded(px(8.))
                                        .bg(theme::glass(0.04))
                                        .child(dot(c(0x4b5160), 7.))
                                        .child(div().flex_1().child(if tracker.hooks_active {
                                            "None active"
                                        } else {
                                            "Install hooks to see sub-agents"
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(c(ui::MUTED))
                                                .child("—"),
                                        ),
                                )
                            })
                            .children(subs.iter().map(|sub| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px(px(10.))
                                    .py_2()
                                    .rounded(px(8.))
                                    .bg(theme::glass(0.04))
                                    .child(sub_dot(sub.running))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(sub.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(c(ui::MUTED))
                                            .child(if sub.running { "running" } else { "done" }),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(section("Files touched").px_0())
                            .when(tracker.touched_files.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(c(ui::MUTED))
                                        .child("No edits reported yet."),
                                )
                            })
                            .children(tracker.touched_files.iter().map(|path| {
                                let label = std::path::Path::new(path)
                                    .strip_prefix(&entry.cwd)
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|_| path.clone());
                                div()
                                    .truncate()
                                    .font_family(theme::mono())
                                    .text_size(px(11.5))
                                    .text_color(c(ui::TEXT2))
                                    .child(label)
                            })),
                    )
            }
        };
        div()
            .id("inspector")
            .w(px(280.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .overflow_y_scroll()
            .bg(c(ui::PANEL).opacity(0.25))
            .border_l_1()
            .border_color(ui::divider())
            .child(body)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        button("open-in-zed", "Open in Zed")
                            .h(px(36.))
                            .text_color(c(ui::TEXT))
                            .when(!has_target, |d| d.opacity(0.5))
                            .child(kbd("⌘⇧E"))
                            .on_click(cx.listener(|this, _, _, cx| this.open_active_in_zed(cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .h(px(36.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::glass(0.12))
                            .text_color(c(ui::MUTED))
                            .child("Review diff in Zed")
                            .child(
                                div()
                                    .px_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(theme::glass(0.14))
                                    .text_size(px(10.))
                                    .child("phase 2"),
                            ),
                    ),
            )
    }
}
