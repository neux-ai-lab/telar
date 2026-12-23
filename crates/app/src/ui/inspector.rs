//! Agents section (left) and agent detail panel (right).
use super::*;
use crate::app::agent_usage::AccountQuotas;
use crate::app::files::PanelTab;
use telarterm_hooks::install;

fn sub_dot(running: bool) -> Div {
    dot(c(if running { ui::purple() } else { ui::green() }), 6.)
}

/// Color of a "% left" figure: calm while there is room, warm as it runs out.
fn remaining_color(remaining: f64) -> u32 {
    if remaining < 15. {
        ui::red()
    } else if remaining < 40. {
        ui::orange()
    } else {
        ui::green()
    }
}

/// Account limits worth showing. Windows that already reset are dropped
/// upstream; no countdown is shown.
fn quota_rows(quotas: AccountQuotas) -> Vec<(&'static str, f64)> {
    [
        ("Session (5h)", quotas.five_hour),
        ("Daily", quotas.one_day),
        ("Weekly", quotas.seven_day),
    ]
    .into_iter()
    .filter_map(|(label, quota)| Some((label, quota?.remaining)))
    .collect()
}

/// A 22 px bar of what remains, for the compact agent row.
fn mini_meter(remaining: f64) -> Div {
    div()
        .h(px(3.))
        .w(px(22.))
        .rounded_full()
        .bg(theme::well())
        .child(
            div()
                .h_full()
                .rounded_full()
                .w(gpui::relative((remaining / 100.).clamp(0., 1.) as f32))
                .bg(c(remaining_color(remaining))),
        )
}

