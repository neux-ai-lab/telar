//! A real Telar window for tests, without a PTY on screen or user data.
use gpui::{TestAppContext, size};

use super::*;

/// A real Telar window over a throwaway data directory.
pub(super) fn open(
    prefs: crate::settings::Preferences,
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
    prefs.save(&startup.store).unwrap();
    cx.update(|cx| cx.bind_keys([gpui::KeyBinding::new("cmd-shift-j", ToggleFullEditor, None)]));
    let (telar, cx) = cx.add_window_view(|window, cx| {
        Telar::new(telarterm_config::Config::default(), startup, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    (dir, telar, cx)
}

/// The window of someone with no tour or news left to see.
pub(super) fn toured(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<Telar>,
    &mut gpui::VisualTestContext,
) {
    let prefs = crate::settings::Preferences {
        onboarded: true,
        seen_features: onboarding::feature_keys().collect(),
        ..Default::default()
    };
    open(prefs, cx)
}
