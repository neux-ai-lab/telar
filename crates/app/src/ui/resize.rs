//! Dragging the gaps between pieces to size the panels and the file viewer.
//! Sizes are saved when the drag ends; double-clicking a gap restores its own.
use std::cell::Cell;

use telarterm_workspace::Store;

use super::*;

/// Narrowest a side panel gets.
const PANEL_MIN: f32 = 200.;
/// Most of the window one side panel takes, so the middle always has room.
const PANEL_MAX_SHARE: f32 = 0.35;
/// Least of the middle that the viewer and the terminals each keep.
const VIEWER_MIN_SHARE: f32 = 0.2;

/// A gap that can be dragged, by what it sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    /// The left sidebar, of a workspace and of Home alike.
    Sidebar,
    RightPanel,
    /// Between the terminals and the file.
    Viewer,
}

impl Edge {
    const fn key(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar_width",
            Self::RightPanel => "right_panel_width",
            Self::Viewer => "viewer_share",
        }
    }

    const fn default_size(self) -> f32 {
        match self {
            Self::Sidebar => 272.,
            Self::RightPanel => 280.,
            Self::Viewer => 0.6,
        }
    }
}

/// What is being dragged, for GPUI: it draws nothing at the pointer.
struct ResizeDrag(Edge);

impl Render for ResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Sizes the user gave the panels: two widths, and the viewer's share.
pub(crate) struct PanelSizes {
    sidebar: f32,
    right_panel: f32,
    viewer: f32,
    /// Gap under the pointer's drag, whose size is not saved yet.
    dragging: Cell<Option<Edge>>,
}

impl PanelSizes {
    pub(crate) fn load(store: &Store) -> Self {
        let read = |edge: Edge| {
            store
                .get(edge.key())
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|size| size.is_finite() && *size > 0.)
                .unwrap_or(edge.default_size())
        };
        Self {
            sidebar: read(Edge::Sidebar),
            right_panel: read(Edge::RightPanel),
            viewer: read(Edge::Viewer),
            dragging: Cell::new(None),
        }
    }

    fn get(&self, edge: Edge) -> f32 {
        match edge {
            Edge::Sidebar => self.sidebar,
            Edge::RightPanel => self.right_panel,
            Edge::Viewer => self.viewer,
        }
    }

    fn set(&mut self, edge: Edge, size: f32) {
        match edge {
            Edge::Sidebar => self.sidebar = size,
            Edge::RightPanel => self.right_panel = size,
            Edge::Viewer => self.viewer = size,
        }
    }
}

/// `size` within what `edge` allows in a row `available` wide.
fn fit(edge: Edge, size: f32, available: f32) -> f32 {
    match edge {
        Edge::Viewer => size.clamp(VIEWER_MIN_SHARE, 1. - VIEWER_MIN_SHARE),
        _ => size.clamp(PANEL_MIN, (available * PANEL_MAX_SHARE).max(PANEL_MIN)),
    }
}

/// Size that puts the middle of `edge`'s gap at `x`, in a row going from `left`
/// to `right`. The row of the panels has a gap of its own at each end.
fn size_at(edge: Edge, x: f32, left: f32, right: f32) -> f32 {
    let size = match edge {
        Edge::Sidebar => x - left - theme::GAP * 1.5,
        Edge::RightPanel => right - x - theme::GAP * 1.5,
        Edge::Viewer => (right - x) / (right - left).max(1.),
    };
    fit(edge, size, right - left)
}

impl Telar {
    /// Width of a side panel in this window. A narrow window shrinks it without
    /// forgetting what the user chose.
    pub(super) fn panel_width(&self, edge: Edge, window: &Window) -> f32 {
        fit(
            edge,
            self.panel_sizes.get(edge),
            window.viewport_size().width.into(),
        )
    }

    /// Part of the middle the viewer takes beside the terminals.
    pub(super) fn viewer_share(&self) -> f32 {
        fit(Edge::Viewer, self.panel_sizes.get(Edge::Viewer), 1.)
    }

