//! Files of the working copies: the tree in the right panel, and what changed
//! under each working copy in the sidebar.
//! Presentation only; the rows, the listings and the Git scans live in
//! `app::files`. The tree is virtualized, so an open panel costs the same in a
//! huge checkout as in a small one.
use std::path::{Path, PathBuf};

use gpui::uniform_list;

use crate::app::files::{ChangedFile, FileRow};

/// Height of every row, as `uniform_list` requires one height for all of them.
const ROW_H: f32 = 26.;
/// Indentation per tree level.
const INDENT: f32 = 14.;
/// Changes listed per working copy before "Show all".
const FEW_CHANGES: usize = 8;
/// Changes listed at most: the sidebar is redrawn whole on every frame.
const MAX_CHANGES: usize = 100;

use super::*;

/// Git's status letter as the word and color a row shows.
fn change_word(letter: char) -> (&'static str, u32) {
    match letter {
        'A' | '?' => ("new", ui::green()),
        'D' => ("deleted", ui::red()),
        'U' => ("conflict", ui::red()),
        'R' => ("renamed", ui::orange()),
        _ => ("edited", ui::orange()),
    }
}

/// Added and removed lines, as every list and the viewer show them.
pub(super) fn line_counts(added: usize, removed: usize) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(5.))
        .font_family(theme::mono())
        .text_size(px(11.))
        .when(added > 0, |d| {
            d.child(div().text_color(c(ui::green())).child(format!("+{added}")))
        })
        .when(removed > 0, |d| {
            d.child(div().text_color(c(ui::red())).child(format!("−{removed}")))
        })
}

fn chevron(open: bool) -> Svg {
    icon(
        if open {
            icons::CHEVRON_DOWN
        } else {
            icons::CHEVRON_RIGHT
        },
        12.,
        c(ui::muted()),
    )
}

