//! Right panel: switch between the agent inspector and the needs-you inbox.
use super::*;
use crate::app::inbox::{self, InboxItem, InboxKind};

const PANEL_W: f32 = 280.;

impl Telar {
    /// Right panel content: the inbox when chosen, else the agent inspector
    /// (hidden, as before, when the workspace runs no agent).
    pub(super) fn render_right_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.inbox.open {
            Some(self.render_inbox(cx).into_any_element())
        } else {
            self.render_inspector(cx).map(IntoElement::into_any_element)
        }
    }

    /// "Agent | Inbox" switch at the top of the right panel.
    pub(super) fn render_panel_tabs(&self, cx: &mut Context<Self>) -> Div {
        let count = self.inbox.inbox.open_count();
        let tab = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(24.))
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .text_color(c(if on { ui::text() } else { ui::muted() }))
                .when(on, |d| d.bg(theme::glass(0.12)))
                .when(!on, |d| d.hover(|s| s.bg(theme::glass(0.06))))
                .child(label)
        };
        div()
            .flex()
            .flex_shrink_0()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(8.))
            .bg(theme::glass(0.05))
            .child(
                tab("panel-tab-agent", "Agent", !self.inbox.open)
                    .on_click(cx.listener(|this, _, _, cx| this.show_inbox(false, cx))),
            )
            .child(
                tab("panel-tab-inbox", "Inbox", self.inbox.open)
                    .when(count > 0, |d| d.child(count_badge(count)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_inbox(true, cx))),
            )
    }

    /// Opens the right panel on the inbox (command palette, toolbar badge).
    pub(super) fn open_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dashboard covers the right panel, so leave it first.
        self.close_dashboard(window, cx);
        self.show_inbox(true, cx);
        self.set_inspector(true, cx);
    }

    /// Count of open inbox items over the agent panel toggle; opens the inbox.
    pub(super) fn render_inbox_badge(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let count = self.inbox.inbox.open_count();
        (count > 0).then(|| {
            div()
                .id("inbox-badge")
                .absolute()
                .top(px(-2.))
                .right(px(-4.))
                .cursor_pointer()
                .child(count_badge(count))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_inbox(window, cx);
                }))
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
            .w(px(PANEL_W))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .overflow_y_scroll()
            .bg(theme::panel_surface())
            .border_l_1()
            .border_color(ui::divider())
            .child(self.render_panel_tabs(cx))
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
        let location = [workspace, worktree.map(|w| format!("⎇ {w}"))]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let state = c(state_color(item.kind.state()));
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
                    .child(glow_dot(c(agent_color), 7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ui::text()))
                            .child(item.agent.clone()),
                    )
                    .child(dot(state, 6.))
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
                d.cursor_pointer().on_click(
                    cx.listener(move |this, _, window, cx| this.open_inbox_item(&key, window, cx)),
                )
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
            .p(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(state.opacity(0.22))
            .bg(theme::glass(0.03))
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
        .text_color(c(0xffffff))
        .child(if count > 99 {
            "99+".to_string()
        } else {
            count.to_string()
        })
}
