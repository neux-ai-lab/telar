//! Terminals section: one row per terminal, its repo's worktrees nested below.
//! No process or persistence I/O.
use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{anchored, deferred, relative};

use super::*;

/// Shortens a path from the start so its end stays visible: `…/multiapp/apps/api`.
pub(super) fn tail_path(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_string();
    }
    let mut out = String::new();
    for part in path.rsplit('/').filter(|p| !p.is_empty()) {
        let candidate = if out.is_empty() {
            part.to_string()
        } else {
            format!("{part}/{out}")
        };
        if candidate.chars().count() + 2 > max {
            break;
        }
        out = candidate;
    }
    if out.is_empty() {
        // Even the last component is too long: keep its end.
        let last = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(path);
        let skip = last.chars().count().saturating_sub(max.saturating_sub(1));
        return format!("…{}", last.chars().skip(skip).collect::<String>());
    }
    format!("…/{out}")
}

/// Characters of path that fit beside the icon and tag of a 272px panel.
const PATH_CHARS: usize = 20;

pub(super) fn running_label(command: String) -> Div {
    div()
        .truncate()
        .font_family(theme::mono())
        .text_size(px(11.))
        .text_color(c(ui::green()))
        .child(format!("Running: {command}"))
}

fn tag(text: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .px_1()
        .rounded(px(4.))
        .border_1()
        .border_color(theme::glass(0.12))
        .text_size(px(10.))
        .text_color(c(ui::muted()))
        .child(text)
}

/// Row actions revealed on hover, drawn over the tag so they cost no width.
fn hover_actions(group: &'static str) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(4.))
        .flex()
        .items_center()
        .gap_0p5()
        .invisible()
        .group_hover(group, |s| s.visible())
}

/// Warp-style detail card beside a hovered row. Deferred and anchored, so it draws
/// over the terminal area instead of being clipped by the sidebar.
fn row_popover(
    title: String,
    subtitle: Option<String>,
    kind: Option<(&'static str, String)>,
    commands: Vec<String>,
) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left(relative(1.))
        .child(
            deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(
                    div()
                        .ml(px(12.))
                        .min_w(px(220.))
                        .max_w(px(420.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px_3()
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(theme::raised_surface(ui::popover()))
                        .border_1()
                        .border_color(theme::glass(0.12))
                        .shadow_lg()
                        .child(
                            div()
                                .truncate()
                                .font_family(theme::mono())
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(ui::text()))
                                .child(title),
                        )
                        .when_some(subtitle, |d, subtitle| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(c(ui::text2()))
                                    .child(subtitle),
                            )
                        })
                        .when_some(kind, |d, (kind_icon, kind)| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(icon(kind_icon, 12., c(ui::muted())))
                                    .child(kind),
                            )
                        })
                        .children(
                            commands
                                .into_iter()
                                .map(|line| div().text_xs().font_family(theme::mono()).child(line)),
                        ),
                ),
            )
            .with_priority(1),
        )
        .into_any_element()
}

pub(super) struct TerminalTree {
    pub roots: Vec<i64>,
    pub parents: HashMap<PathBuf, i64>,
    listed: Vec<i64>,
}

impl Telar {
    fn set_hovered_row(&mut self, key: &str, hovered: bool, cx: &mut Context<Self>) {
        if hovered && self.hovered_row.as_deref() != Some(key) {
            self.hovered_row = Some(key.to_string());
            cx.notify();
        } else if !hovered && self.hovered_row.as_deref() == Some(key) {
            self.hovered_row = None;
            cx.notify();
        }
    }

    /// Repo and worktree index containing terminal `id`'s cwd.
    fn locate(&self, id: i64) -> Option<(PathBuf, usize)> {
        let e = self.terms.get(&id)?;
        let repo = self.repo_of.get(&e.cwd)?.clone()?;
        let wi = self
            .repos
            .get(&repo)?
            .iter()
            .enumerate()
            .filter(|(_, w)| e.cwd.starts_with(&w.path))
            .max_by_key(|(_, w)| w.path.as_os_str().len())
            .map(|(i, _)| i)?;
        Some((repo, wi))
    }

    fn is_main_wt(&self, repo: &PathBuf, wi: usize) -> bool {
        self.repos
            .get(repo)
            .and_then(|w| w.get(wi))
            .is_none_or(|w| w.is_main)
    }