/// Everything the hover card of an agent row shows, owned so the tooltip view can keep it.
#[derive(Clone)]
struct AgentSummary {
    name: String,
    color: u32,
    state: AgentState,
    activity: String,
    since: String,
    path: String,
    branch: Option<String>,
    pid: Option<u32>,
    context: Option<f64>,
    quotas: Vec<(&'static str, f64)>,
    tokens: Vec<(&'static str, String)>,
    cost: Option<f64>,
    subs: Vec<(String, bool)>,
}

impl Telar {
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
            .gap(px(2.))
            .child(section("Agents").pb_1().when_some(
                self.hooks_status.action_label(),
                |section, action| {
                    section.child(
                        button("install-hooks", action)
                            .h(px(22.))
                            .text_xs()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.install_hooks(window, cx)),
                            ),
                    )
                },
            ))
            .when(agents.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No active agents"),
                )
            })
            .children(agents.into_iter().map(|(id, entry)| {
                let on = selected == Some(id);
                let tracker = &entry.tracker;
                let color = self.agent_color(entry);
                let (_, branch) = self.terminal_context(id);
                let cwd = tracker
                    .reported_cwd
                    .as_ref()
                    .or(entry.agent_cwd.as_ref())
                    .unwrap_or(&entry.cwd);
                let activity = tracker
                    .activity
                    .unwrap_or_else(|| match tracker.state {
                        AgentState::Waiting => "Waiting for input",
                        state => state.label(),
                    })
                    .to_owned();
                let name = entry
                    .agent_name(&self.registry)
                    .map(str::to_string)
                    .unwrap_or_else(|| self.display_name(id, cx));
                let counts = self.agent_token_totals(entry);
                let account = self.agent_quotas(entry);
                // Second bar: the tightest limit the user is most likely to hit.
                let limit = account.five_hour.or(account.seven_day).or(account.one_day);
                let session_tokens = tracker.usage.session_tokens.or_else(|| {
                    let (session, tokens) = entry.observed_session_tokens.as_ref()?;
                    (tracker.session_id() == Some(session.as_str())).then_some(*tokens)
                });
                let summary = AgentSummary {
                    name: name.clone(),
                    color,
                    state: tracker.state,
                    activity: activity.clone(),
                    since: elapsed(tracker.since.elapsed().as_secs()),
                    path: cwd.display().to_string(),
                    branch,
                    pid: tracker.pid,
                    context: tracker.usage.context,
                    quotas: quota_rows(account),
                    cost: tracker.usage.cost_usd,
                    tokens: [
                        ("Session", session_tokens),
                        ("24 h", counts.day),
                        ("7 days", counts.week),
                    ]
                    .into_iter()
                    .filter_map(|(label, n)| n.map(|n| (label, format_tokens(Some(n)))))
                    .collect(),
                    subs: tracker
                        .visible_subagents()
                        .map(|s| (s.label.clone(), s.running))
                        .collect(),
                };
                let running_subs = summary.subs.iter().filter(|(_, r)| *r).count();
                let context = summary.context;
                let purple = c(ui::purple());
                let row = div()
                    .id(("agent-card", id as u64))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(9.))
                    .when(on, |d| d.bg(theme::selected()))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(theme::glass(0.05))))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(120.))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ui::text()))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(c(match tracker.state {
                                AgentState::Idle => ui::muted(),
                                state => state_color(state),
                            }))
                            .child(activity),
                    )
                    .when(running_subs > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(purple.opacity(0.14))
                                .text_size(px(10.5))
                                .text_color(purple)
                                .child(format!("+{running_subs}")),
                        )
                    })
                    .when(context.is_some() || limit.is_some(), |d| {
                        // Context left on top, the account limit below.
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .gap(px(3.))
                                .children(context.map(mini_meter))
                                .children(limit.map(|q| mini_meter(q.remaining))),
                        )
                    })
                    .when_some(context, |d, remaining| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme::mono())
                                .text_size(px(10.5))
                                .text_color(c(remaining_color(remaining)))
                                .child(format!("{remaining:.0}%")),
                        )
                    })
                    .tooltip(move |_, cx| cx.new(|_| AgentHoverCard(summary.clone())).into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_inspector(true, cx);
                        this.show_panel_tab(PanelTab::Agent, cx);
                        this.show_terminal(id, window, cx)
                    }));
                self.reorder_row(
                    row,
                    reorder::Row::Agent(ws.rec.id, id),
                    name,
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
                    .is_some_and(|e| e.tracker.agent_id.is_some() || e.rec.recent_session.is_some())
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

    /// The inspected agent's details; `None` when the workspace runs none.
    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ws = self.active_ws()?;
        let id = self.inspected_agent(ws)?;
        let entry = self.terms.get(&id)?;
        let tracker = &entry.tracker;
        let usage = &tracker.usage;
        let hook_agent = tracker
            .agent_id
            .as_deref()
            .and_then(|agent_id| self.registry.get(agent_id))
            .and_then(|definition| match definition.hook.as_deref() {
                Some("claude") => Some(install::Agent::Claude),
                Some("codex") => Some(install::Agent::Codex),
                Some("opencode") => Some(install::Agent::OpenCode),
                _ => None,
            });
        let hook_notice = hook_agent.and_then(|agent| {
            let index = install::Agent::ALL
                .iter()
                .position(|candidate| *candidate == agent)?;
            let status = self.hooks_status.agents[index];
            (status != install::Status::Installed
                && self.dismissed_hook_nudges.contains(&(id, agent)))
            .then(|| {
                let message = if status == install::Status::UpdateAvailable {
                    format!("{} hooks need an update", agent.label())
                } else {
                    format!("{} hooks are not installed", agent.label())
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(7.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c(ui::orange()).opacity(0.35))
                    .bg(c(ui::orange()).opacity(0.08))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.5))
                            .text_color(c(ui::text2()))
                            .child(message),
                    )
                    .child(
                        button(
                            ("inspector-install-agent-hook", id as u64),
                            if status == install::Status::UpdateAvailable {
                                "Update"
                            } else {
                                "Install"
                            },
                        )
                        .h(px(24.))
                        .text_xs()
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.confirm_agent_hook(agent, false, window, cx)
                            },
                        )),
                    )
            })
        });
        let name = entry
            .agent_name(&self.registry)
            .map(str::to_string)
            .unwrap_or_else(|| self.display_name(id, cx));
        let detail = tracker
            .detail
            .clone()
            .filter(|d| !d.eq_ignore_ascii_case(tracker.state.label()));

        // Header: name, live state and what it is doing.
        let header = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ui::text()))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(c(match tracker.state {
                                AgentState::Idle => ui::muted(),
                                state => state_color(state),
                            }))
                            .child(format!(
                                "{} {}",
                                tracker.state.label(),
                                elapsed(tracker.since.elapsed().as_secs())
                            )),
                    ),
            )
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(c(ui::text2()))
                        .child(detail),
                )
            });

        // Context window.
        let context_rows: Vec<_> = [
            ("In context", usage.context_tokens),
            ("Model limit", usage.context_capacity),
            ("Cached input", usage.cached_input_tokens),
            ("Last output", usage.output_tokens),
        ]
        .into_iter()
        .filter_map(|(label, n)| n.map(|n| kv(label, format_tokens(Some(n)))))
        .collect();
        let context = (usage.context.is_some() || !context_rows.is_empty()).then(|| {
            panel_card("Context")
                .when_some(usage.context, |d, remaining| {
                    d.child(meter_row("Remaining", remaining, None))
                })
                .children(context_rows)
        });

        // Tokens, model and cost.
        let totals = self.agent_token_totals(entry);
        let session_tokens = usage.session_tokens.or_else(|| {
            let (session, tokens) = entry.observed_session_tokens.as_ref()?;
            (tracker.session_id() == Some(session.as_str())).then_some(*tokens)
        });
        let usage_rows: Vec<_> = [
            ("Model", usage.model.clone()),
            ("Session", session_tokens.map(|n| format_tokens(Some(n)))),
            (
                "Session input",
                usage.session_input_tokens.map(|n| format_tokens(Some(n))),
            ),
            (
                "Session output",
                usage.session_output_tokens.map(|n| format_tokens(Some(n))),
            ),
            ("Last 24 h", totals.day.map(|n| format_tokens(Some(n)))),
            ("Last 7 days", totals.week.map(|n| format_tokens(Some(n)))),
            (
                "Cost (est.)",
                usage.cost_usd.map(|cost| format!("${cost:.3}")),
            ),
        ]
        .into_iter()
        .filter_map(|(label, value)| value.map(|v| kv(label, v)))
        .collect();
        let usage_card = (!usage_rows.is_empty()).then(|| panel_card("Usage").children(usage_rows));

        // Provider quotas that are still current.
        let quotas: Vec<_> = quota_rows(self.agent_quotas(entry))
            .into_iter()
            .map(|(label, remaining)| meter_row(label, remaining, None))
            .collect();
        // Claude only reports context and limits through its status line.
        let is_claude = tracker
            .agent_id
            .as_deref()
            .and_then(|id| self.registry.get(id))
            .is_some_and(|def| def.hook.as_deref() == Some("claude"));
        let offer_metrics = is_claude
            && quotas.is_empty()
            && usage.context.is_none()
            && matches!(
                self.hooks_status.claude_usage,
                Some(install::Status::NotInstalled | install::Status::UpdateAvailable)
            );
        let limits = (!quotas.is_empty()).then(|| panel_card("Limits").children(quotas));

        let nothing_reported = context.is_none() && usage_card.is_none() && limits.is_none();
        // Only offer to resume once the agent has exited; while it runs the
        // session is already live in this terminal.
        let can_resume = tracker.agent_id.is_none()
            && entry
                .rec
                .recent_agent
                .as_deref()
                .and_then(|agent| self.registry.get(agent))
                .is_some_and(|agent| agent.resume_command("session").is_some())
            && entry
                .rec
                .recent_session
                .as_deref()
                .is_some_and(|s| !s.is_empty());
        let subs: Vec<_> = tracker.visible_subagents().collect();

        let body =
            div()
                .flex()
                .flex_col()
                .gap_3()
                .children(hook_notice)
                .child(header)
                .when(can_resume, |d| {
                    d.child(
                        button(("resume-session", id as u64), "Resume recent session")
                            .h(px(28.))
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resume_recent_session(id, cx)
                            })),
                    )
                })
                .when(nothing_reported, |d| {
                    d.child(panel_card("Usage").child(
                        div().text_size(px(12.)).text_color(c(ui::text2())).child(
                            if tracker.hooks_active {
                                "Waiting for the agent to report usage."
                            } else {
                                "Install hooks to see context and usage."
                            },
                        ),
                    ))
                })
                .when(offer_metrics, |d| {
                    d.child(
                        panel_card("Limits")
                            .child(div().text_size(px(12.)).text_color(c(ui::text2())).child(
                                "Claude reports context and limits through its status line.",
                            ))
                            .child(
                                button("inspector-claude-usage", "Enable usage metrics")
                                    .h(px(26.))
                                    .text_xs()
                                    .when(self.installing_hook, |b| b.opacity(0.5))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_agent_hook(
                                            install::Agent::Claude,
                                            true,
                                            window,
                                            cx,
                                        )
                                    })),
                            ),
                    )
                })
                .children(context)
                .children(limits)
                .children(usage_card)
                .when(!subs.is_empty() || tracker.omitted_subagents > 0, |d| {
                    d.child(
                        panel_card("Sub-agents")
                            .children(subs.iter().map(|sub| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(12.))
                                    .child(sub_dot(sub.running))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(c(ui::text()))
                                            .child(sub.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(c(ui::muted()))
                                            .child(if sub.running { "running" } else { "done" }),
                                    )
                            }))
                            .when(tracker.omitted_subagents > 0, |d| {
                                d.child(div().text_size(px(11.)).text_color(c(ui::orange())).child(
                                    format!("+{} more (tracking limit)", tracker.omitted_subagents),
                                ))
                            }),
                    )
                })
                .when(!tracker.observed_skills.is_empty(), |d| {
                    d.child(list_card("Skills", &tracker.observed_skills, false))
                })
                .when(!tracker.loaded_rules.is_empty(), |d| {
                    d.child(list_card("Rules", &tracker.loaded_rules, true))
                })
                .when(!tracker.touched_files.is_empty(), |d| {
                    d.child(
                        panel_card("Files touched").children(tracker.touched_files.iter().map(
                            |path| {
                                let label = std::path::Path::new(path)
                                    .strip_prefix(&entry.cwd)
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|_| path.clone());
                                div()
                                    .truncate()
                                    .font_family(theme::mono())
                                    .text_size(px(11.5))
                                    .text_color(c(ui::text2()))
                                    .child(label)
                            },
                        )),
                    )
                });

        Some(body)
    }

    /// Right panel: its tabs and the way out to Zed stay put, and only what is
    /// between them scrolls.
    pub(super) fn render_right_panel(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.shown_panel_tab();
        let focus_mode = self.appearance.focus_mode;
        piece(theme::raised())
            .id("right-panel")
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!focus_mode, |d| {
                d.child(
                    div().flex_shrink_0().p_4().pb_3().child(
                        segmented()
                            .child(
                                segment("panel-tab-agent", "Agent", tab == PanelTab::Agent)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_panel_tab(PanelTab::Agent, cx)
                                    })),
                            )
                            .child(
                                segment("panel-tab-files", "Files", tab == PanelTab::Files)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_panel_tab(PanelTab::Files, cx)
                                    })),
                            ),
                    ),
                )
            })
            .child(match tab {
                PanelTab::Files => self.render_files(cx).into_any_element(),
                PanelTab::Agent => div()
                    .id("inspector")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_4()
                    // The tabs above leave this room when they are there.
                    .when(focus_mode, |d| d.pt_4())
                    .map(|d| match self.render_inspector(cx) {
                        Some(agent) => d.child(agent),
                        None => d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(ui::muted()))
                                .child("No agent is running in this workspace."),
                        ),
                    })
                    .into_any_element(),
            })
            .when(!focus_mode, |d| {
                d.child(
                    div().flex_shrink_0().px_4().pt_3().pb_4().child(
                        button("open-in-zed", "Open in Zed")
                            .w_full()
                            .h(px(34.))
                            .text_color(c(ui::text()))
                            .child(kbd("⌘⇧E"))
                            .on_click(cx.listener(|this, _, _, cx| this.open_active_in_zed(cx))),
                    ),
                )
            })
    }
}

