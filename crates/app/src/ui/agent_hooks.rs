use super::*;
use telarterm_hooks::install::{Agent, Status};

impl Telar {
    pub(super) fn render_agent_hook_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_hook_picker {
            return None;
        }
        let mut panel = div()
            .id("agent-hook-picker")
            .occlude()
            .flex()
            .flex_col()
            .w(px(436.))
            .max_w_full()
            .p_4()
            .gap_3()
            .rounded(px(12.))
            .bg(theme::raised_surface(ui::popover()))
            .border_1()
            .border_color(theme::glass(0.16))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Install Agent Hooks"),
                    )
                    .child(icon_button("close-agent-hooks", icons::X, 24.).on_click(
                        cx.listener(|this, _, window, cx| this.close_agent_hook_picker(window, cx)),
                    )),
            )
            .child(
                div()
                    .text_color(c(ui::muted()))
                    .child("Choose an agent to configure. Other agents are not changed."),
            );
        for (index, agent) in Agent::ALL.into_iter().enumerate() {
            let status = self.hooks_status.agents[index];
            let (label, action) = match status {
                Status::NotInstalled => ("Not Installed", "Install"),
                Status::Installed => ("Installed", ""),
                Status::UpdateAvailable => ("Update Available", "Update"),
            };
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .bg(theme::glass(0.05))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(agent.label())
                            .child(div().text_xs().text_color(c(ui::muted())).child(label)),
                    )
                    .when(status != Status::Installed, |row| {
                        row.child(
                            button(("install-agent", index), action)
                                .when(self.installing_hook, |button| button.opacity(0.5))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_agent_hook(agent, false, window, cx);
                                })),
                        )
                    }),
            );
        }
        panel = panel.child(match self.hooks_status.claude_usage {
            Some(Status::Installed) => div()
                .text_color(c(ui::muted()))
                .child("Claude usage metrics enabled.")
                .into_any_element(),
            Some(status) => button(
                "claude-usage",
                if status == Status::UpdateAvailable {
                    "Update Usage Metrics"
                } else {
                    "Enable Usage Metrics for Claude"
                },
            )
            .when(self.installing_hook, |button| button.opacity(0.5))
            .on_click(cx.listener(|this, _, window, cx| {
                this.confirm_agent_hook(Agent::Claude, true, window, cx)
            }))
            .into_any_element(),
            None => div()
                .text_color(c(ui::muted()))
                .child("Claude usage is unavailable. An existing status line is left unchanged.")
                .into_any_element(),
        });
        Some(
            div()
                .id("agent-hook-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.45))
                .on_click(
                    cx.listener(|this, _, window, cx| this.close_agent_hook_picker(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}
