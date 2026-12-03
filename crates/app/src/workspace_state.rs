//! Pure workspace layout invariants, independent of GPUI entity lifetimes.
use crate::theme;
use telarterm_workspace::WorkspaceRecord;

pub const MAX_PANES: usize = 3;

/// A named group of terminals. Repos/worktrees are derived from the terminals' cwd.
pub struct WorkspaceState {
    pub rec: WorkspaceRecord,
    /// Terminal ids in tab order.
    pub terminals: Vec<i64>,
    /// Visible panes (terminal ids), left to right.
    pub panes: Vec<i64>,
    pub focused_pane: usize,
    pub loaded: bool,
}

impl WorkspaceState {
    pub fn accent(&self) -> u32 {
        theme::p().accents[(self.rec.id as usize) % theme::p().accents.len()]
    }

    pub fn active_terminal(&self) -> Option<i64> {
        self.panes.get(self.focused_pane).copied()
    }
}

impl WorkspaceState {
    pub fn restore_layout(&mut self) {
        let active = self.rec.panes.get(self.rec.focused_pane).copied();
        let mut panes = Vec::new();
        for id in &self.rec.panes {
            if self.terminals.contains(id) && !panes.contains(id) && panes.len() < MAX_PANES {
                panes.push(*id);
            }
        }
        if panes.is_empty() {
            panes.extend(self.terminals.first().copied());
        }
        self.focused_pane = active
            .and_then(|id| panes.iter().position(|p| *p == id))
            .unwrap_or(0);
        self.panes = panes;
    }

    pub fn remove_terminal(&mut self, id: i64) {
        if !self.terminals.contains(&id) {
            return;
        }
        self.terminals.retain(|t| *t != id);
        if let Some(pane) = self.panes.iter().position(|p| *p == id) {
            if let Some(replacement) = self
                .terminals
                .iter()
                .find(|t| !self.panes.contains(t))
                .copied()
            {
                self.panes[pane] = replacement;
            } else {
                self.remove_pane(pane);
            }
        }
    }

    pub fn hide_pane(&mut self, pane: usize) -> bool {
        if self.panes.len() <= 1 || pane >= self.panes.len() {
            return false;
        }
        self.remove_pane(pane);
        true
    }

    fn remove_pane(&mut self, pane: usize) {
        self.panes.remove(pane);
        if pane < self.focused_pane {
            self.focused_pane -= 1;
        }
        self.focused_pane = self.focused_pane.min(self.panes.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> WorkspaceState {
        WorkspaceState {
            rec: WorkspaceRecord {
                id: 1,
                name: "Main".into(),
                sort: 0,
                closed: false,
                panes: vec![1, 2, 3],
                focused_pane: 1,
            },
            terminals: vec![1, 2, 3],
            panes: vec![1, 2, 3],
            focused_pane: 1,
            loaded: true,
        }
    }

    #[test]
    fn closing_a_pane_to_the_left_preserves_the_target() {
        let mut ws = state();
        ws.remove_terminal(1);
        assert_eq!(ws.active_terminal(), Some(2));
        assert_eq!(ws.panes, [2, 3]);
        assert!(ws.hide_pane(1));
        assert_eq!(ws.active_terminal(), Some(2));
        assert!(!ws.hide_pane(0));
    }

    #[test]
    fn closing_a_visible_terminal_uses_a_hidden_one() {
        let mut ws = state();
        ws.terminals.push(4);
        ws.remove_terminal(2);
        assert_eq!(ws.panes, [1, 4, 3]);
        assert_eq!(ws.active_terminal(), Some(4));
    }

    #[test]
    fn restore_deduplicates_bounds_and_preserves_focused_terminal() {
        let mut ws = state();
        ws.terminals.push(4);
        ws.rec.panes = vec![99, 1, 1, 2, 3, 4];
        ws.rec.focused_pane = 3;
        ws.restore_layout();
        assert_eq!(ws.panes, [1, 2, 3]);
        assert_eq!(ws.active_terminal(), Some(2));
        ws.rec.panes = vec![99];
        ws.restore_layout();
        assert_eq!(ws.panes, [1]);
        ws.terminals.clear();
        ws.restore_layout();
        assert_eq!(ws.active_terminal(), None);
    }
}
