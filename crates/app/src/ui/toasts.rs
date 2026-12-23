//! Notices in the window's corners: agent events on the right, offers on the left.
use super::*;
use crate::app::background::Toast;

/// An offer in the bottom-left corner: what it is, why, and its two answers.
fn nudge(title: String, body: String, dismiss: Stateful<Div>, accept: Stateful<Div>) -> Div {
    div()
        .absolute()
        .left(px(NOTICE_INSET))
        .bottom(px(NOTICE_BOTTOM))
        .w(px(320.))
        .occlude()
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .map(floating)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(card_title(title).text_size(px(13.)))
                .child(card_text(body)),
        )
        .child(card_actions().child(dismiss).child(accept))
}

impl Telar {
    pub(super) fn render_hook_nudge(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (terminal, agent) = self.pending_hook_nudge?;
        let update = self.hook_update_available(agent, false);
        let (title, body, action) = if update {
            (
                format!("Update {} hooks", agent.label()),
                "Telar has a newer version of these hooks. Update them to keep agent session integration working.",
                "Update hooks",
            )
        } else {
            (
                format!("Connect {} to Telar", agent.label()),
                "Hooks are not installed. Install them to enable agent session integration.",
                "Install hooks",
            )
        };
        let dismiss =
            button("dismiss-agent-hook", "Dismiss").on_click(cx.listener(move |this, _, _, cx| {
                this.dismissed_hook_nudges.insert((terminal, agent));
                this.pending_hook_nudge = None;
                cx.notify();
            }));
        let accept = button_primary("install-agent-hook", action).on_click(
            cx.listener(move |this, _, w, cx| this.confirm_agent_hook(agent, false, w, cx)),
        );
        Some(gpui::deferred(nudge(title, body.into(), dismiss, accept)).with_priority(1))
    }

    /// Suggests the newer nightly build; the hook nudge goes first in the same spot.
    pub(super) fn render_update_nudge(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.pending_hook_nudge.is_some() {
            return None;
        }
        let latest = self.update_available.as_ref()?;
        let (sha, url) = (latest.sha.clone(), latest.url.clone());
        let opened = sha.clone();
        let body = format!(
            "Version {} ({}) is available on the nightly channel.",
            latest.version,
            latest.short_sha()
        );
        let later = button("skip-update", "Later").on_click(cx.listener(move |this, _, _, cx| {
            if let Err(err) = this.store.set(crate::update::DISMISSED_KEY, &sha) {
                this.banner = Some((true, format!("Could not save update preference: {err}")));
            }
            this.update_available = None;
            cx.notify();
        }));
        let download = button_primary("download-update", "Download").on_click(cx.listener(
            move |this, _, _, cx| {
                cx.open_url(&url);
                // Not offered again this session; after a relaunch it
                // returns unless that build is now installed.
                this.update_opened = Some(opened.clone());
                this.update_available = None;
                cx.notify();
            },
        ));
        Some(
            gpui::deferred(nudge(
                "Telar update available".into(),
                body,
                later,
                download,
            ))
            .with_priority(1),
        )
    }

    pub(super) fn render_toasts(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.toasts.is_empty() {
            return None;
        }
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .right(px(NOTICE_INSET))
                    .bottom(px(NOTICE_BOTTOM))
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(theme::GAP))
                    .children(self.toasts.iter().map(|toast| self.render_toast(toast, cx))),
            )
            .with_priority(2),
        )
    }

    /// The whole notice goes to its terminal; only the × does not.
    fn render_toast(&self, toast: &Toast, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, terminal) = (toast.id, toast.terminal);
        div()
            .id(("toast", id))
            .occlude()
            .flex()
            .flex_col()
            .gap_1()
            .pl_4()
            .pr_3()
            .py_3()
            .map(floating)
            .cursor_pointer()
            .hover(|s| s.bg(theme::overlay_surface().blend(theme::glass(0.05))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        card_title(toast.title.clone())
                            .flex_1()
                            .truncate()
                            .text_size(px(13.)),
                    )
                    .child(state_word(toast.state))
                    .child(
                        icon_button(("toast-close", id), icons::X, 20.).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toasts.retain(|t| t.id != id);
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(card_text(toast.body.clone()).pr_1().line_clamp(2))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toasts.retain(|t| t.id != id);
                this.show_terminal(terminal, window, cx);
            }))
    }
}