impl Telar {
    /// The Files tab: whose files these are, the search, and the tree.
    pub(super) fn render_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.files.rows.clone();
        let title = self.files.root.as_ref().map(|root| {
            self.repos
                .values()
                .flatten()
                .find(|worktree| &worktree.path == root)
                .map(|worktree| worktree.label())
                .unwrap_or_else(|| Self::short_path(root))
        });
        let finder = self.files.finder.as_ref();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px_2()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h(px(30.))
                    .pl_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono())
                            .text_size(px(12.))
                            .children(title),
                    )
                    .when(self.files.root.is_some(), |d| {
                        d.child(
                            icon_button("find-file", icons::SEARCH, 26.)
                                .when(finder.is_some(), |d| {
                                    d.bg(theme::selected()).text_color(c(ui::text()))
                                })
                                .tooltip(|_, cx| workspace_menu::menu_tooltip("Find a file", cx))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_finder(window, cx)
                                })),
                        )
                    }),
            )
            .when_some(finder, |d, finder| {
                d.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .h(px(32.))
                        .my(px(4.))
                        .px_3()
                        .rounded_full()
                        .bg(theme::well())
                        .text_size(px(12.5))
                        .child(div().flex_1().min_w_0().child(finder.input.clone())),
                )
            })
            .child(
                uniform_list(
                    "files-rows",
                    rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| Some(this.file_panel_row(i, rows.get(i)?, cx)))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.files.scroll.clone())
                .flex_1()
                .min_h_0(),
            )
    }

    fn file_panel_row(&self, index: usize, row: &FileRow, cx: &mut Context<Self>) -> AnyElement {
        let line = || {
            div()
                .id(("file-row", index))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(ROW_H))
                .w_full()
                .px_2()
                .rounded(px(9.))
        };
        let entry = |path: &PathBuf| {
            line()
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::glass(0.06)))
                .when(self.viewed_file() == Some(path.as_path()), |d| {
                    d.bg(theme::selected())
                })
        };
        let note = |text: String| {
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .text_color(c(ui::muted()))
                .child(text)
        };
        match row {
            FileRow::Note { text, warn } => line()
                .text_size(px(12.))
                .text_color(c(if *warn { ui::orange() } else { ui::muted() }))
                .child(div().truncate().child(text.clone()))
                .into_any_element(),
            FileRow::File {
                path,
                name,
                depth,
                letter,
                folder,
                ignored,
            } => {
                let change = letter.map(change_word);
                let color = match change {
                    _ if *ignored => ui::faint(),
                    Some((_, color)) => color,
                    None => ui::text2(),
                };
                let target = path.clone();
                let dir = folder.is_some();
                entry(path)
                    .pl(px(8. + *depth as f32 * INDENT))
                    .text_color(c(color))
                    .child(match folder {
                        Some(open) => chevron(*open).into_any_element(),
                        None => div().w(px(12.)).flex_shrink_0().into_any_element(),
                    })
                    .child(match folder {
                        Some(open) => file_icons::folder_icon(*open, *ignored),
                        None => file_icons::file_icon(name, *ignored),
                    })
                    .child(
                        div()
                            .font_family(theme::mono())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(name.clone()),
                    )
                    .children(change.map(|(word, _)| note(word.to_string())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if dir {
                            this.toggle_folder(target.clone(), cx);
                        } else {
                            this.open_file(target.clone(), cx);
                        }
                    }))
                    .into_any_element()
            }
            FileRow::Hit {
                path,
                name,
                folder,
                letter,
            } => {
                let change = letter.map(change_word);
                let target = path.clone();
                entry(path)
                    .text_color(c(change.map_or(ui::text2(), |(_, color)| color)))
                    .child(file_icons::file_icon(name, false))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(150.))
                            .truncate()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(c(ui::muted()))
                            .child(folder.clone()),
                    )
                    .children(change.map(|(word, _)| note(word.to_string())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_file(target.clone(), cx)
                    }))
                    .into_any_element()
            }
        }
    }

    /// What changed in a working copy, under its row in the sidebar: one line
    /// that unfolds into the files. Nothing when it is clean or the user turned
    /// it off in Settings. `line` keeps the tree's connector going to the rows
    /// below.
    pub(super) fn render_changes(
        &self,
        checkout: &Path,
        indent: f32,
        line: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.appearance.show_changes {
            return None;
        }
        let changes = self
            .files
            .checkouts
            .get(checkout)
            .filter(|changes| !changes.files.is_empty())?;
        let count = changes.files.len();
        let open = self.files.unfolded.contains(checkout);
        let shown = match (open, self.files.show_all.contains(checkout)) {
            (false, _) => 0,
            (true, false) => count.min(FEW_CHANGES),
            (true, true) => count.min(MAX_CHANGES),
        };
        let row = |id: String| {
            div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(28.))
                .ml(px(indent - 6.))
                .px(px(6.))
                .rounded(px(9.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::glass(0.06)))
                .text_size(px(12.))
        };
        let toggled = checkout.to_path_buf();
        let key = checkout.display();
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .when(line, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(15.))
                            .top_0()
                            .w(px(1.))
                            .h_full()
                            .bg(theme::glass(0.14)),
                    )
                })
                .child(
                    row(format!("changes:{key}"))
                        .text_color(c(ui::text2()))
                        .child(chevron(open))
                        .child(div().flex_1().min_w_0().truncate().child(if count == 1 {
                            "1 file changed".to_string()
                        } else {
                            format!("{count} files changed")
                        }))
                        .child(line_counts(changes.added, changes.removed))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_changes(toggled.clone(), cx)
                        })),
                )
                .children(changes.files[..shown].iter().map(|file| {
                    let ChangedFile {
                        path,
                        name,
                        letter,
                        dir,
                        lines,
                    } = file;
                    let (target, dir) = (path.clone(), *dir);
                    let (word, _) = change_word(*letter);
                    row(format!("change:{}", path.display()))
                        .when(self.viewed_file() == Some(path.as_path()), |d| {
                            d.bg(theme::selected())
                        })
                        .text_color(c(ui::text2()))
                        .child(if dir {
                            file_icons::folder_icon(false, false)
                        } else {
                            file_icons::file_icon(name, false)
                        })
                        .child(
                            div()
                                .font_family(theme::mono())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(if dir {
                                    format!("{name}/")
                                } else {
                                    name.clone()
                                }),
                        )
                        .child(match lines {
                            Some((added, removed)) if added + removed > 0 => {
                                line_counts(*added, *removed)
                            }
                            _ => div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(c(ui::muted()))
                                .child(word),
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_change(target.clone(), dir, cx)
                        }))
                }))
                .when(open && shown < count, |d| {
                    let all = checkout.to_path_buf();
                    if shown == MAX_CHANGES {
                        return d.child(
                            row(format!("changes-rest:{key}"))
                                .cursor_default()
                                .text_color(c(ui::muted()))
                                .child(format!("and {} more", count - shown)),
                        );
                    }
                    d.child(
                        row(format!("changes-all:{key}"))
                            .text_color(c(ui::muted()))
                            .child(format!("Show all {count}"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.show_all_changes(all.clone(), cx)
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}
