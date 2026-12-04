//! Insertion-based drag and drop. Only siblings of the same kind can be reordered.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
};

use gpui::{Bounds, Pixels, ScrollHandle, canvas, fill, point, size};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PortKey(u16, telarterm_sys::ProcessIdentity);

impl From<&PortInfo> for PortKey {
    fn from(port: &PortInfo) -> Self {
        Self(port.port, port.identity)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Workspace(i64),
    Terminal(i64, i64),
    Worktree(i64, i64, PathBuf, PathBuf),
    Agent(i64, i64),
    Port(i64, bool, PortKey),
}

impl Row {
    fn sibling(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Workspace(_), Self::Workspace(_)) => true,
            (Self::Terminal(a, _), Self::Terminal(b, _))
            | (Self::Agent(a, _), Self::Agent(b, _)) => a == b,
            (Self::Worktree(a, parent_a, repo_a, _), Self::Worktree(b, parent_b, repo_b, _)) => {
                a == b && parent_a == parent_b && repo_a == repo_b
            }
            (Self::Port(a, scope_a, _), Self::Port(b, scope_b, _)) => a == b && scope_a == scope_b,
            _ => false,
        }
    }
}

struct Drag(Row, String);

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(theme::raised_surface(ui::popover()))
            .border_1()
            .border_color(c(ui::blue()))
            .text_color(c(ui::text()))
            .child(self.1.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum List {
    Tabs,
    Switcher,
    Sidebar,
}

#[derive(Default)]
pub(crate) struct ReorderState {
    dragged: Rc<RefCell<Option<Row>>>,
    pub(super) tabs: ScrollHandle,
    pub(super) switcher: ScrollHandle,
    pub(super) sidebar: ScrollHandle,
    auto_scroll: Rc<Cell<bool>>,
    pub(super) worktrees: HashMap<(i64, PathBuf), Vec<PathBuf>>,
    pub(super) ports: HashMap<(i64, bool), Vec<PortKey>>,
    pub(super) agents: HashMap<i64, Vec<i64>>,
}

impl ReorderState {
    pub(crate) fn restore_worktrees(&mut self, rows: Vec<(i64, PathBuf, PathBuf)>) {
        for (workspace, repo, path) in rows {
            self.worktrees
                .entry((workspace, repo))
                .or_default()
                .push(path);
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.dragged.borrow_mut().take();
    }

    pub(crate) fn forget_workspace(&mut self, id: i64) {
        self.agents.remove(&id);
        self.ports.retain(|(workspace, _), _| *workspace != id);
        self.worktrees.retain(|(workspace, _), _| *workspace != id);
    }

    pub(crate) fn keep_live_ports(&mut self, ports: &[PortInfo]) {
        let live: Vec<_> = ports.iter().map(PortKey::from).collect();
        for order in self.ports.values_mut() {
            order.retain(|key| live.contains(key));
        }
    }
}

pub(super) fn rank<T: PartialEq>(ordered: &[T], id: &T) -> usize {
    ordered
        .iter()
        .position(|item| item == id)
        .unwrap_or(usize::MAX)
}

fn reposition<T: PartialEq>(rows: &mut Vec<T>, from: &T, to: &T, after: bool) -> bool {
    let (Some(from), Some(to)) = (
        rows.iter().position(|x| x == from),
        rows.iter().position(|x| x == to),
    ) else {
        return false;
    };
    if from == to {
        return false;
    }
    let insert = to + usize::from(after) - usize::from(from < to);
    if insert == from {
        return false;
    }
    let value = rows.remove(from);
    rows.insert(insert, value);
    true
}

fn append_new<T: PartialEq>(order: &mut Vec<T>, rows: impl IntoIterator<Item = T>) {
    for row in rows {
        if !order.contains(&row) {
            order.push(row);
        }
    }
}

fn after_midpoint(bounds: Bounds<Pixels>, mouse: gpui::Point<Pixels>, horizontal: bool) -> bool {
    if horizontal {
        mouse.x >= bounds.origin.x + bounds.size.width / 2.
    } else {
        mouse.y >= bounds.origin.y + bounds.size.height / 2.
    }
}

fn scroll_when_near_edge(
    handle: ScrollHandle,
    horizontal: bool,
    running: Rc<Cell<bool>>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let bounds = handle.bounds();
    let cursor = window.mouse_position();
    if cx.has_active_drag() && bounds.contains(&cursor) {
        let (start, length, pointer, overflow, offset) = if horizontal {
            (
                bounds.origin.x,
                bounds.size.width,
                cursor.x,
                handle.max_offset().width,
                handle.offset().x,
            )
        } else {
            (
                bounds.origin.y,
                bounds.size.height,
                cursor.y,
                handle.max_offset().height,
                handle.offset().y,
            )
        };
        let margin = px(24.).min(length / 3.);
        let step = if pointer < start + margin {
            px(10.)
        } else if pointer > start + length - margin {
            px(-10.)
        } else {
            px(0.)
        };
        let next = (offset + step).max(-overflow).min(px(0.));
        if next != offset {
            let old = handle.offset();
            handle.set_offset(if horizontal {
                point(next, old.y)
            } else {
                point(old.x, next)
            });
            window.refresh();
            window.on_next_frame(move |window, cx| {
                scroll_when_near_edge(handle, horizontal, running, window, cx)
            });
            return;
        }
    }
    running.set(false);
}

impl Telar {
    pub(super) fn reorder_row(
        &self,
        row: Stateful<Div>,
        key: Row,
        label: String,
        list: List,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let horizontal = list == List::Tabs;
        let scroll_handle = match list {
            List::Tabs => &self.reorder.tabs,
            List::Switcher => &self.reorder.switcher,
            List::Sidebar => &self.reorder.sidebar,
        };
        let target = key.clone();
        let allowed = key.clone();
        let indicator_target = key.clone();
        let hover_handle = scroll_handle.clone();
        let source = self.reorder.dragged.clone();
        let indicator_source = source.clone();
        let indicator_viewport = scroll_handle.clone();
        let hit_bounds = Rc::new(Cell::new(Bounds::default()));
        let paint_bounds = hit_bounds.clone();

        row.relative()
            .on_drag(Drag(key, label), move |drag, _, _, cx| {
                *source.borrow_mut() = Some(drag.0.clone());
                cx.new(|_| Drag(drag.0.clone(), drag.1.clone()))
            })
            .can_drop(move |value, _, _| {
                value
                    .downcast_ref::<Drag>()
                    .is_some_and(|d| d.0 != allowed && d.0.sibling(&allowed))
            })
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<Drag>, window, cx| {
                    let workspace_drag = matches!(event.drag(cx).0, Row::Workspace(_));
                    if workspace_drag != (list != List::Sidebar) {
                        return;
                    }
                    if !this.reorder.auto_scroll.get()
                        && hover_handle.bounds().contains(&event.event.position)
                    {
                        this.reorder.auto_scroll.set(true);
                        scroll_when_near_edge(
                            hover_handle.clone(),
                            horizontal,
                            this.reorder.auto_scroll.clone(),
                            window,
                            cx,
                        );
                    }
                },
            ))
            .on_drop(cx.listener(move |this, drag: &Drag, window, cx| {
                let bounds = hit_bounds.get();
                let mouse = window.mouse_position();
                if bounds.contains(&mouse) {
                    this.drop_row(
                        &drag.0,
                        &target,
                        after_midpoint(bounds, mouse, horizontal),
                        cx,
                    );
                }
                this.reorder.cancel();
            }))
            .child(
                canvas(
                    move |bounds, _, _| paint_bounds.set(bounds),
                    move |bounds, (), window, cx| {
                        let mouse = window.mouse_position();
                        if !cx.has_active_drag()
                            || !bounds.contains(&mouse)
                            || !indicator_viewport.bounds().contains(&mouse)
                            || !indicator_source.borrow().as_ref().is_some_and(|from| {
                                from != &indicator_target && from.sibling(&indicator_target)
                            })
                        {
                            return;
                        }
                        let after = after_midpoint(bounds, mouse, horizontal);
                        let marker = if horizontal {
                            let x = if after {
                                bounds.origin.x + bounds.size.width - px(2.)
                            } else {
                                bounds.origin.x
                            };
                            Bounds::new(point(x, bounds.origin.y), size(px(2.), bounds.size.height))
                        } else {
                            let y = if after {
                                bounds.origin.y + bounds.size.height - px(2.)
                            } else {
                                bounds.origin.y
                            };
                            Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(2.)))
                        };
                        window.paint_quad(fill(marker, c(ui::blue())));
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    fn drop_row(&mut self, from: &Row, to: &Row, after: bool, cx: &mut Context<Self>) {
        if !from.sibling(to) {
            return;
        }
        let result = match (from, to) {
            (Row::Workspace(a), Row::Workspace(b)) => self.reorder_workspace(*a, *b, after),
            (Row::Terminal(ws, a), Row::Terminal(_, b)) => {
                let Some(state) = self.active_ws().filter(|w| w.rec.id == *ws) else {
                    return;
                };
                let original = self.terminal_tree(state).roots;
                let mut roots = original.clone();
                let mut full = state.terminals.clone();
                if !reposition(&mut roots, a, b, after) {
                    return;
                }
                let mut ordered = roots.into_iter();
                for id in &mut full {
                    if original.contains(id) {
                        *id = ordered.next().expect("same number of roots");
                    }
                }
                self.store.save_terminal_order(*ws, &full).map(|()| {
                    for (position, id) in full.iter().enumerate() {
                        if let Some(entry) = self.terms.get_mut(id) {
                            entry.rec.sort = position as i64;
                        }
                    }
                    self.workspaces[self.active].terminals = full;
                })
            }
            (Row::Worktree(ws, parent, repo, a), Row::Worktree(_, _, _, b)) => {
                let Some(state) = self.active_ws().filter(|w| w.rec.id == *ws) else {
                    return;
                };
                if self.terminal_tree(state).parents.get(repo) != Some(parent) {
                    return;
                }
                let mut paths = self
                    .ordered_worktrees(*ws, repo)
                    .into_iter()
                    .map(|i| self.repos[repo][i].path.clone())
                    .collect();
                if !reposition(&mut paths, a, b, after) {
                    return;
                }
                self.store.save_worktree_order(*ws, repo, &paths).map(|()| {
                    self.reorder.worktrees.insert((*ws, repo.clone()), paths);
                })
            }
            (Row::Agent(ws, a), Row::Agent(_, b)) => {
                let Some(state) = self.active_ws().filter(|w| w.rec.id == *ws) else {
                    return;
                };
                let mut ids: Vec<_> = self
                    .ordered_agents(state)
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                if reposition(&mut ids, a, b, after) {
                    let order = self.reorder.agents.entry(*ws).or_default();
                    append_new(&mut ids, order.iter().copied());
                    *order = ids;
                }
                Ok(())
            }
            (Row::Port(ws, other, a), Row::Port(_, _, b)) => {
                let Some(state) = self.active_ws().filter(|w| w.rec.id == *ws) else {
                    return;
                };
                let mut keys = self
                    .ordered_ports(state, *other)
                    .into_iter()
                    .map(PortKey::from)
                    .collect();
                if reposition(&mut keys, a, b, after) {
                    self.reorder.ports.insert((*ws, *other), keys);
                }
                Ok(())
            }
            _ => return,
        };
        if let Err(error) = result {
            self.banner = Some((true, format!("Could not save order: {error}")));
        }
        cx.notify();
    }

    pub(super) fn reorder_workspace(
        &mut self,
        from: i64,
        to: i64,
        after: bool,
    ) -> anyhow::Result<()> {
        let mut ids: Vec<_> = self.workspaces.iter().map(|w| w.rec.id).collect();
        if !reposition(&mut ids, &from, &to, after) {
            return Ok(());
        }
        let active = self.active_ws().map(|w| w.rec.id);
        self.store.save_workspace_order(&ids)?;
        for ws in &mut self.workspaces {
            ws.rec.sort = rank(&ids, &ws.rec.id) as i64;
        }
        self.workspaces.sort_by_key(|w| w.rec.sort);
        self.active = self
            .workspaces
            .iter()
            .position(|w| Some(w.rec.id) == active)
            .unwrap_or(0);
        Ok(())
    }

    /// A manually sorted list keeps surviving rows in place and appends new
    /// discoveries, rather than letting scanner order reshuffle those rows.
    pub(super) fn remember_visible_sidebar_rows(&mut self) {
        let Some(ws) = self.active_ws() else {
            return;
        };
        let id = ws.rec.id;
        if self.reorder.agents.contains_key(&id) {
            let visible: Vec<_> = self
                .ws_agents(ws)
                .into_iter()
                .map(|(term, _)| term)
                .collect();
            let order = self.reorder.agents.get_mut(&id).unwrap();
            order.retain(|term| self.terms.contains_key(term));
            append_new(order, visible);
        }
        if self.reorder.ports.contains_key(&(id, false))
            || self.reorder.ports.contains_key(&(id, true))
        {
            let Some(ws) = self.active_ws() else {
                return;
            };
            let (mine, others) = self.ws_ports(ws);
            let lists =
                [mine, others].map(|rows| rows.into_iter().map(PortKey::from).collect::<Vec<_>>());
            for (other, visible) in [false, true].into_iter().zip(lists) {
                if let Some(order) = self.reorder.ports.get_mut(&(id, other)) {
                    append_new(order, visible);
                }
            }
        }
    }

    pub(super) fn ordered_agents<'a>(&'a self, ws: &WorkspaceState) -> Vec<(i64, &'a TermEntry)> {
        let mut entries = self.ws_agents(ws);
        if let Some(order) = self.reorder.agents.get(&ws.rec.id) {
            entries.sort_by_key(|(id, _)| rank(order, id));
        }
        entries
    }

    pub(super) fn ordered_ports<'a>(
        &'a self,
        ws: &WorkspaceState,
        other: bool,
    ) -> Vec<&'a PortInfo> {
        let (mine, others) = self.ws_ports(ws);
        let mut entries = if other { others } else { mine };
        if let Some(order) = self.reorder.ports.get(&(ws.rec.id, other)) {
            entries.sort_by_key(|p| rank(order, &PortKey::from(*p)));
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_before_or_after_without_swapping() {
        let mut items = vec![1, 2, 3, 4];
        assert!(reposition(&mut items, &1, &3, true));
        assert_eq!(items, [2, 3, 1, 4]);
        assert!(reposition(&mut items, &4, &3, false));
        assert_eq!(items, [2, 4, 3, 1]);
        assert!(!reposition(&mut items, &4, &3, false));
        assert!(!reposition(&mut items, &9, &3, false));
    }

    #[test]
    fn refreshed_rows_append_instead_of_reshuffling_survivors() {
        let mut order = vec![3, 1, 2];
        append_new(&mut order, [1, 2, 3, 6]);
        append_new(&mut order, [1, 2, 3, 4, 6]);
        assert_eq!(order, [3, 1, 2, 6, 4]);
    }

    #[test]
    fn rejects_different_workspaces_repositories_and_kinds() {
        assert!(!Row::Terminal(1, 2).sibling(&Row::Terminal(2, 3)));
        assert!(!Row::Agent(1, 2).sibling(&Row::Terminal(1, 3)));
        assert!(
            !Row::Worktree(1, 2, "/repo/a".into(), "/wt/a".into()).sibling(&Row::Worktree(
                1,
                2,
                "/repo/b".into(),
                "/wt/b".into()
            ))
        );
    }
}
