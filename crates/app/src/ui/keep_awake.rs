//! Keep-screen-awake toolbar control: the toggle, its options menu, turning
//! off by itself when agents stop working, and the waiting-for-input sound.
use super::*;
use crate::keep_awake::KeepAwake;
use gpui::{Corner, anchored, deferred, relative};

/// A click that closed the menu from outside is this recent when it reaches
/// the chevron, which must then not reopen it.
const REOPEN_GUARD: std::time::Duration = std::time::Duration::from_millis(300);

impl Telar {
    pub(super) fn toggle_keep_awake(&mut self, cx: &mut Context<Self>) {
        self.set_keep_awake(!self.awake.is_on(), cx);
    }

    fn set_keep_awake(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.awake.is_on() {
            return;
        }
        let held = if on {
            match KeepAwake::start() {
                Ok(held) => Some(held),
                Err(err) => {
                    self.banner = Some((true, format!("Could not keep the screen awake: {err}")));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        // The new state applies even if saving fails; it just won't survive a relaunch.
        self.save_awake_pref("keep_awake", on);
        self.awake.set_held(held);
        cx.notify();
    }

    fn save_awake_pref(&mut self, key: &str, on: bool) {
        if let Err(err) = self.store.set(key, if on { "true" } else { "false" }) {
            self.banner = Some((true, format!("Could not save keep-awake preference: {err}")));
        }
    }

    fn toggle_awake_auto_off(&mut self, cx: &mut Context<Self>) {
        let on = !self.awake.auto_off;
        self.save_awake_pref("keep_awake_auto_off", on);
        self.awake.set_auto_off(on);
        cx.notify();
    }

    fn toggle_waiting_sound(&mut self, cx: &mut Context<Self>) {
        let on = !self.awake.waiting_sound;
        self.save_awake_pref("waiting_sound", on);
        self.awake.waiting_sound = on;
        if on {
            // A sample, so the user knows what to listen for.
            crate::notify::play_alert_sound();
        }
        cx.notify();
    }

    /// After agent states change (hooks or a scan): turns keep-awake off once
    /// no agent is working, when the user asked for that.
    pub(crate) fn check_keep_awake(&mut self, cx: &mut Context<Self>) {
        let any_running = self
            .terms
            .values()
            .any(|e| e.tracker.agent_id.is_some() && e.tracker.state == AgentState::Running);
        if self.awake.observe(any_running) {
            self.set_keep_awake(false, cx);
            self.banner = Some((false, "Screen can sleep again: no agent is working".into()));
            cx.notify();
        }
    }

    /// An agent started waiting for input: plays the sound if the user turned
    /// it on, unless they are looking at that terminal.
    pub(crate) fn waiting_sound(&mut self, id: i64, window: &Window, cx: &gpui::App) {
        if window.is_window_active() && self.focused_terminal(window, cx) == Some(id) {
            return;
        }
        if self.awake.admit_sound(id, std::time::Instant::now()) {
            crate::notify::play_alert_sound();
        }
    }

    fn toggle_awake_menu(&mut self, cx: &mut Context<Self>) {
        let just_closed = self
            .awake
            .menu_closed_at
            .is_some_and(|at| at.elapsed() < REOPEN_GUARD);
        self.awake.menu_open = !self.awake.menu_open && !just_closed;
        self.awake.menu_closed_at = None;
        cx.notify();
    }

    /// Coffee toggle plus a chevron with its options. Lit in amber while on,
    /// so it is obvious the Mac will not sleep.
    pub(super) fn render_keep_awake(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.awake.is_on();
        let amber = c(ui::orange());
        let part = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(if on {
                        amber.opacity(0.12)
                    } else {
                        theme::glass(0.08)
                    })
                })
        };
        div()
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(30.))
            .rounded(px(8.))
            .border_1()
            .map(|d| {
                if on {
                    d.border_color(amber.opacity(0.45)).bg(amber.opacity(0.18))
                } else {
                    d.border_color(gpui::transparent_black())
                }
            })
            .child(
                part("toggle-keep-awake")
                    .w(px(30.))
                    .rounded_l(px(7.))
                    .child(icon(
                        icons::COFFEE,
                        17.,
                        if on { amber } else { c(ui::text2()) },
                    ))
                    .tooltip(move |_, cx| {
                        workspace_menu::menu_tooltip(
                            if on {
                                "Keeping screen awake · click to allow sleep"
                            } else {
                                "Keep screen awake"
                            },
                            cx,
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_keep_awake(cx))),
            )
            .child(
                part("keep-awake-options")
                    .w(px(16.))
                    .rounded_r(px(7.))
                    .child(icon(
                        icons::CHEVRON_DOWN,
                        11.,
                        if on { amber } else { c(ui::muted()) },
                    ))
                    .tooltip(|_, cx| workspace_menu::menu_tooltip("Keep-awake options", cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_awake_menu(cx))),
            )
            .when(self.awake.menu_open, |d| {
                d.child(self.render_awake_menu(cx))
            })
    }

    fn render_awake_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, label: &'static str, hint: &'static str, checked: bool| {
            div()
                .id(id)
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(9.))
                .py(px(6.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(c(ui::blue()).opacity(0.16)))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(12.))
                        .text_color(c(ui::orange()))
                        .child(if checked { "✓" } else { "" }),
                )
                .child(
                    div().flex().flex_col().gap(px(2.)).child(label).child(
                        div()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(hint),
                    ),
                )
        };
        // Anchored to the control's bottom-right corner, opening leftwards.
        div().absolute().top(relative(1.)).right_0().child(
            deferred(
                anchored()
                    .anchor(Corner::TopRight)
                    .offset(gpui::point(px(0.), px(6.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("keep-awake-menu")
                            .occlude()
                            .w(px(290.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .p(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::glass(0.14))
                            .bg(theme::overlay_surface())
                            .shadow_lg()
                            .text_size(px(12.5))
                            .text_color(c(ui::text()))
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.awake.menu_open = false;
                                this.awake.menu_closed_at = Some(std::time::Instant::now());
                                cx.notify();
                            }))
                            .child(
                                item(
                                    "keep-awake-auto-off",
                                    "Turn off when agents stop working",
                                    "Once every agent has finished or is waiting for input",
                                    self.awake.auto_off,
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_awake_auto_off(cx)),
                                ),
                            )
                            .child(
                                item(
                                    "waiting-sound",
                                    "Play a sound when an agent needs input",
                                    "Works whether or not the screen is kept awake",
                                    self.awake.waiting_sound,
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_waiting_sound(cx)),
                                ),
                            ),
                    ),
            )
            .with_priority(2),
        )
    }
}