/// Hover card of a compact agent row: the details the row leaves out.
struct AgentHoverCard(AgentSummary);

impl Render for AgentHoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let s = &self.0;
        let state_hex = state_color(s.state);
        div()
            .w(px(260.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(9.))
            .border_1()
            .border_color(theme::glass(0.12))
            // Same tint as the terminals, fully opaque: no blur bleeds through the text.
            .bg(theme::overlay_surface())
            .text_size(px(12.))
            .text_color(c(ui::text()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(dot(c(s.color), 7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(s.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(c(ui::text2()))
                            .child(dot(c(state_hex), 6.))
                            .child(format!("{} · {}", s.state.label(), s.since)),
                    ),
            )
            .child(div().text_color(c(ui::text2())).child(s.activity.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .font_family(theme::mono())
                    .text_size(px(10.5))
                    .text_color(c(ui::muted()))
                    .child(div().truncate().child(tree::tail_path(&s.path, 40)))
                    .child(
                        div().truncate().child(
                            [s.branch.clone(), s.pid.map(|pid| format!("pid {pid}"))]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join(" · "),
                        ),
                    ),
            )
            .child(div().h(px(1.)).bg(theme::glass(0.08)))
            .child(match s.context {
                Some(remaining) => meter_row("Context", remaining, None),
                None => kv("Context", "Not reported".into()),
            })
            .children(
                s.quotas
                    .iter()
                    .map(|(label, remaining)| meter_row(label, *remaining, None)),
            )
            .when(s.quotas.is_empty(), |d| {
                d.child(kv("Limits", "Not reported".into()))
            })
            .when(!s.tokens.is_empty(), |d| {
                d.child(kv(
                    "Tokens",
                    s.tokens
                        .iter()
                        .map(|(label, value)| format!("{label} {value}"))
                        .collect::<Vec<_>>()
                        .join(" · "),
                ))
            })
            .when_some(s.cost, |d, cost| {
                d.child(kv("Cost (est.)", format!("${cost:.2}")))
            })
            .when(!s.subs.is_empty(), |d| {
                d.child(div().h(px(1.)).bg(theme::glass(0.08)))
                    .children(s.subs.iter().map(|(label, running)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(11.5))
                            .child(sub_dot(*running))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(c(ui::text2()))
                                    .child(label.clone()),
                            )
                    }))
            })
    }
}

