//! Miniature of the Telar window for the tour's view step: the same pieces, in
//! the current theme, with bars for text. Drawn, not a picture, so it follows
//! the theme picked two steps earlier.
use super::*;

const HEIGHT: f32 = 148.;
const GAP: f32 = 4.;
/// Height of a line of pretend text, and of the row that holds it.
const BAR_H: f32 = 3.;
const ROW_H: f32 = 9.;

/// A run of pretend text.
fn bar(width: f32, color: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .w(px(width))
        .h(px(BAR_H))
        .rounded_full()
        .bg(color)
}

fn row() -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(3.))
        .h(px(ROW_H))
}

fn mini_piece() -> Div {
    div()
        .flex()
        .flex_col()
        .h_full()
        .p(px(6.))
        .rounded(px(5.))
        .overflow_hidden()
        .bg(theme::glass(0.07))
}

fn text() -> Hsla {
    c(ui::muted()).opacity(0.7)
}

/// A terminal of the sidebar, with its agent's state.
fn terminal_row(width: f32, state: u32) -> Div {
    row()
        .child(dot(c(state), 4.))
        .child(bar(width, c(ui::text2()).opacity(0.8)))
}

fn changed_file(width: f32, added: f32, removed: f32) -> Div {
    row()
        .pl(px(7.))
        .child(bar(width, text()))
        .child(div().flex_1())
        .child(bar(added, c(ui::green())))
        .child(bar(removed, c(ui::red())))
}

fn sidebar(files: bool) -> Div {
    let changes = |rows: [(f32, f32, f32); 2]| {
        rows.into_iter()
            .filter(move |_| files)
            .map(|(width, added, removed)| changed_file(width, added, removed))
    };
    mini_piece()
        .w(px(58.))
        .flex_shrink_0()
        .child(terminal_row(26., ui::purple()))
        .children(changes([(17., 6., 3.), (13., 4., 2.)]))
        .child(terminal_row(20., ui::green()))
        .children(changes([(19., 3., 5.), (11., 7., 2.)]))
        .child(terminal_row(29., ui::faint()))
}

/// Prompts with their output, as an agent leaves them.
fn terminal() -> Div {
    let prompt = |width: f32| {
        row()
            .child(bar(4., c(ui::green())))
            .child(bar(width, c(ui::text())))
    };
    let output = |width: f32| row().child(bar(width, text()));
    mini_piece()
        .flex_1()
        .min_w_0()
        .child(prompt(22.))
        .child(output(40.))
        .child(output(31.))
        .child(output(36.))
        .child(prompt(16.))
        .child(output(28.))
        .child(output(42.))
}

/// Lines of code in the colours of the file viewer.
fn viewer() -> Div {
    let line = |indent: f32, runs: &[(f32, u32)]| {
        row()
            .child(bar(3., c(ui::faint()).opacity(0.7)))
            .pr(px(2.))
            .child(div().w(px(indent)))
            .children(runs.iter().map(|(width, color)| bar(*width, c(*color))))
    };
    mini_piece()
        .flex_1()
        .min_w_0()
        .child(line(0., &[(9., ui::purple()), (15., ui::orange())]))
        .child(line(0., &[(7., ui::purple()), (13., ui::blue())]))
        .child(line(5., &[(6., ui::purple()), (18., ui::text2())]))
        .child(line(5., &[(12., ui::blue()), (11., ui::green())]))
        .child(line(10., &[(17., ui::text2())]))
        .child(line(5., &[(22., ui::faint())]))
        .child(line(5., &[(8., ui::purple()), (9., ui::red())]))
        .child(line(0., &[(3., ui::muted())]))
}

/// The right panel on its Files tab.
fn file_tree() -> Div {
    let entry = |depth: f32, icon: Svg, width: f32| {
        row()
            .h(px(11.))
            .pl(px(depth * 6.))
            .child(icon.size(px(8.)))
            .child(bar(width, text()))
    };
    mini_piece()
        .w(px(54.))
        .flex_shrink_0()
        .child(entry(0., file_icons::folder_icon(true, false), 18.))
        .child(entry(1., file_icons::file_icon("main.rs", false), 16.))
        .child(entry(1., file_icons::file_icon("app.rs", false), 20.))
        .child(entry(0., file_icons::folder_icon(false, false), 14.))
        .child(entry(0., file_icons::file_icon("Cargo.toml", false), 22.))
        .child(entry(0., file_icons::file_icon("README.md", false), 19.))
}

/// The right panel on its Agent tab: who is working, and what is left.
fn agent_panel() -> Div {
    let meter = |used: f32, color: u32| {
        row().child(
            div()
                .w_full()
                .h(px(BAR_H))
                .rounded_full()
                .bg(theme::glass(0.12))
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(used))
                        .rounded_full()
                        .bg(c(color)),
                ),
        )
    };
    mini_piece()
        .w(px(54.))
        .flex_shrink_0()
        .child(terminal_row(24., ui::purple()))
        .child(row().child(bar(32., text())))
        .child(meter(0.7, ui::green()))
        .child(row().child(bar(22., text())))
        .child(meter(0.35, ui::orange()))
}

/// The composer under the terminals.
fn composer() -> Div {
    mini_piece()
        .h(px(18.))
        .flex_shrink_0()
        .justify_center()
        .child(bar(34., c(ui::faint())))
}

/// The window as it looks with everything on, or in focus mode.
pub(super) fn view_preview(focus: bool) -> Div {
    let top = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(3.))
        .h(px(8.))
        .px(px(2.))
        .children([0xff5f57, 0xfebc2e, 0x28c840].map(|color| dot(c(color), 4.)))
        .child(div().w(px(4.)))
        .child(bar(20., c(ui::text2()).opacity(0.7)))
        .child(bar(16., text()));
    let middle = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(GAP))
                .child(terminal())
                .when(!focus, |d| d.child(viewer())),
        )
        .child(composer());
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(GAP))
        .w_full()
        .h(px(HEIGHT))
        .p(px(5.))
        .rounded(px(8.))
        .overflow_hidden()
        .bg(theme::well())
        .child(top)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(GAP))
                .child(sidebar(!focus))
                .child(middle)
                .child(if focus { agent_panel() } else { file_tree() }),
        )
}
