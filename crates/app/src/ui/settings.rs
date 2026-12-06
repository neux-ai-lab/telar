//! In-window settings: keeps the live workspace mounted behind the panel.
mod blur;

use super::*;
use crate::{
    input::{InputEvent, TextInput},
    settings::{self, GHOSTTY, WindowBlur},
};
use gpui::{
    Entity, FocusHandle, PathPromptOptions, ScrollStrategy, Subscription, UniformListScrollHandle,
    uniform_list,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Appearance,
    Agents,
}

struct ThemeChoice {
    id: String,
    name: String,
    group: &'static str,
    palette: Option<settings::Palette>,
}

pub struct SettingsPanel {
    section: Section,
    search: Entity<TextInput>,
    color: Entity<TextInput>,
    agent: Option<String>,
    agent_focus: Vec<FocusHandle>,
    agent_scroll: gpui::ScrollHandle,
    focus: FocusHandle,
    blur_focus: [FocusHandle; 2],
    blur_bounds: [blur::SliderBounds; 2],
    blur_preview: Option<(blur::Slider, u8)>,
    query: String,
    results: Rc<Vec<ThemeChoice>>,
    theme_index: usize,
    theme_scroll: UniformListScrollHandle,
    importing: bool,
    _subscriptions: Vec<Subscription>,
}