fn format_tokens(v: Option<u64>) -> String {
    let Some(v) = v else {
        return "Not reported".into();
    };
    match v {
        1_000_000_000.. => format!("{:.1}B", v as f64 / 1e9),
        1_000_000.. => format!("{:.1}M", v as f64 / 1e6),
        1000.. => format!("{:.1}K", v as f64 / 1000.),
        _ => v.to_string(),
    }
}

/// Grouped block of the detail panel. A darker backing keeps text legible over the blurred wallpaper.
fn panel_card(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(7.))
        .pt(px(12.))
        .border_t_1()
        .border_color(ui::divider())
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(ui::muted()))
                .child(title),
        )
}

fn kv(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .gap_2()
        .justify_between()
        .text_size(px(12.))
        .child(
            div()
                .flex_shrink_0()
                .text_color(c(ui::text2()))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(c(ui::text()))
                .child(value),
        )
}

/// Label, "% left" and a thin bar of what remains.
fn meter_row(label: &'static str, remaining: f64, note: Option<String>) -> Div {
    let color = c(remaining_color(remaining));
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .gap_2()
                .items_baseline()
                .text_size(px(12.))
                .child(div().text_color(c(ui::text2())).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(c(ui::muted()))
                        .children(note),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(color)
                        .child(format!("{remaining:.0}% left")),
                ),
        )
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(theme::well())
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(gpui::relative((remaining / 100.).clamp(0., 1.) as f32))
                        .bg(color),
                ),
        )
}

fn list_card(title: &'static str, items: &[String], paths: bool) -> Div {
    panel_card(title).children(items.iter().map(|item| {
        let text = if paths {
            tree::tail_path(item, 33)
        } else {
            item.clone()
        };
        div()
            .truncate()
            .text_size(px(12.))
            .text_color(c(ui::text2()))
            .child(text)
    }))
}
