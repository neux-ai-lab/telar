//! Files panel: the working copy's changed paths, then its tree.
//! Presentation only; the rows, the listings and the Git scans live in
//! `app::files`. The list is virtualized, so an open panel costs the same in a
//! huge checkout as in a small one.
use std::path::PathBuf;

use gpui::uniform_list;

use crate::app::files::FileRow;

/// Height of every row, as `uniform_list` requires one height for all of them.
const ROW_H: f32 = 26.;
/// Indentation per tree level.
const INDENT: f32 = 14.;

use super::*;

/// Color of Git's status letter: what the row's change means.
fn letter_color(letter: char) -> u32 {
    match letter {
        'A' => ui::green(),
        'D' | 'U' => ui::red(),
        '?' => ui::faint(),
        _ => ui::orange(),
    }
}

fn status_letter(letter: char) -> Div {
    div()
        .flex_shrink_0()
        .w(px(9.))
        .font_family(theme::mono())
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(letter_color(letter)))
        .child(letter.to_string())
}

/// Triangle of a folder, matching the tree's own disclosure marks.
fn disclosure(open: Option<bool>) -> Div {
    div()
        .flex_shrink_0()
        .w(px(10.))
        .text_size(px(10.))
        .text_color(c(ui::faint()))
        .when_some(open, |d, open| d.child(if open { "▾" } else { "▸" }))
}

impl Telar {
    /// "Terminals | Files" switch at the top of the sidebar.
    pub(super) fn render_sidebar_tabs(&self, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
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
            .mx_2()
            .rounded(px(8.))
            .bg(theme::glass(0.05))
            .child(
                tab("sidebar-tab-terminals", "Terminals", !self.files.open)
                    .on_click(cx.listener(|this, _, _, cx| this.show_files(false, cx))),
            )
            .child(
                tab("sidebar-tab-files", "Files", self.files.open)
                    .on_click(cx.listener(|this, _, _, cx| this.show_files(true, cx))),
            )
    }

    /// The panel itself: one virtualized list of rows built by `app::files`.
    pub(super) fn render_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.files.rows.clone();
        uniform_list(
            "files-rows",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| Some(this.file_panel_row(rows.get(i)?, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.files.scroll.clone())
        .flex_1()
        .min_h_0()
    }

    fn file_panel_row(&self, row: &FileRow, cx: &mut Context<Self>) -> AnyElement {
        let line = || div().flex().items_center().h(px(ROW_H)).w_full();
        match row {
            FileRow::Section { title, badge } => section(title)
                .h(px(ROW_H))
                .items_end()
                .pb(px(5.))
                .when_some(badge.clone(), |d, badge| d.child(kbd(badge)))
                .into_any_element(),
            FileRow::Folder(folder) => line()
                .pl(px(8.))
                .pr_2()
                .truncate()
                .font_family(theme::mono())
                .text_size(px(11.5))
                .text_color(c(ui::muted()))
                .child(folder.clone())
                .into_any_element(),
            FileRow::Note { text, warn } => line()
                .px_2()
                .text_size(px(11.5))
                .text_color(c(if *warn { ui::orange() } else { ui::muted() }))
                .child(text.clone())
                .into_any_element(),
            FileRow::File {
                path,
                name,
                depth,
                letter,
                folder,
                ignored,
            } => {
                let color = match (ignored, letter) {
                    (true, _) => ui::faint(),
                    (false, Some(letter)) => letter_color(*letter),
                    (false, None) => ui::text2(),
                };
                let target = path.clone();
                let dir = folder.is_some();
                line()
                    .id(("file-row", hashed_id(path)))
                    .gap(px(6.))
                    .pl(px(8. + *depth as f32 * INDENT))
                    .pr_2()
                    .rounded(px(6.))
                    .font_family(theme::mono())
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(c(color))
                    .hover(|s| s.bg(theme::glass(0.06)))
                    .when(self.files.selected.as_ref() == Some(path), |d| {
                        d.bg(theme::glass(0.12))
                    })
                    .child(disclosure(*folder))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .children(letter.map(status_letter))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if dir {
                            this.toggle_folder(target.clone(), cx);
                        } else {
                            this.open_file(target.clone(), cx);
                        }
                    }))
                    .into_any_element()
            }
        }
    }
}

/// Stable element id for a path (GPUI ids are numbers or static strings).
fn hashed_id(path: &PathBuf) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}
