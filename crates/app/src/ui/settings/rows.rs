//! The pieces every settings page is made of: titled groups of rows, each with
//! a name, what it does, and one control on the right.
use super::*;

const ROW_RADIUS: f32 = 10.;

/// Transparent until focused, so focusing a control never moves the layout.
fn focus_ring<E: InteractiveElement + Styled>(element: E) -> E {
    element
        .border_1()
        .border_color(c(ui::blue()).opacity(0.0))
        .focus(|s| s.border_color(c(ui::blue())))
}

pub(super) fn settings_button(id: impl Into<ElementId>, label: &str) -> Stateful<Div> {
    focus_ring(button(id, label).flex_shrink_0().tab_index(0))
}

pub(super) fn settings_tab(id: &'static str, on: bool) -> Stateful<Div> {
    focus_ring(segment(id, id, on).tab_index(0))
}

/// Name of a group, and what it is for when its rows do not say it.
pub(super) fn group_title(title: &'static str, detail: Option<&'static str>) -> Div {
    div()
        .flex_shrink_0()
        .px_3()
        .pt_4()
        .pb(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(ui::text2()))
                .child(title),
        )
        .children(detail.map(row_detail))
}

fn row_detail(detail: impl Into<SharedString>) -> Div {
    div()
        .truncate()
        .text_size(px(11.5))
        .text_color(c(ui::muted()))
        .child(detail.into())
}

/// A row that only holds its controls. See `row_action` and `row_switch`.
pub(super) fn row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .min_h(px(48.))
        .px_3()
        .py(px(6.))
        .bg(theme::glass(0.05))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(label.into()))
                .children(detail.map(row_detail)),
        )
}

/// A row that is itself the button.
fn clickable(row: Stateful<Div>) -> Stateful<Div> {
    focus_ring(row.tab_index(0))
        .cursor_pointer()
        .hover(|s| s.bg(theme::glass(0.09)))
}

/// Opens something else to choose from; `value` is what is chosen now.
pub(super) fn row_action(
    id: &'static str,
    label: &'static str,
    detail: Option<&'static str>,
    value: Option<String>,
) -> Stateful<Div> {
    clickable(row(id, label, detail.map(Into::into)))
        .children(value.map(|value| {
            div()
                .max_w(px(300.))
                .truncate()
                .text_color(c(ui::text2()))
                .child(value)
        }))
        .child(icon(icons::CHEVRON_RIGHT, 14., c(ui::muted())))
}

/// Turns on or off from anywhere on the row.
pub(super) fn row_switch(
    id: &'static str,
    label: &'static str,
    detail: &'static str,
    on: bool,
) -> Stateful<Div> {
    clickable(row(id, label, Some(detail.into()))).child(switch(on))
}

/// A switch something else overrides: it keeps its value and says why it is off-limits.
pub(super) fn row_switch_disabled(
    id: &'static str,
    label: &'static str,
    why: &'static str,
    on: bool,
) -> Stateful<Div> {
    row(id, label, Some(why.into()))
        .child(switch(on))
        .opacity(0.5)
}

fn switch(on: bool) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .w(px(34.))
        .h(px(20.))
        .p(px(3.))
        .rounded_full()
        .bg(if on {
            c(ui::blue())
        } else {
            theme::glass(0.16)
        })
        .when(on, |d| d.justify_end())
        .child(dot(
            if on {
                theme::overlay_surface()
            } else {
                c(ui::text2())
            },
            14.,
        ))
}

/// Joins rows into one rounded card. They stay separate elements, so a page can
/// scroll to any of them.
pub(super) fn card(rows: Vec<Stateful<Div>>) -> impl Iterator<Item = Stateful<Div>> {
    let last = rows.len().saturating_sub(1);
    rows.into_iter().enumerate().map(move |(index, row)| {
        row.when(index == 0, |d| d.rounded_t(px(ROW_RADIUS)))
            .when(index > 0, |d| d.mt(px(1.)))
            .when(index == last, |d| d.rounded_b(px(ROW_RADIUS)))
    })
}