impl Telar {
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_panel.is_some() {
            self.close_settings(window, cx);
            return;
        }
        if self.modal.is_some() || self.show_hook_picker {
            return;
        }
        if self.show_commands {
            self.close_commands(window, cx);
        }
        self.workspace_menu = None;
        self.show_workspace_menu = false;
        self.show_color_menu = false;
        let focus = cx.focus_handle();
        let search = cx.new(|cx| TextInput::new("Search themes…", "", cx).with_tab_stop());
        let color = cx.new(|cx| TextInput::new("#RRGGBB", "", cx).with_tab_stop());
        let subscriptions = vec![
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PasteRequest => {}
                    InputEvent::Changed => this.settings_search_changed(cx),
                    InputEvent::Submit(_) => {
                        if let Some(id) = this
                            .settings_panel
                            .as_ref()
                            .and_then(|p| p.results.get(p.theme_index))
                            .map(|row| row.id.clone())
                        {
                            this.choose_theme(&id, window, cx);
                        }
                    }
                    InputEvent::Cancel => {}
                },
            ),
            cx.subscribe_in(&color, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Submit(text) = event {
                    this.save_agent_hex(text, cx);
                }
            }),
        ];
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx));
        self.settings_panel = Some(SettingsPanel {
            section: Section::Appearance,
            search,
            color,
            agent: None,
            agent_focus: self
                .registry
                .agents
                .iter()
                .map(|_| cx.focus_handle())
                .collect(),
            agent_scroll: gpui::ScrollHandle::new(),
            focus,
            blur_focus: std::array::from_fn(|_| cx.focus_handle().tab_index(0).tab_stop(true)),
            blur_bounds: Default::default(),
            blur_preview: None,
            query: String::new(),
            results: Rc::default(),
            theme_index: 0,
            theme_scroll: UniformListScrollHandle::new(),
            importing: false,
            _subscriptions: subscriptions,
        });
        self.rebuild_theme_results(false, cx);

        // Scan once per app session, off the UI thread. Closing and reopening the
        // overlay while a scan is running does not start another task.
        if self.local_warp_themes.is_none() && !self.local_warp_scan_pending {
            self.local_warp_scan_pending = true;
            let scan = cx.background_spawn(async { settings::local_warp() });
            cx.spawn(async move |this, cx| {
                let local = scan.await;
                let _ = this.update(cx, |this, cx| {
                    this.local_warp_themes = Some(local);
                    this.local_warp_scan_pending = false;
                    this.rebuild_theme_results(false, cx);
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn settings_search_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.settings_panel.as_mut() {
            let query = panel.search.read(cx).text().trim().to_lowercase();
            if query != panel.query {
                panel.query = query;
                self.rebuild_theme_results(true, cx);
            }
        }
    }

    fn rebuild_theme_results(&mut self, reset: bool, cx: &mut Context<Self>) {
        let Some(panel) = self.settings_panel.as_mut() else {
            return;
        };
        let matches = |group: &str, name: &str| {
            panel.query.is_empty()
                || group.to_lowercase().contains(&panel.query)
                || name.to_lowercase().contains(&panel.query)
        };
        let mut rows = Vec::new();
        if matches("Telar", "Current Ghostty") {
            rows.push(ThemeChoice {
                id: GHOSTTY.into(),
                name: "Current Ghostty".into(),
                group: "Telar",
                palette: None,
            });
        }
        for (group, themes) in [
            ("Classic", &self.theme_catalog[..settings::CLASSIC_COUNT]),
            ("Warp", &self.theme_catalog[settings::CLASSIC_COUNT..]),
            ("Imported", &self.appearance.imported),
            (
                "Local Warp",
                self.local_warp_themes.as_deref().unwrap_or(&[]),
            ),
        ] {
            rows.extend(
                themes
                    .iter()
                    .filter(|theme| matches(group, &theme.name))
                    .map(|theme| ThemeChoice {
                        id: theme.id.clone(),
                        name: theme.name.clone(),
                        group,
                        palette: Some(theme.palette.clone()),
                    }),
            );
        }
        if reset {
            panel.theme_index = 0;
            if !rows.is_empty() {
                panel.theme_scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        } else {
            panel.theme_index = panel
                .results
                .get(panel.theme_index)
                .and_then(|selected| rows.iter().position(|row| row.id == selected.id))
                .unwrap_or_default();
        }
        panel.results = Rc::new(rows);
        cx.notify();
    }

    fn settings_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.settings_panel.as_mut() else {
            return;
        };
        let key = &event.keystroke;
        if key.key == "tab"
            && !key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
        {
            if key.modifiers.shift {
                window.focus_prev();
            } else {
                window.focus_next();
            }
            if panel.section == Section::Agents
                && let Some(index) = panel
                    .agent_focus
                    .iter()
                    .position(|row| row.within_focused(window, cx))
            {
                panel.agent_scroll.scroll_to_item(index + 1);
            }
            cx.stop_propagation();
        } else if panel.section == Section::Appearance
            && panel.search.read(cx).is_focused(window)
            && !panel.search.read(cx).is_composing()
            && !key.modifiers.modified()
            && matches!(key.key.as_str(), "up" | "down" | "pageup" | "pagedown")
        {
            let shift = match key.key.as_str() {
                "up" => -1,
                "down" => 1,
                "pageup" => -10,
                _ => 10,
            };
            panel.theme_index = panel
                .theme_index
                .saturating_add_signed(shift)
                .min(panel.results.len().saturating_sub(1));
            if !panel.results.is_empty() {
                let strategy = if shift < 0 {
                    ScrollStrategy::Top
                } else {
                    ScrollStrategy::Bottom
                };
                panel
                    .theme_scroll
                    .scroll_to_item(panel.theme_index, strategy);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        if self.settings_panel.take().is_some() {
            self.focus_active_pane(window, cx);
            cx.notify();
        }
    }

    fn set_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        if let Some(panel) = self.settings_panel.as_mut() {
            panel.section = section;
            if section == Section::Appearance {
                window.focus(&gpui::Focusable::focus_handle(panel.search.read(cx), cx));
            }
            cx.notify();
        }
    }

    fn choose_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        let mut prefs = self.appearance.clone();
        if let Some(panel) = self.settings_panel.as_mut()
            && let Some(index) = panel.results.iter().position(|row| row.id == id)
        {
            panel.theme_index = index;
        }
        if id.starts_with("local:") {
            let Some(theme) = self
                .local_warp_themes
                .as_deref()
                .and_then(|themes| themes.iter().find(|t| t.id == id))
            else {
                return;
            };
            prefs.select(theme.clone());
        } else {
            if prefs.active == id && id != GHOSTTY {
                cx.notify();
                return;
            }
            prefs.active = id.into();
        }
        let catalog_changed = self.appearance.imported.len() != prefs.imported.len();
        self.apply_appearance(prefs, window, cx);
        if catalog_changed {
            self.rebuild_theme_results(false, cx);
        }
    }

    fn toggle_notification(&mut self, kind: NotifyKind, cx: &mut Context<Self>) {
        let mut prefs = self.appearance.clone();
        kind.flip(&mut prefs.notifications);
        self.save_appearance(prefs, cx);
    }

    fn choose_block_style(
        &mut self,
        style: telarterm_term::blocks::Style,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance.block_style == style {
            return;
        }
        let mut prefs = self.appearance.clone();
        prefs.block_style = style;
        if self.save_appearance(prefs, cx) {
            for entry in self.terms.values() {
                entry
                    .view
                    .update(cx, |view, cx| view.set_block_style(style, cx));
            }
        }
        window.refresh();
    }

    fn choose_window_blur(
        &mut self,
        blur: WindowBlur,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_blur_preview(window);
        if self.appearance.blur == blur {
            return;
        }
        let mut prefs = self.appearance.clone();
        prefs.blur = blur;
        self.apply_appearance(prefs, window, cx);
    }

    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        let Some(panel) = self.settings_panel.as_mut() else {
            return;
        };
        if panel.importing {
            return;
        }
        panel.importing = true;
        let search = panel.search.clone();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Warp Theme".into()),
        });
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = match paths.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        Some(
                            executor
                                .spawn(async move { settings::import_path(path) })
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(anyhow::anyhow!("Could not open the theme picker"))),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(panel) = this.settings_panel.as_mut().filter(|p| p.search == search)
                else {
                    return;
                };
                panel.importing = false;
                match result {
                    Some(Ok(theme)) => {
                        let mut prefs = this.appearance.clone();
                        prefs.select(theme);
                        this.apply_appearance(prefs, window, cx);
                        this.rebuild_theme_results(false, cx);
                    }
                    Some(Err(err)) => this.appearance_error = Some(format!("{err:#}")),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn edit_agent(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.color_for_agent(&id);
        if let Some(panel) = self.settings_panel.as_mut() {
            panel.agent = Some(id);
            panel
                .color
                .update(cx, |input, cx| input.set_text(&format!("#{value:06X}"), cx));
            window.focus(&gpui::Focusable::focus_handle(panel.color.read(cx), cx));
        }
        cx.notify();
    }

    fn save_agent_hex(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(id) = self.settings_panel.as_ref().and_then(|p| p.agent.clone()) else {
            return;
        };
        if let Some(value) = settings::color(text) {
            self.save_agent_color(&id, Some(value), cx);
        } else {
            self.appearance_error = Some("Enter a color in #RRGGBB format.".into());
            cx.notify();
        }
    }

    fn save_agent_color(&mut self, id: &str, color: Option<u32>, cx: &mut Context<Self>) {
        let mut prefs = self.appearance.clone();
        match color {
            Some(color) => {
                prefs.agents.insert(id.into(), color);
            }
            None => {
                prefs.agents.remove(id);
            }
        }
        if self.save_appearance(prefs, cx) {
            let value = self.color_for_agent(id);
            if let Some(panel) = self
                .settings_panel
                .as_ref()
                .filter(|p| p.agent.as_deref() == Some(id))
            {
                panel
                    .color
                    .update(cx, |input, cx| input.set_text(&format!("#{value:06X}"), cx));
            }
        }
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.settings_panel.as_ref()?;
        Some(
            div()
                .id("settings-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::modal_scrim())
                .child(
                    div()
                        .id("settings-panel")
                        .track_focus(&panel.focus)
                        .tab_group()
                        .capture_key_down(cx.listener(Self::settings_key))
                        .w(px(680.))
                        .max_w_full()
                        .h_full()
                        .max_h(px(660.))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .rounded(px(14.))
                        .border_1()
                        .border_color(theme::glass(0.16))
                        .bg(theme::overlay_surface())
                        .shadow_lg()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Settings"),
                                )
                                .child(
                                    settings_button("close-settings", "Done")
                                        .activate(cx, |this, w, cx| this.close_settings(w, cx)),
                                ),
                        )
                        .child(
                            div().flex().gap_2().children(
                                [
                                    ("Appearance", Section::Appearance),
                                    ("Agents", Section::Agents),
                                ]
                                .map(|(label, section)| {
                                    settings_button(label, label)
                                        .when(panel.section == section, |d| {
                                            d.border_color(c(ui::blue()))
                                        })
                                        .activate(cx, move |this, w, cx| {
                                            this.set_section(section, w, cx)
                                        })
                                }),
                            ),
                        )
                        .children(
                            self.appearance_error
                                .as_ref()
                                .map(|e| div().text_color(c(ui::red())).child(e.clone())),
                        )
                        .child(match panel.section {
                            Section::Appearance => self.render_theme_picker(panel, cx),
                            Section::Agents => self.render_agent_settings(panel, cx),
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_theme_picker(&self, panel: &SettingsPanel, cx: &mut Context<Self>) -> AnyElement {
        let results = panel.results.clone();
        let count = results.len();
        let scroll = panel.theme_scroll.clone();
        let list = uniform_list(
            "settings-themes",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let panel = this.settings_panel.as_ref();
                let cursor = panel
                    .filter(|p| p.search.read(cx).is_focused(window))
                    .map(|p| p.theme_index);
                range
                    .filter_map(|index| {
                        let row = results.get(index)?;
                        Some(this.theme_row(row, cursor == Some(index), cx))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .flex_1()
        .min_h_0();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().child("Command block style"))
                    .children(
                        [
                            ("Auto", telarterm_term::blocks::Style::Auto),
                            ("Lean", telarterm_term::blocks::Style::Lean),
                            ("Classic", telarterm_term::blocks::Style::Classic),
                            ("Rainbow", telarterm_term::blocks::Style::Rainbow),
                            ("Powerline", telarterm_term::blocks::Style::Powerline),
                            ("Starship", telarterm_term::blocks::Style::Starship),
                            (
                                "Powerlevel10k",
                                telarterm_term::blocks::Style::Powerlevel10k,
                            ),
                        ]
                        .map(|(label, style)| {
                            settings_button(label, label)
                                .when(self.appearance.block_style == style, |d| {
                                    d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .activate(cx, move |this, window, cx| {
                                    this.choose_block_style(style, window, cx)
                                })
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child("Notify when an agent"))
                    .children(
                        [
                            ("Finishes", NotifyKind::Done),
                            ("Needs input", NotifyKind::Waiting),
                            ("Fails", NotifyKind::Error),
                        ]
                        .map(|(label, kind)| {
                            let on = kind.get(self.appearance.notifications);
                            settings_button(
                                label,
                                &if on {
                                    format!("✓ {label}")
                                } else {
                                    label.to_string()
                                },
                            )
                            .when(on, |d| {
                                d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .activate(cx, move |this, _, cx| this.toggle_notification(kind, cx))
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child("Window blur"))
                    .children(
                        [
                            ("Follow theme", WindowBlur::FollowTheme),
                            ("Custom", WindowBlur::On),
                            ("Off", WindowBlur::Off),
                        ]
                        .map(|(label, blur)| {
                            settings_button(label, label)
                                .when(self.appearance.blur == blur, |d| {
                                    d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .activate(cx, move |this, w, cx| {
                                    this.choose_window_blur(blur, w, cx)
                                })
                        }),
                    ),
            )
            .when(self.appearance.blur == WindowBlur::On, |d| {
                d.child(self.render_window_slider(panel, blur::Slider::Opacity, cx))
                    .child(self.render_window_slider(panel, blur::Slider::Radius, cx))
                    .when(self.window_material.custom_failed(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .child("Custom radius unavailable; using system blur."),
                        )
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(theme::glass(0.08))
                            .child(panel.search.clone()),
                    )
                    .child(
                        settings_button(
                            "import-warp",
                            if panel.importing {
                                "Importing…"
                            } else {
                                "Import Warp Theme…"
                            },
                        )
                        .activate(cx, |this, w, cx| this.import_theme(w, cx)),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(c(ui::muted()))
                    .child("↑↓ Select · Enter Apply · Tab Next control"),
            )
            .when(count != 0, |d| d.child(list))
            .when(count == 0, |d| d.child("No matching themes"))
            .when(self.local_warp_scan_pending, |d| {
                d.child("Looking for local Warp themes…")
            })
            .into_any_element()
    }

    fn theme_row(
        &self,
        row: &ThemeChoice,
        highlighted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id.clone();
        let effective = (row.palette.is_none() && self.appearance.active == id)
            .then(|| settings::Palette::from_config(&self.config));
        let palette = row.palette.as_ref().or(effective.as_ref());
        div()
            .id(SharedString::from(id.clone()))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(36.))
            .rounded(px(7.))
            .cursor_pointer()
            .border_1()
            .border_color(c(ui::blue()).opacity(if highlighted { 0.7 } else { 0.0 }))
            .hover(|d| d.bg(theme::glass(0.08)))
            .when(self.appearance.active == id, |d| {
                d.bg(theme::glass(0.12)).child("✓")
            })
            .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
            .child(div().text_sm().text_color(c(ui::muted())).child(row.group))
            .children(palette.map(|p| {
                div().flex().gap_1().children(
                    [
                        Some(p.background),
                        Some(p.foreground),
                        p.ansi[1],
                        p.ansi[2],
                        p.ansi[4],
                    ]
                    .into_iter()
                    .flatten()
                    .map(swatch),
                )
            }))
            .on_click(cx.listener(move |this, _, w, cx| this.choose_theme(&id, w, cx)))
            .into_any_element()
    }

    fn render_agent_settings(&self, panel: &SettingsPanel, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("settings-agents")
            .track_scroll(&panel.agent_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Agent hooks"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(c(ui::muted()))
                    .child("Install, update, or remove Telar integrations for each coding agent."),
            )
            .children(
                telarterm_hooks::install::Agent::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, hook_agent)| {
                        let status = self.hooks_status.agents[index];
                        let status_text = match status {
                            telarterm_hooks::install::Status::NotInstalled => "Not installed",
                            telarterm_hooks::install::Status::Installed => "Installed",
                            telarterm_hooks::install::Status::UpdateAvailable => "Update available",
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded(px(8.))
                            .bg(theme::glass(0.05))
                            .child(div().flex_1().child(hook_agent.label()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(c(ui::muted()))
                                    .child(status_text),
                            )
                            .when(status != telarterm_hooks::install::Status::Installed, |d| {
                                let label = if status
                                    == telarterm_hooks::install::Status::UpdateAvailable
                                {
                                    "Update"
                                } else {
                                    "Install"
                                };
                                d.child(settings_button(("hook-install", index), label).activate(
                                    cx,
                                    move |this, w, cx| {
                                        this.confirm_agent_hook(hook_agent, false, w, cx)
                                    },
                                ))
                            })
                            .when(
                                status != telarterm_hooks::install::Status::NotInstalled,
                                |d| {
                                    d.child(
                                        settings_button(("hook-uninstall", index), "Uninstall")
                                            .activate(cx, move |this, w, cx| {
                                                this.uninstall_agent_hook(hook_agent, w, cx)
                                            }),
                                    )
                                },
                            )
                    }),
            )
            .child(div().h(px(1.)).my_1().bg(theme::glass(0.12)))
            .child(
                div()
                    .text_sm()
                    .text_color(c(ui::muted()))
                    .child("Agent colors identify a type across all workspaces."),
            )
            .children(
                self.registry
                    .agents
                    .iter()
                    .zip(&panel.agent_focus)
                    .map(|(agent, focus)| {
                        let id = agent.id.clone();
                        let edit_id = id.clone();
                        let reset_id = id.clone();
                        let value = self.color_for_agent(&id);
                        div()
                            .id(SharedString::from(format!("agent:{id}")))
                            .track_focus(focus)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_2()
                            .rounded(px(8.))
                            .bg(theme::glass(0.05))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(swatch(value))
                                    .child(div().flex_1().child(agent.name.clone()))
                                    .child(
                                        settings_button("edit", &format!("#{value:06X}")).activate(
                                            cx,
                                            move |this, w, cx| {
                                                this.edit_agent(edit_id.clone(), w, cx)
                                            },
                                        ),
                                    )
                                    .child(settings_button("reset", "Reset to default").activate(
                                        cx,
                                        move |this, _, cx| {
                                            this.save_agent_color(&reset_id, None, cx)
                                        },
                                    )),
                            )
                            .when(panel.agent.as_deref() == Some(&id), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(112.))
                                                .px_2()
                                                .py_1()
                                                .rounded(px(6.))
                                                .bg(theme::glass(0.12))
                                                .child(panel.color.clone()),
                                        )
                                        .child(settings_button("apply", "Apply").activate(
                                            cx,
                                            |this, _, cx| {
                                                if let Some(panel) = &this.settings_panel {
                                                    let text =
                                                        panel.color.read(cx).text().to_owned();
                                                    this.save_agent_hex(&text, cx);
                                                }
                                            },
                                        ))
                                        .children(ui::WS_COLORS.into_iter().map(
                                            |(value, name)| {
                                                let id = id.clone();
                                                div()
                                                    .id(name)
                                                    .p_1()
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(c(ui::blue()).opacity(0.0))
                                                    .tab_index(0)
                                                    .focus(|s| s.border_color(c(ui::blue())))
                                                    .cursor_pointer()
                                                    .child(swatch(value))
                                                    .activate(cx, move |this, _, cx| {
                                                        this.save_agent_color(&id, Some(value), cx)
                                                    })
                                            },
                                        )),
                                )
                            })
                    }),
            )
            .into_any_element()
    }
}

fn swatch(color: u32) -> Div {
    div()
        .size(px(14.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::glass(0.2))
        .bg(c(color))
}

fn settings_button(id: impl Into<ElementId>, label: &str) -> Stateful<Div> {
    button(id, label)
        .tab_index(0)
        .focus(|s| s.border_color(c(ui::blue())).bg(theme::glass(0.15)))
}

trait SettingsActivation {
    fn activate(
        self,
        cx: &Context<Telar>,
        action: impl Fn(&mut Telar, &mut Window, &mut Context<Telar>) + 'static,
    ) -> Self;
}

impl SettingsActivation for Stateful<Div> {
    fn activate(
        self,
        cx: &Context<Telar>,
        action: impl Fn(&mut Telar, &mut Window, &mut Context<Telar>) + 'static,
    ) -> Self {
        let action = Rc::new(action);
        let mouse = action.clone();
        self.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            // Handle keyboard activation on key-down; GPUI also offers a
            // synthetic keyboard click on key-up, which we intentionally ignore.
            if matches!(event, ClickEvent::Mouse(_)) {
                mouse(this, window, cx);
            }
        }))
        .on_key_down(
            cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    cx.stop_propagation();
                    if !event.is_held {
                        action(this, window, cx);
                    }
                }
            }),
        )
    }
}

#[derive(Clone, Copy)]
enum NotifyKind {
    Done,
    Waiting,
    Error,
}

impl NotifyKind {
    fn get(self, prefs: crate::settings::NotifyPrefs) -> bool {
        match self {
            Self::Done => prefs.done,
            Self::Waiting => prefs.waiting,
            Self::Error => prefs.error,
        }
    }

    fn flip(self, prefs: &mut crate::settings::NotifyPrefs) {
        match self {
            Self::Done => prefs.done = !prefs.done,
            Self::Waiting => prefs.waiting = !prefs.waiting,
            Self::Error => prefs.error = !prefs.error,
        }
    }
}