    fn terminal_row(&self, id: i64, selected: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(e) = self.terms.get(&id) else {
            return div().id(("term-row", id as u64));
        };
        let (cwd, branch) = self.terminal_context(id);
        let place = self.locate(id);
        let in_worktree = place
            .as_ref()
            .is_some_and(|(repo, wi)| !self.is_main_wt(repo, *wi));
        let repo = place.map(|(repo, _)| repo);
        // A main checkout that has worktrees is the repo's primary.
        let has_worktrees = repo
            .as_ref()
            .and_then(|r| self.repos.get(r))
            .is_some_and(|wts| wts.iter().any(|w| !w.is_main));
        let hover_key = format!("t:{id}");
        let popover = (self.hovered_row.as_deref() == Some(hover_key.as_str())).then(|| {
            let process = e
                .agent_name(&self.registry)
                .map(str::to_string)
                .or_else(|| e.running_command.clone())
                .unwrap_or_else(|| "shell".into());
            // Same rule as the row chip: no worktrees, no kind line.
            let kind = if in_worktree {
                Some((icons::GIT_FORK, "Worktree"))
            } else if has_worktrees {
                Some((icons::GIT_BRANCH, "Primary"))
            } else {
                None
            };
            let kind = kind.map(|(kind_icon, kind)| {
                let label = match &branch {
                    Some(branch) => format!("{kind} · {branch}"),
                    None => kind.to_string(),
                };
                (kind_icon, label)
            });
            row_popover(cwd.clone(), Some(process), kind, vec![])
        });
        let rename_name = e.rec.name.clone().unwrap_or_default();
        let agent_dot = e
            .tracker
            .agent_id
            .is_some()
            .then(|| glow_dot(c(self.agent_color(e)), 7.));
        div()
            .id(("term-row", id as u64))
            .group("term-row")
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .min_h(px(if branch.is_some() { 44. } else { 32. }))
            .px_2()
            .py(px(6.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(selected, |d| d.bg(c(ui::blue()).opacity(0.16)))
            .when(!selected, |d| d.hover(|s| s.bg(theme::glass(0.06))))
            .child(icon(
                icons::SQUARE_TERMINAL,
                15.,
                c(if selected { ui::blue() } else { ui::muted() }),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .font_family(theme::mono())
                            .text_size(px(13.))
                            .text_color(c(if selected { ui::text() } else { ui::text2() }))
                            .child(tail_path(&cwd, PATH_CHARS)),
                    )
                    .when_some(branch, |d, branch| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .mt(px(2.))
                                .font_family(theme::mono())
                                .text_size(px(11.))
                                .text_color(c(ui::muted()))
                                .child(icon(icons::GIT_BRANCH, 11., c(ui::muted())))
                                .child(div().truncate().child(branch)),
                        )
                    })
                    .when_some(e.running_command.as_ref(), |d, command| {
                        d.child(running_label(command.to_owned()))
                    }),
            )
            .children(agent_dot)
            // "primary" only means something when the repo has worktrees.
            .when(in_worktree, |d| d.child(tag("worktree")))
            .when(!in_worktree && has_worktrees, |d| d.child(tag("primary")))
            .child(
                hover_actions("term-row")
                    .when_some(repo, |d, repo| {
                        d.child(
                            icon_button(("wt-add", id as u64), icons::GIT_BRANCH_PLUS, 22.)
                                .bg(theme::raised_surface(ui::popover()))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_modal(
                                        ModalKind::NewWorktree { repo: repo.clone() },
                                        "New worktree",
                                        "branch name (e.g. feat/login)",
                                        "",
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    })
                    .child(
                        icon_button(("term-close", id as u64), icons::X, 22.)
                            .bg(theme::raised_surface(ui::popover()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_terminal(id, window, cx);
                            })),
                    ),
            )
            .children(popover)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hovered_row(&hover_key, *hovered, cx)
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    this.open_modal(
                        ModalKind::RenameTerminal(id),
                        "Rename terminal",
                        "name (empty = automatic)",
                        &rename_name,
                        window,
                        cx,
                    );
                } else {
                    this.show_terminal(id, window, cx);
                }
            }))
    }

    fn worktree_row(
        &self,
        scope: (i64, i64, &PathBuf),
        wi: usize,
        // (index among the siblings, sibling count): draws the tree lines.
        (k, n): (usize, usize),
        listed: &[i64],
        active: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (workspace, parent, repo) = scope;
        let Some(wt) = self.repos.get(repo).and_then(|w| w.get(wi)) else {
            return div().into_any_element();
        };
        let (first, last) = (k == 0, k + 1 == n);
        let here: Vec<i64> = listed
            .iter()
            .copied()
            .filter(|id| self.locate(*id).is_some_and(|(r, w)| &r == repo && w == wi))
            .collect();
        // One selected row at a time: this one when the focused pane is in this worktree.
        let selected = active.is_some_and(|id| here.contains(&id));
        let target = if selected {
            active
        } else {
            here.first().copied()
        };
        let command = target.and_then(|id| self.terms.get(&id)?.running_command.clone());
        let other_running = here
            .iter()
            .filter(|id| {
                Some(**id) != target
                    && self
                        .terms
                        .get(id)
                        .is_some_and(|entry| entry.running_command.is_some())
            })
            .count();
        let summary = match (command, other_running) {
            (Some(command), 0) => Some(command),
            (Some(command), count) => Some(format!("{command} +{count}")),
            (None, 0) => None,
            (None, count) => Some(format!("{count} other sessions")),
        };
        let dots: Vec<Div> = here
            .iter()
            .filter_map(|id| self.terms.get(id))
            .filter(|e| e.tracker.agent_id.is_some())
            .map(|e| glow_dot(c(self.agent_color(e)), 7.))
            .collect();
        let path = wt.path.clone();
        let rm_repo = repo.clone();
        let rm_path = wt.path.clone();
        let key = format!("wt:{}", wt.path.display());
        let line = theme::glass(0.14);
        let hover_key = format!("w:{}", wt.path.display());
        let popover = (self.hovered_row.as_deref() == Some(hover_key.as_str())).then(|| {
            let home = dirs::home_dir().unwrap_or_default();
            let title = wt
                .path
                .strip_prefix(&home)
                .map(|p| format!("~/{}", p.display()))
                .unwrap_or_else(|_| wt.path.display().to_string());
            let kind = match here.len() {
                0 => "Worktree · no terminal yet".to_string(),
                1 => "Worktree · 1 terminal".to_string(),
                n => format!("Worktree · {n} terminals"),
            };
            let commands = here
                .iter()
                .filter_map(|id| {
                    let command = self.terms.get(id)?.running_command.as_deref()?;
                    Some(format!("{}: {command}", self.display_name(*id, cx)))
                })
                .take(12)
                .collect();
            row_popover(
                title,
                Some(wt.label()),
                Some((icons::GIT_FORK, kind)),
                commands,
            )
        });
        let row = div()
            .id(SharedString::from(key.clone()))
            .group("wt-row")
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .min_h(px(if summary.is_some() { 44. } else { 32. }))
            .pl(px(26.))
            .pr_2()
            .rounded(px(7.))
            .cursor_pointer()
            .when(selected, |d| d.bg(c(ui::blue()).opacity(0.16)))
            .when(!selected, |d| d.hover(|s| s.bg(theme::glass(0.06))))
            // Tree lines: vertical from the parent icon (ends at the last child) + elbow.
            .when(first, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(15.))
                        .top(px(-14.))
                        .w(px(1.))
                        .h(px(14.))
                        .bg(line),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(15.))
                    .top_0()
                    .w(px(1.))
                    .h(relative(if last { 0.5 } else { 1. }))
                    .bg(line),
            )
            .child(
                div()
                    .absolute()
                    .left(px(15.))
                    .top(relative(0.5))
                    .w(px(8.))
                    .h(px(1.))
                    .bg(line),
            )
            .child(icon(
                icons::GIT_FORK,
                14.,
                c(if selected { ui::blue() } else { ui::muted() }),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::mono())
                    .text_size(px(13.))
                    .text_color(c(if selected { ui::text() } else { ui::text2() }))
                    .child(div().truncate().child(wt.label()))
                    .when_some(summary, |d, text| d.child(running_label(text))),
            )
            .children(dots)
            .child(tag("worktree"))
            .child(
                hover_actions("wt-row").child(
                    icon_button(
                        SharedString::from(format!("remove:{key}")),
                        icons::TRASH,
                        22.,
                    )
                    .bg(theme::raised_surface(ui::popover()))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.remove_worktree(rm_repo.clone(), rm_path.clone(), window, cx)
                        },
                    )),
                ),
            )
            .children(popover)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hovered_row(&hover_key, *hovered, cx)
            }))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| match target {
                    Some(id) => this.show_terminal(id, window, cx),
                    None => this.new_terminal(Some(path.clone()), window, cx),
                }),
            );
        self.reorder_row(
            row,
            reorder::Row::Worktree(workspace, parent, repo.clone(), wt.path.clone()),
            wt.label(),
            reorder::List::Sidebar,
            cx,
        )
        .into_any_element()
    }

    pub(super) fn terminal_tree(&self, ws: &WorkspaceState) -> TerminalTree {
        let listed: Vec<_> = ws
            .terminals
            .iter()
            .copied()
            .filter(|id| self.ports_of(*id).is_empty())
            .collect();
        let located: HashMap<_, _> = listed
            .iter()
            .filter_map(|&id| self.locate(id).map(|loc| (id, loc)))
            .collect();
        let mut parents: HashMap<PathBuf, i64> = HashMap::new();
        for (&id, (repo, wi)) in &located {
            if self.is_main_wt(repo, *wi) {
                // Independent of the user's sort order: moving two primary rows
                // must never transfer a subtree from one terminal to another.
                parents
                    .entry(repo.clone())
                    .and_modify(|old| *old = (*old).min(id))
                    .or_insert(id);
            }
        }
        let roots = listed
            .iter()
            .copied()
            .filter(|id| {
                !located.get(id).is_some_and(|(repo, wi)| {
                    !self.is_main_wt(repo, *wi) && parents.contains_key(repo)
                })
            })
            .collect();
        TerminalTree {
            roots,
            parents,
            listed,
        }
    }

    pub(super) fn ordered_worktrees(&self, workspace: i64, repo: &PathBuf) -> Vec<usize> {
        let Some(worktrees) = self.repos.get(repo) else {
            return vec![];
        };
        let mut indices: Vec<_> = worktrees
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.is_main)
            .map(|(i, _)| i)
            .collect();
        if let Some(order) = self.reorder.worktrees.get(&(workspace, repo.clone())) {
            indices.sort_by_key(|&i| reorder::rank(order, &worktrees[i].path));
        }
        indices
    }

    pub(super) fn render_tree(
        &self,
        ws: &WorkspaceState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = ws.active_terminal();
        let tree = self.terminal_tree(ws);
        let mut groups: Vec<AnyElement> = vec![];
        for id in tree.roots {
            let label = self.display_name(id, cx);
            let row = self.reorder_row(
                self.terminal_row(id, active == Some(id), cx),
                reorder::Row::Terminal(ws.rec.id, id),
                label,
                reorder::List::Sidebar,
                cx,
            );
            let mut group = div().flex().flex_col().child(row);
            if let Some((repo, _)) = tree.parents.iter().find(|(_, parent)| **parent == id) {
                let worktrees = self.ordered_worktrees(ws.rec.id, repo);
                let n = worktrees.len();
                for (k, wi) in worktrees.into_iter().enumerate() {
                    group = group.child(self.worktree_row(
                        (ws.rec.id, id, repo),
                        wi,
                        (k, n),
                        &tree.listed,
                        active,
                        cx,
                    ));
                }
            }
            groups.push(group.into_any_element());
        }
        div()
            .id("tree")
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                section("Terminals").pb(px(6.)).child(
                    div()
                        .id("tree-new-terminal")
                        .px_1()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::glass(0.08)))
                        .child(kbd("⌘T"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.new_terminal(None, window, cx)
                        })),
                ),
            )
            .when(groups.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No terminals"),
                )
            })
            .children(groups)
    }
}

#[cfg(test)]
mod tests {
    use super::tail_path;

    #[test]
    fn paths_keep_their_end() {
        assert_eq!(tail_path("~/dev/api", 20), "~/dev/api");
        assert_eq!(
            tail_path("~/dev/neux/multiapp/apps/api", 20),
            "…/multiapp/apps/api"
        );
        assert_eq!(tail_path("~/a/very-long-directory-name", 10), "…tory-name");
        assert!(
            tail_path("~/dev/neux/multiapp/apps/api", 20)
                .chars()
                .count()
                <= 20
        );
    }
}