    /// The handle over the gap between two pieces. It adds no width: negative
    /// margins lay it over the gap its row already leaves.
    pub(super) fn resize_handle(&self, edge: Edge, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.panel_sizes.dragging.get() == Some(edge);
        div()
            .id(edge.key())
            .debug_selector(move || edge.key().into())
            .group("resize-handle")
            .flex()
            .flex_shrink_0()
            .justify_center()
            .w(px(theme::GAP))
            .mx(px(-theme::GAP))
            .h_full()
            .py(px(theme::PIECE_RADIUS))
            .cursor_col_resize()
            .child(
                div()
                    .w(px(2.))
                    .h_full()
                    .rounded_full()
                    .when(active, |d| d.bg(c(ui::blue())))
                    .group_hover("resize-handle", |s| s.bg(theme::glass(0.3))),
            )
            .on_drag(ResizeDrag(edge), |drag, _, _, cx| {
                cx.new(|_| ResizeDrag(drag.0))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.panel_sizes.set(edge, edge.default_size());
                    this.save_panel_size(edge, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_resize(cx)),
            )
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(edge) = self.panel_sizes.dragging.take() {
            self.save_panel_size(edge, cx);
        }
    }

    fn save_panel_size(&mut self, edge: Edge, cx: &mut Context<Self>) {
        let size = self.panel_sizes.get(edge).to_string();
        if let Err(err) = self.store.set(edge.key(), &size) {
            self.banner = Some((true, format!("Could not save panel size: {err}")));
        }
        cx.notify();
    }
}

/// Makes `row` follow the drags of the handles in it, listed in `edges`.
pub(super) fn resizes<E: InteractiveElement>(
    row: E,
    edges: &'static [Edge],
    cx: &mut Context<Telar>,
) -> E {
    row.on_drag_move(cx.listener(
        move |this, event: &gpui::DragMoveEvent<ResizeDrag>, _, cx| {
            let edge = event.drag(cx).0;
            if !edges.contains(&edge) {
                return;
            }
            let size = size_at(
                edge,
                event.event.position.x.into(),
                event.bounds.left().into(),
                event.bounds.right().into(),
            );
            this.panel_sizes.dragging.set(Some(edge));
            this.panel_sizes.set(edge, size);
            cx.notify();
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, point, size};

    #[test]
    fn sizes_follow_the_pointer_within_limits() {
        assert_eq!(size_at(Edge::Sidebar, 312., 0., 1440.), 300.);
        assert_eq!(size_at(Edge::RightPanel, 1128., 0., 1440.), 300.);
        assert_eq!(size_at(Edge::Viewer, 300., 0., 1000.), 0.7);
        assert_eq!(size_at(Edge::Sidebar, 10., 0., 1440.), PANEL_MIN);
        assert_eq!(size_at(Edge::Sidebar, 1400., 0., 1000.), 350.);
        assert_eq!(size_at(Edge::Viewer, 999., 0., 1000.), VIEWER_MIN_SHARE);
        assert_eq!(size_at(Edge::Viewer, 1., 0., 1000.), 1. - VIEWER_MIN_SHARE);
    }

    /// A real Telar window over a throwaway data directory.
    fn test_window(
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        gpui::Entity<Telar>,
        &mut gpui::VisualTestContext,
    ) {
        let dir = tempfile::Builder::new()
            .prefix("telar-")
            .tempdir_in("/tmp")
            .unwrap();
        let startup = crate::startup::Startup::prepare(
            &dir.path().join("test.db"),
            &dir.path().join("test.sock"),
        )
        .unwrap();
        startup.store.set("shell_integration", "false").unwrap();
        let onboarded = crate::settings::Preferences {
            onboarded: true,
            ..Default::default()
        };
        onboarded.save(&startup.store).unwrap();
        cx.update(|cx| {
            cx.bind_keys([gpui::KeyBinding::new("cmd-shift-j", ToggleFullEditor, None)])
        });
        let (telar, cx) = cx.add_window_view(|window, cx| {
            Telar::new(telarterm_config::Config::default(), startup, window, cx)
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        (dir, telar, cx)
    }

    /// The real window: drag the sidebar's gap, reset it, and read a file full
    /// size and back.
    #[gpui::test]
    fn drags_a_panel_and_opens_a_file_full_size(cx: &mut TestAppContext) {
        let (dir, telar, cx) = test_window(cx);

        let handle = cx.debug_bounds("sidebar_width").unwrap();
        assert_eq!(handle.left(), px(theme::GAP + 272.));
        assert_eq!(handle.size.width, px(theme::GAP));
        let y = handle.center().y;
        cx.simulate_mouse_down(handle.center(), MouseButton::Left, Modifiers::none());
        for x in [300., 320., 352.] {
            cx.simulate_mouse_move(point(px(x), y), MouseButton::Left, Modifiers::none());
        }
        cx.simulate_mouse_up(point(px(352.), y), MouseButton::Left, Modifiers::none());
        let saved = |cx: &mut gpui::VisualTestContext| {
            telar.read_with(cx, |t, _| t.store.get("sidebar_width"))
        };
        assert_eq!(saved(cx).as_deref(), Some("340"));
        let handle = cx.debug_bounds("sidebar_width").unwrap();
        assert_eq!(handle.left(), px(theme::GAP + 340.));

        let file = dir.path().join("a.md");
        std::fs::write(&file, "# Hi\n").unwrap();
        telar.update(cx, |t, cx| t.open_file(file, cx));
        cx.run_until_parked();
        let beside = cx.debug_bounds("viewer").unwrap();
        cx.simulate_keystrokes("cmd-shift-j");
        assert!(telar.read_with(cx, |t, _| t.editor_full()));
        let full = cx.debug_bounds("viewer").unwrap();
        assert!(full.left() < beside.left() && full.right() == beside.right());
        assert_eq!(full.left(), px(theme::GAP * 2. + 340.), "all the middle");
        // Shortcuts still arrive with no terminal on screen, and so does Esc.
        cx.simulate_keystrokes("cmd-shift-j");
        assert!(!telar.read_with(cx, |t, _| t.editor_full()));
        cx.simulate_keystrokes("cmd-shift-j escape");
        assert!(telar.read_with(cx, |t, _| t.editor_open() && !t.editor_full()));
    }

    #[gpui::test]
    fn simple_mode_hides_files_and_brings_them_back(cx: &mut TestAppContext) {
        let (dir, telar, cx) = test_window(cx);
        let file = dir.path().join("a.md");
        std::fs::write(&file, "# Hi\n").unwrap();
        telar.update(cx, |t, cx| {
            t.show_panel_tab(crate::app::files::PanelTab::Files, cx);
            t.open_file(file.clone(), cx);
        });
        cx.simulate_keystrokes("cmd-shift-j");
        let toggle = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| telar.update(cx, |t, cx| t.toggle_simple_mode(window, cx)));
            cx.run_until_parked();
        };
        let shown = |cx: &mut gpui::VisualTestContext| {
            telar.read_with(cx, |t, _| {
                let files = t.shown_panel_tab() == crate::app::files::PanelTab::Files;
                (t.editor_open(), files, t.lists_changes())
            })
        };
        assert_eq!(shown(cx), (true, true, true));
        toggle(cx);
        assert_eq!(shown(cx), (false, false, false));
        // Neither the shortcut nor a link to a file brings the viewer in.
        cx.simulate_keystrokes("cmd-shift-j");
        telar.update(cx, |t, cx| t.open_file(file, cx));
        assert_eq!(shown(cx), (false, false, false));
        let saved = telar.read_with(cx, |t, _| {
            crate::settings::Preferences::load(&t.store).0.simple_mode
        });
        assert!(saved);
        toggle(cx);
        assert_eq!(shown(cx), (true, true, true));
        assert!(!telar.read_with(cx, |t, _| t.editor_full()));
    }
}
