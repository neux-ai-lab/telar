//! Terminals section: one row per working copy (terminals in the same folder
//! group together), its sessions and its repo's worktrees nested below.
//! No process or persistence I/O.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{Animation, AnimationExt, anchored, deferred, ease_out_quint, relative};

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

fn tag(text: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(11.))
        .text_color(c(ui::muted()))
        .child(text.into())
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
                        .bg(theme::overlay_surface())
                        .border_1()
                        .border_color(theme::glass(0.12))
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
    /// First session of each top-level group, in workspace order.
    pub roots: Vec<i64>,
    /// Repo → first session of its main-checkout group.
    pub parents: HashMap<PathBuf, i64>,
    listed: Vec<i64>,
    groups: Vec<Group>,
}

/// Terminals sharing one working copy: a main checkout, a worktree without
/// its main checkout open, or a plain folder.
struct Group {
    path: PathBuf,
    repo: Option<PathBuf>,
    kind: GroupKind,
    sessions: Vec<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Primary,
    Worktree,
    Folder,
}

/// Vertical line from the parent icon (ending at the last child) plus elbow.
fn tree_lines(d: Stateful<Div>, first: bool, last: bool) -> Stateful<Div> {
    let line = theme::glass(0.14);
    d.when(first, |d| {
        d.child(
            div()
                .absolute()
                .left(px(15.))
                .top(px(-6.))
                .w(px(1.))
                .h(px(6.))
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
}

/// Small filled square: a terminal session.
fn session_mark(selected: bool) -> Div {
    div()
        .flex_shrink_0()
        .size(px(7.))
        .rounded(px(1.5))
        .bg(c(if selected { ui::blue() } else { ui::muted() }))
}

impl Telar {
    /// Pulse over a row whose terminal just arrived: a blue glow and a left
    /// accent that fade out. The id carries the flash number so each new
    /// arrival restarts it.
    fn flash_overlay(&self, ids: &[i64]) -> Option<impl IntoElement + use<>> {
        let (_, seq) = ids
            .iter()
            .filter_map(|id| self.tree_flash.get(id))
            .filter(|(at, _)| at.elapsed() < worktrees::TREE_FLASH)
            .max_by_key(|(at, _)| *at)?;
        let blue = c(ui::blue());
        Some(
            div()
                .absolute()
                .inset_0()
                .rounded(px(9.))
                .border_1()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.))
                        .bottom(px(5.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(blue),
                )
                .with_animation(
                    ("tree-flash", *seq),
                    Animation::new(worktrees::TREE_FLASH).with_easing(ease_out_quint()),
                    move |d, t| {
                        let fade = 1. - t;
                        d.bg(blue.opacity(0.28 * fade))
                            .border_color(blue.opacity(0.75 * fade))
                            .opacity(fade)
                    },
                ),
        )
    }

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

    /// The idle shell's name, for sessions with nothing running.
    fn shell_name(&self) -> String {
        let program = match &self.config.command {
            Some((program, _)) => program.clone(),
            None => std::env::var("SHELL").unwrap_or_default(),
        };
        program
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("shell")
            .to_string()
    }

    /// A session is named by what runs in it: `bun test --watch`, `claude`,
    /// `nvim`, else the shell. A name the user gave wins.
    fn session_name(&self, id: i64) -> String {
        let Some(e) = self.terms.get(&id) else {
            return "?".into();
        };
        if let Some(name) = &e.rec.name {
            return name.clone();
        }
        if let Some(command) = &e.running_command {
            return command.clone();
        }
        if let Some(fg) = &e.fg {
            return fg
                .args
                .first()
                .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
                .unwrap_or_else(|| fg.name.clone());
        }
        self.shell_name()
    }

    pub(super) fn short_path(path: &Path) -> String {
        let home = dirs::home_dir().unwrap_or_default();
        path.strip_prefix(&home)
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| path.display().to_string())
    }

    fn group_row(
        &self,
        group: &Group,
        active: Option<i64>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let first = group.sessions[0];
        let single = group.sessions.len() == 1;
        let n = group.sessions.len();
        // With several sessions the selection sits on the session, not here.
        let selected = single && active == Some(first);
        let (cwd, branch) = if single {
            self.terminal_context(first)
        } else {
            (
                Self::short_path(&group.path),
                self.terminal_context(first).1,
            )
        };
        let has_worktrees = group
            .repo
            .as_ref()
            .and_then(|r| self.repos.get(r))
            .is_some_and(|wts| wts.iter().any(|w| !w.is_main));
        let label = match (group.kind, n) {
            (GroupKind::Primary, 1) if has_worktrees => Some("primary".to_string()),
            (GroupKind::Primary, 1) => None,
            (GroupKind::Primary, n) => Some(format!("primary · {n}")),
            (GroupKind::Worktree, 1) => Some("worktree".to_string()),
            (GroupKind::Worktree, n) => Some(format!("worktree · {n}")),
            (GroupKind::Folder, 1) => None,
            (GroupKind::Folder, n) => Some(format!("{n} sessions")),
        };
        // Clicking a multi-session parent opens the agent's session, else the first.
        let target = group
            .sessions
            .iter()
            .copied()
            .find(|id| {
                self.terms
                    .get(id)
                    .is_some_and(|e| e.tracker.agent_id.is_some())
            })
            .unwrap_or(first);
        let hover_key = format!("g:{}", group.path.display());
        let popover = (self.hovered_row.as_deref() == Some(hover_key.as_str())).then(|| {
            let process = if single {
                self.session_name(first)
            } else {
                format!("{n} sessions")
            };
            let kind = match group.kind {
                GroupKind::Worktree => Some((icons::GIT_FORK, "Worktree")),
                GroupKind::Primary if has_worktrees || !single => {
                    Some((icons::GIT_BRANCH, "Primary"))
                }
                _ => None,
            }
            .map(|(kind_icon, kind)| {
                let label = match &branch {
                    Some(branch) => format!("{kind} · {branch}"),
                    None => kind.to_string(),
                };
                (kind_icon, label)
            });
            row_popover(Self::short_path(&group.path), Some(process), kind, vec![])
        });
        let rename_name = self
            .terms
            .get(&first)
            .and_then(|e| e.rec.name.clone())
            .unwrap_or_default();
        let agent_state = single
            .then(|| self.terms.get(&first))
            .flatten()
            .filter(|e| e.tracker.agent_id.is_some())
            .map(|e| state_word(e.tracker.state));
        let running = single
            .then(|| self.terms.get(&first)?.running_command.clone())
            .flatten();
        let repo = group.repo.clone();
        let menu_repo = (group.kind == GroupKind::Primary)
            .then(|| group.repo.clone())
            .flatten();
        let move_ids: Vec<i64> = group.sessions.clone();
        let id_key = SharedString::from(format!("group:{}", group.path.display()));
        div()
            .id(id_key)
            .group("term-row")
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .min_h(px(if branch.is_some() || running.is_some() {
                40.
            } else {
                30.
            }))
            .px_2()
            .py(px(4.))
            .rounded(px(9.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selected()))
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
                    .when_some(running, |d, command| d.child(running_label(command))),
            )
            .children(single.then(|| self.flash_overlay(&[first])).flatten())
            // The agent's state matters more than the kind of checkout: one label fits.
            .children(label.filter(|_| agent_state.is_none()).map(tag))
            .children(agent_state)
            .child(
                hover_actions("term-row")
                    .when_some(repo, |d, repo| {
                        d.child(
                            icon_button(("wt-add", first as u64), icons::GIT_BRANCH_PLUS, 22.)
                                .bg(theme::raised_solid())
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_modal(
                                        ModalKind::NewWorktree {
                                            repo: repo.clone(),
                                            launch: None,
                                        },
                                        "New worktree",
                                        "branch name (e.g. feat/login)",
                                        "",
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    })
                    .when(single, |d| {
                        d.child(
                            icon_button(("term-close", first as u64), icons::X, 22.)
                                .bg(theme::raised_solid())
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.close_terminal_clicked(first, ev.modifiers(), window, cx);
                                })),
                        )
                    }),
            )
            .children(popover)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hovered_row(&hover_key, *hovered, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let mut items = Vec::new();
                    if let Some(repo) = menu_repo.clone() {
                        items.push((
                            "New worktree…".to_string(),
                            worktrees::TreeAction::New(repo.clone()),
                        ));
                        items.extend(this.closed_worktrees_of(&repo).into_iter().map(
                            |(path, label)| {
                                (
                                    format!("Open worktree {label}"),
                                    worktrees::TreeAction::Open(path),
                                )
                            },
                        ));
                    }
                    // Move the row's terminals (one, or all sessions of a folder).
                    let what = if move_ids.len() == 1 {
                        "Move to".to_string()
                    } else {
                        format!("Move {} sessions to", move_ids.len())
                    };
                    items.extend(this.move_menu_items(&move_ids).into_iter().map(
                        |(name, dest)| {
                            (
                                format!("{what} «{name}»"),
                                worktrees::TreeAction::Move(move_ids.clone(), dest),
                            )
                        },
                    ));
                    items.push((
                        format!("{what} a new workspace"),
                        worktrees::TreeAction::MoveToNew(move_ids.clone()),
                    ));
                    this.open_tree_menu(ev.position, items, cx);
                }),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if single && ev.click_count() >= 2 {
                    this.open_modal(
                        ModalKind::RenameTerminal(first),
                        "Rename terminal",
                        "name (empty = automatic)",
                        &rename_name,
                        window,
                        cx,
                    );
                } else {
                    this.show_terminal(target, window, cx);
                }
            }))
    }

    /// One session of a multi-session group, named by its foreground process.
    fn session_row(
        &self,
        id: i64,
        (k, n): (usize, usize),
        active: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(e) = self.terms.get(&id) else {
            return div().into_any_element();
        };
        let selected = active == Some(id);
        let name = self.session_name(id);
        let rename_name = e.rec.name.clone().unwrap_or_default();
        let agent_state = e
            .tracker
            .agent_id
            .is_some()
            .then(|| state_word(e.tracker.state));
        let row = div()
            .id(("session-row", id as u64))
            .group("session-row")
            .relative()
            .flex()
            .items_center()
            .gap(px(9.))
            .w_full()
            .h(px(30.))
            .pl(px(28.))
            .pr_2()
            .rounded(px(9.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::glass(0.06))));
        tree_lines(row, k == 0, k + 1 == n)
            .children(self.flash_overlay(&[id]))
            .child(session_mark(selected))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::mono())
                    .text_size(px(12.5))
                    .text_color(c(if selected { ui::text() } else { ui::text2() }))
                    .child(name),
            )
            .children(agent_state)
            .child(
                hover_actions("session-row").child(
                    icon_button(("session-close", id as u64), icons::X, 20.)
                        .bg(theme::raised_solid())
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_terminal_clicked(id, ev.modifiers(), window, cx);
                        })),
                ),
            )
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
            .into_any_element()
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
        // The most urgent agent speaks for the row; its sessions are not listed.
        let agent_state = here
            .iter()
            .filter_map(|id| self.terms.get(id))
            .filter(|e| e.tracker.agent_id.is_some())
            .map(|e| e.tracker.state)
            .max_by_key(|state| match state {
                AgentState::Waiting => 4,
                AgentState::Error => 3,
                AgentState::Running => 2,
                AgentState::Done => 1,
                AgentState::Idle => 0,
            })
            .map(state_word);
        let path = wt.path.clone();
        let close_path = wt.path.clone();
        let menu_path = wt.path.clone();
        let key = format!("wt:{}", wt.path.display());
        let hover_key = format!("w:{}", wt.path.display());
        let popover = (self.hovered_row.as_deref() == Some(hover_key.as_str())).then(|| {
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
                Self::short_path(&wt.path),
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
            .gap(px(9.))
            .w_full()
            .min_h(px(if summary.is_some() { 40. } else { 30. }))
            .pl(px(26.))
            .pr_2()
            .rounded(px(9.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::glass(0.06))));
        let row = tree_lines(row, k == 0, k + 1 == n)
            .children(self.flash_overlay(&here))
            .child(icon(
                icons::CIRCLE,
                11.,
                c(if selected { ui::blue() } else { ui::muted() }),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::mono())
                    .text_size(px(12.5))
                    .text_color(c(if selected { ui::text() } else { ui::text2() }))
                    .child(div().truncate().child(wt.label()))
                    .when_some(summary, |d, text| d.child(running_label(text))),
            )
            .when(agent_state.is_none(), |d| d.child(tag("worktree")))
            .children(agent_state)
            .child(
                // Close only: ends the sessions and hides the row. Never deletes.
                hover_actions("wt-row").child(
                    icon_button(SharedString::from(format!("close:{key}")), icons::X, 22.)
                        .bg(theme::raised_solid())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_worktree(close_path.clone(), window, cx)
                        })),
                ),
            )
            .children(popover)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hovered_row(&hover_key, *hovered, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_tree_menu(
                        ev.position,
                        vec![(
                            "Close worktree".into(),
                            worktrees::TreeAction::Close(menu_path.clone()),
                        )],
                        cx,
                    );
                }),
            )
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

    /// Agents sharing one working copy: (names, the later agent, repo).
    fn group_clash(&self, group: &Group) -> Option<(Vec<String>, i64, PathBuf)> {
        let agents: Vec<(i64, String)> = group
            .sessions
            .iter()
            .filter_map(|id| {
                Some((
                    *id,
                    self.terms.get(id)?.agent_name(&self.registry)?.to_owned(),
                ))
            })
            .collect();
        if agents.len() < 2 {
            return None;
        }
        // The most recently opened agent moves; the first keeps the checkout.
        let mover = agents.iter().map(|(id, _)| *id).max()?;
        let names = agents.into_iter().map(|(_, n)| n).collect();
        Some((names, mover, group.repo.clone()?))
    }

    /// Asks once per later agent whether to keep sharing the working copy or
    /// move it to a new worktree.
    pub(crate) fn check_agent_clash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.active_ws() else {
            return;
        };
        let clashes: Vec<_> = self
            .terminal_tree(ws)
            .groups
            .iter()
            .filter_map(|g| self.group_clash(g))
            .collect();
        // An agent that exits and starts again is asked again.
        let terms = &self.terms;
        self.clash_prompted
            .retain(|id| terms.get(id).is_some_and(|e| e.tracker.agent_id.is_some()));
        if self.modal.is_some() || self.settings_panel.is_some() {
            return;
        }
        let Some((names, mover, repo)) = clashes
            .into_iter()
            .find(|(_, mover, _)| !self.clash_prompted.contains(mover))
        else {
            return;
        };
        self.clash_prompted.insert(mover);
        let title = format!("{} agents in the same working copy", names.len());
        self.open_modal(
            ModalKind::AgentClash { repo, mover, names },
            &title,
            "",
            "",
            window,
            cx,
        );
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
        let mut groups: Vec<Group> = vec![];
        for &id in &listed {
            let (path, repo, kind) = match located.get(&id) {
                Some((repo, wi)) => {
                    let main = self.is_main_wt(repo, *wi);
                    // A worktree whose main checkout is open nests under it.
                    if !main && parents.contains_key(repo) {
                        continue;
                    }
                    let path = self.repos[repo][*wi].path.clone();
                    let kind = if main {
                        GroupKind::Primary
                    } else {
                        GroupKind::Worktree
                    };
                    (path, Some(repo.clone()), kind)
                }
                None => match self.terms.get(&id) {
                    Some(e) => (e.cwd.clone(), None, GroupKind::Folder),
                    None => continue,
                },
            };
            match groups.iter_mut().find(|g| g.path == path) {
                Some(group) => group.sessions.push(id),
                None => groups.push(Group {
                    path,
                    repo,
                    kind,
                    sessions: vec![id],
                }),
            }
        }
        // The main group's first session anchors worktree drag & drop.
        for group in &groups {
            if group.kind == GroupKind::Primary
                && let Some(repo) = &group.repo
            {
                parents.insert(repo.clone(), group.sessions[0]);
            }
        }
        TerminalTree {
            roots: groups.iter().map(|g| g.sessions[0]).collect(),
            parents,
            listed,
            groups,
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
        let mut rendered: Vec<AnyElement> = vec![];
        for group in &tree.groups {
            let first = group.sessions[0];
            let label = self.display_name(first, cx);
            let row = self.reorder_row(
                self.group_row(group, active, cx),
                reorder::Row::Terminal(ws.rec.id, first),
                label,
                reorder::List::Sidebar,
                cx,
            );
            let sessions: &[i64] = if group.sessions.len() > 1 {
                &group.sessions
            } else {
                &[]
            };
            let worktrees: Vec<usize> = match (&group.repo, group.kind) {
                (Some(repo), GroupKind::Primary) => self
                    .ordered_worktrees(ws.rec.id, repo)
                    .into_iter()
                    .filter(|wi| self.worktree_visible(&self.repos[repo][*wi].path, &tree.listed))
                    .collect(),
                _ => vec![],
            };
            let n = sessions.len() + worktrees.len();
            let mut column = div().flex().flex_col().child(row);
            for (k, id) in sessions.iter().enumerate() {
                column = column.child(self.session_row(*id, (k, n), active, cx));
            }
            if group.repo.is_some() {
                column = column.children(self.render_changes(
                    &group.path,
                    26.,
                    !worktrees.is_empty(),
                    cx,
                ));
            }
            if let Some(repo) = &group.repo {
                for (j, wi) in worktrees.into_iter().enumerate() {
                    let place = (sessions.len() + j, n);
                    column = column
                        .child(self.worktree_row(
                            (ws.rec.id, first, repo),
                            wi,
                            place,
                            &tree.listed,
                            active,
                            cx,
                        ))
                        .children(self.render_changes(
                            &self.repos[repo][wi].path,
                            44.,
                            place.0 + 1 < n,
                            cx,
                        ));
                }
            }
            rendered.push(column.into_any_element());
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
            .when(rendered.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_size(px(12.))
                        .text_color(c(ui::muted()))
                        .child("No terminals"),
                )
            })
            .children(rendered)
    }

    /// Working copies with a row in the tree, in the order they are listed.
    pub(crate) fn listed_checkouts(&self, ws: &WorkspaceState) -> Vec<PathBuf> {
        let tree = self.terminal_tree(ws);
        let mut paths = Vec::new();
        for group in &tree.groups {
            let Some(repo) = &group.repo else {
                continue;
            };
            paths.push(group.path.clone());
            if group.kind == GroupKind::Primary {
                paths.extend(
                    self.ordered_worktrees(ws.rec.id, repo)
                        .into_iter()
                        .map(|wi| &self.repos[repo][wi].path)
                        .filter(|path| self.worktree_visible(path, &tree.listed))
                        .cloned(),
                );
            }
        }
        paths
    }

    /// Headless dump: one line per group of the active workspace's tree.
    pub(crate) fn debug_tree(&self) -> Vec<String> {
        let Some(ws) = self.active_ws() else {
            return vec![];
        };
        let tree = self.terminal_tree(ws);
        tree.groups
            .iter()
            .map(|g| {
                let kind = match g.kind {
                    GroupKind::Primary => "primary",
                    GroupKind::Worktree => "worktree",
                    GroupKind::Folder => "folder",
                };
                let sessions: Vec<String> =
                    g.sessions.iter().map(|id| self.session_name(*id)).collect();
                let worktrees: Vec<String> = match &g.repo {
                    Some(repo) if g.kind == GroupKind::Primary => self
                        .ordered_worktrees(ws.rec.id, repo)
                        .into_iter()
                        .filter(|wi| {
                            self.worktree_visible(&self.repos[repo][*wi].path, &tree.listed)
                        })
                        .map(|wi| self.repos[repo][wi].label())
                        .collect(),
                    _ => vec![],
                };
                format!(
                    "tree {kind} {} sessions={sessions:?} worktrees={worktrees:?}",
                    g.path.display()
                )
            })
            .collect()
    }

    /// Right-click menu of a tree row.
    pub(super) fn render_tree_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.tree_menu.as_ref()?;
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("tree-menu")
                            .occlude()
                            .min_w(px(190.))
                            .flex()
                            .flex_col()
                            .p(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::glass(0.14))
                            .bg(theme::overlay_surface())
                            .text_size(px(12.5))
                            .text_color(c(ui::text()))
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.tree_menu = None;
                                cx.notify();
                            }))
                            .children(menu.items.iter().enumerate().map(|(i, (label, action))| {
                                let action = action.clone();
                                div()
                                    .id(("tree-menu-item", i))
                                    .px(px(9.))
                                    .py(px(5.))
                                    .rounded(px(5.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(c(ui::blue()).opacity(0.16)))
                                    .child(label.clone())
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.run_tree_action(action.clone(), window, cx)
                                        },
                                    ))
                            })),
                    ),
            )
            .with_priority(3),
        )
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
