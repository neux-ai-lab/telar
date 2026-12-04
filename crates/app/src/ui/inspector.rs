//! Agents section (left) and agent detail panel (right).
use super::*;

fn sub_dot(running: bool) -> Div {
    dot(c(if running { ui::purple() } else { ui::green() }), 6.)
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
            .gap(px(6.))
            .child(
                section("Agents").child(
                    button("install-hooks", "Install Hooks")
                        .h(px(24.))
                        .text_xs()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.install_hooks(window, cx)),
                        ),
                ),
            )
            .when(agents.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No active agents"),
                )
            })
            .children(agents.into_iter().map(|(id, entry)| {
                let on = selected == Some(id);
                let tracker = &entry.tracker;
                let color = c(self.agent_color(entry));
                let (_, branch) = self.terminal_context(id);
                let cwd = tracker
                    .reported_cwd
                    .as_ref()
                    .or(entry.agent_cwd.as_ref())
                    .unwrap_or(&entry.cwd);
                let full_path = cwd.display().to_string();
                let short_path = tree::tail_path(&full_path, 31);
                let activity = tracker.activity.unwrap_or_else(|| match tracker.state {
                    AgentState::Waiting => "Waiting for input or approval",
                    state => state.label(),
                });
                let context = tracker.usage.context.map_or_else(
                    || "Context: Not Reported".to_owned(),
                    |remaining| format!("Context: {remaining:.0}% left"),
                );
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let usage = [
                    ("5h", tracker.usage.five_hour),
                    ("7d", tracker.usage.seven_day),
                ]
                .into_iter()
                .filter_map(|(window, quota)| {
                    let quota = quota.filter(|q| q.resets_at.is_none_or(|reset| now < reset))?;
                    Some(format!("{window} {:.0}% left", quota.remaining))
                })
                .collect::<Vec<_>>();
                let usage = if usage.is_empty() {
                    "Usage: Not Reported".to_owned()
                } else {
                    format!("Usage: {}", usage.join(" · "))
                };
                let subs = tracker.visible_subagents().count();
                let purple = c(ui::purple());
                let counts = self.agent_token_totals(entry);
                let observed = [("24 h", counts.day), ("7d", counts.week)]
                    .into_iter()
                    .filter_map(|(period, total)| {
                        total.map(|n| format!("{period}: {}", format_tokens(Some(n))))
                    })
                    .collect::<Vec<_>>();
                let observed =
                    (!observed.is_empty()).then(|| format!("Tokens · {}", observed.join(" · ")));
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
                                        .text_color(c(ui::muted()))
                                        .child(format!("pid {pid}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(("agent-cwd", id as u64))
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(short_path)
                            .tooltip(move |_, cx| path_tooltip(full_path.clone(), cx)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(c(ui::text2()))
                            .child(activity),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(context)
                            .child(usage)
                            .children(observed),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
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
                                    .text_color(c(ui::text2()))
                                    .child(sub.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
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

    fn render_agent_metrics(&self, term: &TermEntry) -> impl IntoElement {
        use telarterm_workspace::usage::UsageLedger;
        let tracker = &term.tracker;
        let usage = &tracker.usage;
        let totals = self.agent_token_totals(term);
        let now = u64::try_from(UsageLedger::now()).unwrap_or(0);
        let session_tokens = usage.session_tokens.or_else(|| {
            let (session, tokens) = term.observed_session_tokens.as_ref()?;
            (tracker.session_id() == Some(session.as_str())).then_some(*tokens)
        });
        let quotas = [
            ("5-hour quota", usage.five_hour),
            ("Daily quota", usage.one_day),
            ("Weekly quota", usage.seven_day),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                metric_card("Usage")
                    .children(
                        usage
                            .model
                            .as_ref()
                            .map(|model| metric_row("Model", model.clone())),
                    )
                    .child(metric_row(
                        if usage.session_tokens.is_some() {
                            "Session tokens"
                        } else {
                            "Observed session"
                        },
                        format_tokens(session_tokens),
                    ))
                    .child(metric_row("Observed · 24 h", format_tokens(totals.day)))
                    .child(metric_row("Observed · 7 days", format_tokens(totals.week)))
                    .children(
                        usage
                            .cost_usd
                            .map(|cost| metric_row("Session cost (est.)", format!("${cost:.3}"))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(ui::muted()))
                            .child("Observed totals are local to Telar, per provider."),
                    ),
            )
            .child(
                metric_card("Context")
                    .child(metric_row(
                        "Window remaining",
                        usage
                            .context
                            .map_or_else(|| "Not reported".into(), |v| format!("{v:.0}%")),
                    ))
                    .children(
                        usage
                            .context_tokens
                            .map(|tokens| metric_row("Last input", format_tokens(Some(tokens)))),
                    )
                    .children(
                        usage
                            .output_tokens
                            .map(|tokens| metric_row("Last output", format_tokens(Some(tokens)))),
                    )
                    .children(
                        usage
                            .cached_input_tokens
                            .map(|tokens| metric_row("Cached input", format_tokens(Some(tokens)))),
                    )
                    .children(
                        usage
                            .context_capacity
                            .map(|tokens| metric_row("Model limit", format_tokens(Some(tokens)))),
                    )
                    .when_some(usage.context, |d, remaining| {
                        d.child(
                            div()
                                .h(px(4.))
                                .w_full()
                                .rounded_full()
                                .bg(theme::glass(0.12))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(gpui::relative(((100. - remaining) / 100.) as f32))
                                        .bg(c(ui::blue())),
                                ),
                        )
                    }),
            )
            .child(
                metric_card("Provider limits").children(quotas.into_iter().map(
                    |(window, quota)| {
                        metric_row(
                            window,
                            quota
                                .filter(|q| q.resets_at.is_none_or(|reset| reset > now))
                                .map_or_else(
                                    || "Not reported".into(),
                                    |q| {
                                        let remaining = format!("{:.0}% left", q.remaining);
                                        q.resets_at.map_or_else(
                                            || remaining.clone(),
                                            |at| {
                                                format!(
                                                    "{remaining} · {}",
                                                    elapsed(at.saturating_sub(now))
                                                )
                                            },
                                        )
                                    },
                                ),
                        )
                    },
                )),
            )
            .child(metrics_list(
                "Skills invoked",
                &tracker.observed_skills,
                false,
            ))
            .child(metrics_list("Rules loaded", &tracker.loaded_rules, true))
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.active_ws();
        let agent = ws
            .and_then(|ws| self.inspected_agent(ws))
            .and_then(|id| self.terms.get(&id).map(|e| (id, e)));
        let has_target = ws.and_then(|ws| ws.active_terminal()).is_some() || agent.is_some();
        let body = match agent {
            None => div()
                .text_color(c(ui::muted()))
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
                                div().text_color(c(ui::text2())).child(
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
                                    .text_color(c(ui::muted()))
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
                                    .text_color(c(ui::muted()))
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
                    .child(self.render_agent_metrics(entry))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(section("Sub-agents").px_0())
                            .when(tracker.omitted_subagents > 0, |d| {
                                d.child(div().text_size(px(11.)).text_color(c(ui::orange())).child(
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
                                                .text_color(c(ui::muted()))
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
                                            .text_color(c(ui::muted()))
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
                                        .text_color(c(ui::muted()))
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
                                    .text_color(c(ui::text2()))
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
            .bg(theme::panel_surface())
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
                            .text_color(c(ui::text()))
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
                            .text_color(c(ui::muted()))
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

struct AgentPathTooltip(String);

impl Render for AgentPathTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::raised_surface(ui::popover()))
            .font_family(theme::mono())
            .child(self.0.clone())
    }
}

fn path_tooltip(path: String, cx: &mut gpui::App) -> gpui::AnyView {
    cx.new(|_| AgentPathTooltip(path)).into()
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

fn metric_card(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(px(7.))
        .border_1()
        .border_color(theme::glass(0.10))
        .bg(theme::glass(0.035))
        .child(
            div()
                .text_xs()
                .text_color(c(ui::muted()))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn metric_row(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .gap_2()
        .justify_between()
        .text_xs()
        .child(
            div()
                .flex_shrink_0()
                .text_color(c(ui::muted()))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(theme::mono())
                .child(value),
        )
}

fn metrics_list(title: &'static str, items: &[String], paths: bool) -> Div {
    metric_card(title)
        .when(items.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(c(ui::muted()))
                    .child("Not reported"),
            )
        })
        .children(items.iter().map(|item| {
            let text = if paths {
                tree::tail_path(item, 33)
            } else {
                item.clone()
            };
            div().text_xs().truncate().child(text)
        }))
}
