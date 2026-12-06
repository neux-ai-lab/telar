//! In-app agent notices, stacked in the bottom-right corner.
use super::*;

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
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .left(px(12.))
                    .bottom(px(40.))
                    .w(px(300.))
                    .occlude()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::glass(0.18))
                    .bg(c(ui::glass()))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(ui::text2()))
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("install-agent-hook")
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .bg(c(ui::red()))
                                    .child(action)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.confirm_agent_hook(agent, false, w, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("dismiss-agent-hook")
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .bg(theme::glass(0.10))
                                    .child("Dismiss")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dismissed_hook_nudges.insert((terminal, agent));
                                        this.pending_hook_nudge = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .with_priority(1),
        )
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
            "A newer build ({} · {}) is available on the nightly channel.",
            latest.version,
            latest.short_sha()
        );
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .left(px(12.))
                    .bottom(px(40.))
                    .w(px(300.))
                    .occlude()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::glass(0.18))
                    .bg(c(ui::glass()))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Telar update available"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(ui::text2()))
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("download-update")
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .bg(c(ui::blue()))
                                    .text_color(c(ui::glass()))
                                    .child("Download")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.open_url(&url);
                                        // Not offered again this session; after a relaunch it
                                        // returns unless that build is now installed.
                                        this.update_opened = Some(opened.clone());
                                        this.update_available = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("skip-update")
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .bg(theme::glass(0.10))
                                    .child("Later")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Err(err) =
                                            this.store.set(crate::update::DISMISSED_KEY, &sha)
                                        {
                                            this.banner = Some((
                                                true,
                                                format!("Could not save update preference: {err}"),
                                            ));
                                        }
                                        this.update_available = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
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
                    .right(px(16.))
                    .bottom(px(40.))
                    .w(px(300.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(self.toasts.iter().map(|toast| {
                        let (id, terminal) = (toast.id, toast.terminal);
                        let tone = c(state_color(toast.state));
                        div()
                            .id(("toast", id))
                            .occlude()
                            .flex()
                            .gap(px(9.))
                            .p(px(10.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(theme::glass(0.14))
                            // Opaque, like the other popovers: readable over any wallpaper.
                            .bg(c(ui::glass()))
                            .shadow_lg()
                            .cursor_pointer()
                            .child(div().pt(px(4.)).child(glow_dot(tone, 7.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(ui::text()))
                                            .child(toast.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_clamp(2)
                                            .text_color(c(ui::text2()))
                                            .child(toast.body.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("toast-close", id))
                                    .flex_shrink_0()
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .text_size(px(12.))
                                    .text_color(c(ui::muted()))
                                    .hover(|s| s.bg(theme::glass(0.10)))
                                    .child("✕")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toasts.retain(|t| t.id != id);
                                        cx.notify();
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toasts.retain(|t| t.id != id);
                                this.show_terminal(terminal, window, cx);
                            }))
                    })),
            )
            .with_priority(2),
        )
    }
}
