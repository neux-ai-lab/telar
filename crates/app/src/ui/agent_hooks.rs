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
            .map(floating)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(card_title("Agent hooks"))
                    .child(icon_button("close-agent-hooks", icons::X, 24.).on_click(
                        cx.listener(|this, _, window, cx| this.close_agent_hook_picker(window, cx)),
                    )),
            )
            .child(card_text(
                "Choose an agent to configure. Other agents are not changed.",
            ));
        for (index, agent) in Agent::ALL.into_iter().enumerate() {
            let status = self.hooks_status.agents[index];
            let (label, action) = match status {
                Status::NotInstalled => ("Not installed", "Install"),
                Status::Installed => ("Installed", ""),
                Status::UpdateAvailable => ("Update available", "Update"),
            };
            panel = panel.child(
                block()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_2()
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
                    "Update usage metrics"
                } else {
                    "Enable usage metrics for Claude"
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
                .bg(theme::modal_scrim())
                .on_click(
                    cx.listener(|this, _, window, cx| this.close_agent_hook_picker(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}
