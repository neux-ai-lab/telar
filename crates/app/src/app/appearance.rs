use super::*;
use crate::{settings::Preferences, theme};
impl Telar {
    /// Makes `prefs` the current appearance without saving it.
    fn adopt_appearance(&mut self, prefs: Preferences, cx: &mut Context<Self>) {
        self.appearance = prefs;
        self.style = std::sync::Arc::new(TermStyle {
            background_opacity: 0.0,
            block_style: self.appearance.block_style,
            highlight_commands: self.appearance.highlight_commands,
            ..TermStyle::from_config(&self.config)
        });
        self.appearance_error = None;
        cx.notify();
    }

    pub(crate) fn save_appearance(&mut self, prefs: Preferences, cx: &mut Context<Self>) -> bool {
        match prefs.save(&self.store) {
            Ok(()) => {
                self.adopt_appearance(prefs, cx);
                true
            }
            Err(err) => {
                self.appearance_error = Some(format!("Could not save appearance: {err}"));
                cx.notify();
                false
            }
        }
    }

    pub(crate) fn apply_appearance(
        &mut self,
        prefs: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.save_appearance(prefs, cx) {
            self.refresh_appearance(window, cx);
        }
    }

    /// Shows `prefs` everywhere (theme, blocks, window material) without
    /// saving them: pickers preview with it and restore or save afterwards.
    pub(crate) fn preview_appearance(
        &mut self,
        prefs: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.adopt_appearance(prefs, cx);
        self.refresh_appearance(window, cx);
    }

    /// "Focus mode" of Settings. Only hides: open files, the panel's tab and the
    /// other settings come back as they were when it is turned off.
    pub(crate) fn toggle_focus_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_focus_mode(!self.appearance.focus_mode, window, cx);
    }

    pub(crate) fn set_focus_mode(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.focus_mode == on {
            return;
        }
        let mut prefs = self.appearance.clone();
        prefs.focus_mode = on;
        if self.save_appearance(prefs, cx) {
            self.editor.full = false;
            // Its field may hold the keyboard, and is about to be hidden.
            self.files.finder = None;
            self.rebuild_file_rows(cx);
            self.refresh_changes(true, cx);
            if self.onboarding.is_none() {
                self.focus_active_pane(window, cx);
            }
        }
    }

    fn refresh_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let effective = self
            .appearance
            .resolve(&self.appearance_baseline, &self.theme_catalog);
        self.window_material.update(
            window,
            self.appearance.blur,
            self.appearance.blur_radius,
            effective.config.background_opacity,
        );
        theme::set(&effective.config, effective.is_default, effective.accent);
        let palette_changed = crate::settings::Palette::from_config(&self.config)
            != crate::settings::Palette::from_config(&effective.config);
        self.appearance_error = effective.error;
        self.config = effective.config;
        if palette_changed {
            self.style = std::sync::Arc::new(TermStyle {
                background_opacity: 0.0,
                block_style: self.appearance.block_style,
                highlight_commands: self.appearance.highlight_commands,
                ..TermStyle::from_config(&self.config)
            });
            for entry in self.terms.values() {
                let palette = self.style.palette.clone();
                entry
                    .view
                    .update(cx, |view, cx| view.set_palette(palette, cx));
            }
        }
        for entry in self.terms.values() {
            let style = self.appearance.block_style;
            let highlight = self.appearance.highlight_commands;
            entry
                .view
                .update(cx, |view, cx| view.set_block_style(style, highlight, cx));
        }
        self.refresh_composer_colors(cx);
        window.refresh();
        cx.notify();
    }
}
