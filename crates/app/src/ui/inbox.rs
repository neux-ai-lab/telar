//! The "needs you" inbox: a toolbar button with a count, and its menu.
use super::*;
use crate::app::inbox::{self, InboxItem, InboxKind};
use gpui::{Corner, anchored, deferred, relative};

impl Telar {
    /// Opens the inbox menu (command palette).
    pub(super) fn open_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox.menu_open = true;
        cx.notify();
    }

    pub(super) fn close_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox.menu_open = false;
        cx.notify();
    }

    fn toggle_inbox(&mut self, cx: &mut Context<Self>) {
        let just_closed = self
            .inbox
            .menu_closed_at
            .is_some_and(|at| at.elapsed() < keep_awake::REOPEN_GUARD);
        self.inbox.menu_open = !self.inbox.menu_open && !just_closed;
        self.inbox.menu_closed_at = None;
        cx.notify();
    }

    /// Toolbar button with how many agents need the user, and its menu.
    pub(super) fn render_inbox_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.inbox.inbox.open_count();
        div()
            .relative()
            .flex_shrink_0()
            .child(
                Self::toolbar_toggle("toggle-inbox", icons::INBOX, self.inbox.menu_open)
                    .relative()
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-2.))
                                .right(px(-4.))
                                .child(count_badge(count)),
                        )
                    })
                    .tooltip(|_, cx| workspace_menu::menu_tooltip("Inbox", cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_inbox(cx))),
            )
            .when(self.inbox.menu_open, |d| {
                // Anchored to the button's bottom-right corner, opening leftwards.
                d.child(
                    div().absolute().top(relative(1.)).right_0().child(
                        deferred(
                            anchored()
                                .anchor(Corner::TopRight)
                                .offset(gpui::point(px(0.), px(10.)))
                                .snap_to_window_with_margin(px(8.))
                                .child(self.render_inbox(cx)),
                        )
                        .with_priority(1),
                    ),
                )
            })
    }

    fn render_inbox(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = inbox::now_ms();
        let open = self.inbox.inbox.open_items();
        let mut groups: Vec<(InboxKind, Vec<&InboxItem>)> = Vec::new();
        for item in open.iter().copied() {
            match groups.last_mut() {
                Some((kind, items)) if *kind == item.kind => items.push(item),
                _ => groups.push((item.kind, vec![item])),
            }
        }
        let mut index = 0usize;
        let body = groups.into_iter().map(|(kind, items)| {
            let cards: Vec<AnyElement> = items
                .into_iter()
                .map(|item| {
                    index += 1;
                    self.render_inbox_item(index, item, now, cx)
                        .into_any_element()
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    section(kind.heading())
                        .px_0()
                        .child(div().child(cards.len().to_string())),
                )
                .children(cards)
        });
        let body: Vec<Div> = body.collect();
        div()
            .id("inbox")
            .occlude()
            .w(px(340.))
            .max_h(px(520.))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .overflow_y_scroll()
            .rounded(px(12.))
            .border_1()
            .border_color(theme::glass(0.14))
            .bg(theme::overlay_surface())
            .text_size(px(13.))
            .text_color(c(ui::text()))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.inbox.menu_closed_at = Some(std::time::Instant::now());
                this.close_inbox(cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Needs you"),
                    )
                    .when(!open.is_empty(), |d| {
                        d.child(
                            button("inbox-handle-all", "Mark all handled")
                                .h(px(24.))
                                .text_xs()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.mark_inbox_all_handled(cx)),
                                ),
                        )
                    }),
            )
            .when(open.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No agent needs you right now. Questions, failures and finished turns show up here."),
                )
            })
            .children(body)
    }

    fn render_inbox_item(
        &self,
        index: usize,
        item: &InboxItem,
        now: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let live = self.inbox_target_live(item);
        let key = item.key();
        let agent_color = item
            .agent_id
            .as_deref()
            .map(|id| self.color_for_agent(id))
            .unwrap_or(ui::purple());
        let workspace = item
            .workspace
            .and_then(|id| self.workspaces.iter().find(|w| w.rec.id == id))
            .map(|w| w.rec.name.clone())
            .or_else(|| item.workspace_name.clone());
        let worktree = self
            .inbox_worktree(item.terminal)
            .or_else(|| item.worktree.clone());
        let location = [workspace, worktree]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ");
        let open_label = match item.kind {
            InboxKind::Waiting => "Answer",
            InboxKind::Error | InboxKind::Done => "Review",
        };
        let summary = div()
            .id(("inbox-open", index))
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
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(agent_color))
                            .child(item.agent.clone()),
                    )
                    .child(state_word(item.kind.state()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(inbox::ago(item.at, now)),
                    ),
            )
            .when(!location.is_empty(), |d| {
                d.child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child(location),
                )
            })
            .when_some(item.preview.clone(), |d, preview| {
                d.child(
                    div()
                        .line_clamp(2)
                        .text_size(px(12.))
                        .text_color(c(ui::text2()))
                        .child(preview),
                )
            })
            .when(live, |d| {
                let key = key.clone();
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_inbox(cx);
                        this.open_inbox_item(&key, window, cx)
                    }))
            });
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .when(live, |d| {
                let key = key.clone();
                d.child(
                    button(("inbox-go", index), open_label)
                        .h(px(24.))
                        .text_xs()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_inbox(cx);
                            this.open_inbox_item(&key, window, cx)
                        })),
                )
            })
            .when(!live, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(ui::muted()))
                        .child("Terminal not open"),
                )
            })
            .child(div().flex_1())
            .child(
                button(
                    ("inbox-handled", index),
                    if live { "Mark handled" } else { "Dismiss" },
                )
                .h(px(24.))
                .text_xs()
                .on_click(cx.listener(move |this, _, _, cx| this.mark_inbox_handled(&key, cx))),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(10.))
            .pb(px(4.))
            .border_t_1()
            .border_color(ui::divider())
            .when(!live, |d| d.opacity(0.6))
            .child(summary)
            .child(actions)
    }
}

fn count_badge(count: usize) -> Div {
    div()
        .min_w(px(16.))
        .h(px(16.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c(ui::orange()))
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(0x161820))
        .child(if count > 99 {
            "99+".to_string()
        } else {
            count.to_string()
        })
}
