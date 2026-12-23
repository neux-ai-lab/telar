//! How the workspace tabs share the top bar when they do not all fit: long names
//! are cut first, and when even that is not enough the grouped selector stands
//! in for them. No tab is ever left half outside the bar.
use super::*;

/// Longest name a tab shows, however much room there is.
const NAME_MAX: f32 = 220.;
/// Shortest cut of a name still worth reading: about five letters.
const NAME_MIN: f32 = 44.;
/// A tab without its name: padding, marker and the gap after it, and the gap
/// to the next tab.
const TAB_REST: f32 = 24. + 13. + 8. + 4.;
/// The toolbar without tabs, Commands and the Home label: the traffic lights,
/// the round buttons, the gaps, and some empty bar to drag the window by.
const BAR_REST: f32 = 484. + 40.;
/// Commands without its texts, and as an icon alone.
const COMMANDS_REST: f32 = 58.;
const COMMANDS_ICON: f32 = 30.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TabFit {
    /// Widest a tab's name may be; `None` when the tabs do not fit at all.
    pub name_max: Option<f32>,
    /// Commands gives up its label to leave the tabs more room.
    pub compact: bool,
}

/// Whether a tab with this limit could be showing less than its whole name.
/// Goes by a generous width per letter, to not measure the text again.
pub(super) fn may_cut(name: &str, name_max: f32) -> bool {
    name.chars().count() as f32 * 9. > name_max
}

/// The largest width that, as the limit of every name, fits them in `room`.
/// Short names keep their size: only the longest ones give way.
fn name_limit(names: &[f32], room: f32) -> Option<f32> {
    let mut sorted: Vec<f32> = names.iter().map(|name| name.min(NAME_MAX)).collect();
    sorted.sort_by(f32::total_cmp);
    let mut left = room;
    for (i, name) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - i) as f32;
        if *name > share {
            return (share >= NAME_MIN).then_some(share.floor());
        }
        left -= name;
    }
    (left >= 0.).then_some(NAME_MAX)
}

/// `names` are text widths, `rest` what the tabs and the bar need besides them.
fn fit(names: &[f32], window: f32, rest: f32, commands: f32) -> TabFit {
    let whole = name_limit(names, window - rest - commands);
    if whole == Some(NAME_MAX) {
        return TabFit {
            name_max: whole,
            compact: false,
        };
    }
    TabFit {
        name_max: name_limit(names, window - rest - COMMANDS_ICON),
        compact: true,
    }
}

impl Telar {
    /// Measures the tabs against this window. GPUI caches shaped text, so doing
    /// it on every frame costs a lookup per name.
    pub(super) fn tab_fit(&self, window: &Window) -> TabFit {
        let width = |text: &str, size: f32| -> f32 {
            let run = window.text_style().to_run(text.len());
            let text = SharedString::from(text.replace('\n', " "));
            window
                .text_system()
                .shape_line(text, px(size), &[run], None)
                .width
                .into()
        };
        let mut rest = BAR_REST + width("Home", 13.);
        // The grouped selector takes one tab's room, whatever is open.
        let shown = if self.tabs_grouped {
            self.active_ws().into_iter().collect::<Vec<_>>()
        } else {
            self.workspaces.iter().collect()
        };
        let names: Vec<f32> = shown
            .into_iter()
            .map(|ws| {
                rest += TAB_REST;
                if let Some(word) = self.ws_attention_word(ws) {
                    rest += 8. + width(word, 11.);
                }
                width(&ws.rec.name, 13.).ceil() + 1.
            })
            .collect();
        let commands = COMMANDS_REST + width("Commands", 13.) + width("⌘⇧P", 11.);
        fit(&names, window.viewport_size().width.into(), rest, commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, size};

    #[test]
    fn only_long_names_give_way_until_nothing_fits() {
        assert_eq!(name_limit(&[40., 60.], 100.), Some(NAME_MAX));
        assert_eq!(name_limit(&[40., 100., 100.], 200.), Some(80.));
        assert_eq!(name_limit(&[100., 100.], 80.), None, "too short to read");
        assert_eq!(name_limit(&[30., 30.], 50.), None);
        assert_eq!(name_limit(&[], 10.), Some(NAME_MAX));
        assert_eq!(name_limit(&[900.], 300.), Some(NAME_MAX));
    }

    #[test]
    fn commands_shrinks_before_the_names() {
        let roomy = fit(&[60., 60.], 1000., 500., 150.);
        assert_eq!((roomy.name_max, roomy.compact), (Some(NAME_MAX), false));
        let tight = fit(&[60., 60.], 700., 500., 150.);
        assert_eq!((tight.name_max, tight.compact), (Some(NAME_MAX), true));
        let tighter = fit(&[60., 60.], 640., 500., 150.);
        assert_eq!((tighter.name_max, tighter.compact), (Some(55.), true));
    }

    /// The real bar at the smallest window, adding workspaces one by one.
    #[gpui::test]
    fn the_bar_never_overflows(cx: &mut TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        telar.update(cx, |t, cx| t.set_tabs_grouped(false, cx));
        cx.simulate_resize(size(px(960.), px(560.)));
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..12 {
            cx.run_until_parked();
            let fit = cx.update(|window, cx| telar.read(cx).tab_fit(window));
            seen.insert(fit.name_max.is_some());
            let tabs = cx.debug_bounds("ws-tabs").unwrap();
            let end = cx.debug_bounds("new-workspace").unwrap();
            assert!(end.right() <= tabs.right() + px(0.5), "{i}: {fit:?}");
            let settings = cx.debug_bounds("toolbar-settings").unwrap();
            assert!(settings.right() <= px(960.), "{i}: {fit:?}");
            telar.update(cx, |t, cx| {
                let rec = t.store.add_workspace(&format!("Workspace {i}")).unwrap();
                t.workspaces.push(WorkspaceState {
                    rec,
                    terminals: vec![],
                    panes: vec![],
                    focused_pane: 0,
                    loaded: true,
                });
                cx.notify();
            });
        }
        assert_eq!(seen.len(), 2, "went from tabs to the selector");
        assert!(!telar.read_with(cx, |t, _| t.tabs_grouped), "not saved");
    }
}
