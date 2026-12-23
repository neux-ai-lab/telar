//! In-window settings: keeps the live workspace mounted behind the panel.
mod blur;
mod picker;

use super::*;
use crate::{
    input::{InputEvent, TextInput},
    settings::{self, GHOSTTY, WindowBlur},
};
use gpui::{
    Entity, FocusHandle, PathPromptOptions, ScrollStrategy, Subscription, UniformListScrollHandle,
    uniform_list,
};
use picker::{BLUR_CHOICES, Picker, PickerKind};
use std::rc::Rc;
use telarterm_term::blocks::Style as BlockStyle;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Appearance,
    Agents,
}

pub struct SettingsPanel {
    section: Section,
    color: Entity<TextInput>,
    agent: Option<String>,
    agent_focus: Vec<FocusHandle>,
    agent_scroll: gpui::ScrollHandle,
    focus: FocusHandle,
    blur_focus: [FocusHandle; 2],
    blur_bounds: [blur::SliderBounds; 2],
    blur_preview: Option<(blur::Slider, u8)>,
    importing: bool,
    /// Theme, command block or blur picker, shown instead of the panel.
    picker: Option<Picker>,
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
        let color = cx.new(|cx| TextInput::new("#RRGGBB", "", cx).with_tab_stop());
        let subscriptions =
            vec![
                cx.subscribe_in(&color, window, |this, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit(text) = event {
                        this.save_agent_hex(text, cx);
                    }
                }),
            ];
        window.focus(&focus);
        self.settings_panel = Some(SettingsPanel {
            section: Section::Appearance,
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
            importing: false,
            picker: None,
            _subscriptions: subscriptions,
        });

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
                    this.rebuild_picker_items(false, cx);
                });
            })
            .detach();
        }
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
        }
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Esc in a picker only leaves the picker, restoring what it previewed.
        if self.picker_open() {
            self.cancel_picker(window, cx);
            return;
        }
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
            window.focus(&panel.focus);
            cx.notify();
        }
    }

    fn toggle_notification(&mut self, kind: NotifyKind, cx: &mut Context<Self>) {
        let mut prefs = self.appearance.clone();
        kind.flip(&mut prefs.notifications);
        self.save_appearance(prefs, cx);
    }

    pub(crate) fn toggle_quiet_mode(&mut self, cx: &mut Context<Self>) {
        let mut prefs = self.appearance.clone();
        prefs.notifications.quiet = !prefs.notifications.quiet;
        self.save_appearance(prefs, cx);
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
        let focus = panel.focus.clone();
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
                let Some(panel) = this.settings_panel.as_mut().filter(|p| p.focus == focus) else {
                    return;
                };
                panel.importing = false;
                match result {
                    Some(Ok(theme)) => {
                        let mut prefs = this.appearance.clone();
                        prefs.select(theme);
                        this.apply_appearance(prefs, window, cx);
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

    pub(super) fn save_agent_color(
        &mut self,
        id: &str,
        color: Option<u32>,
        cx: &mut Context<Self>,
    ) {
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
        if let Some(picker) = &panel.picker {
            return Some(self.render_picker(panel, picker, cx));
        }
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
                            Section::Appearance => self.render_appearance(panel, cx),
                            Section::Agents => self.render_agent_settings(panel, cx),
                        }),
                )
                .into_any_element(),
        )
    }

    /// Name of the active theme, as the theme picker lists it.
    fn current_theme_name(&self) -> String {
        if self.appearance.active == GHOSTTY {
            return settings::DEFAULT_THEME_NAME.into();
        }
        self.theme_catalog
            .iter()
            .chain(&self.appearance.imported)
            .chain(self.local_warp_themes.iter().flatten())
            .find(|theme| theme.id == self.appearance.active)
            .map(|theme| theme.name.clone())
            .unwrap_or_else(|| self.appearance.active.clone())
    }

    /// `label ········ value [Change]`: opens the palette picker for `kind`.
    fn picker_row(
        &self,
        label: &str,
        value: String,
        kind: PickerKind,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(32.))
            .child(div().child(label.to_string()))
            .child(
                div()
                    .flex_1()
                    .mx_2()
                    .h(px(1.))
                    .border_b_1()
                    .border_dashed()
                    .border_color(theme::glass(0.14)),
            )
            .child(
                div()
                    .max_w(px(220.))
                    .truncate()
                    .text_color(c(ui::muted()))
                    .child(value),
            )
            .child(
                settings_button(SharedString::from(format!("change-{label}")), "Change")
                    .activate(cx, move |this, window, cx| {
                        this.open_picker(kind, window, cx)
                    }),
            )
    }

    fn render_appearance(&self, panel: &SettingsPanel, cx: &mut Context<Self>) -> AnyElement {
        let blur_label = BLUR_CHOICES
            .iter()
            .find(|(_, blur)| *blur == self.appearance.blur)
            .map(|(label, _)| *label)
            .unwrap_or_default();
        let blur_value = if self.appearance.blur == WindowBlur::On {
            format!(
                "{blur_label} · {}% · radius {}",
                self.appearance.window_opacity, self.appearance.blur_radius
            )
        } else {
            blur_label.to_string()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                self.picker_row("Theme", self.current_theme_name(), PickerKind::Theme, cx)
                    .child(
                        settings_button(
                            "import-warp",
                            if panel.importing {
                                "Importing…"
                            } else {
                                "Import Warp…"
                            },
                        )
                        .activate(cx, |this, w, cx| this.import_theme(w, cx)),
                    ),
            )
            .child(self.picker_row(
                "Command blocks",
                self.appearance.block_style.label().to_string(),
                PickerKind::Blocks,
                cx,
            ))
            .child({
                let on = self.appearance.highlight_commands;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(px(32.))
                    .child(div().flex_1().child("Highlight commands"))
                    .child(
                        settings_button("highlight-commands", if on { "✓ On" } else { "Off" })
                            .when(on, |d| {
                                d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .activate(cx, |this, window, cx| {
                                let mut prefs = this.appearance.clone();
                                prefs.highlight_commands = !prefs.highlight_commands;
                                this.apply_appearance(prefs, window, cx);
                            }),
                    )
            })
            .child(
                setting_label("Focus mode", "Hides files, Git changes and the file viewer").child(
                    on_off("focus-mode", self.appearance.focus_mode)
                        .activate(cx, |this, window, cx| this.toggle_focus_mode(window, cx)),
                ),
            )
            .when(!self.appearance.focus_mode, |d| {
                d.child(
                    setting_label(
                        "Git changes",
                        "Lists edited files under each folder in the sidebar",
                    )
                    .child(
                        on_off("show-changes", self.appearance.show_changes)
                            .activate(cx, |this, _, cx| this.toggle_show_changes(cx)),
                    ),
                )
            })
            .child(self.picker_row("Window blur", blur_value, PickerKind::Blur, cx))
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
            .child({
                let on = self.appearance.notifications.quiet;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(px(32.))
                    .child(
                        div()
                            .flex_1()
                            .child("Quiet mode (pause all agent notifications)"),
                    )
                    .child(
                        settings_button("quiet-mode", if on { "✓ On" } else { "Off" })
                            .when(on, |d| {
                                d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .activate(cx, |this, _, cx| this.toggle_quiet_mode(cx)),
                    )
            })
            .child(
                div().text_sm().text_color(c(ui::muted())).child(
                    "Change opens a picker: ↑↓ or Tab preview live · Enter apply · Esc cancel",
                ),
            )
            .when(self.local_warp_scan_pending, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(c(ui::muted()))
                        .child("Looking for local Warp themes…"),
                )
            })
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

/// A setting's name, and in a word what it does, before its control.
fn setting_label(label: &'static str, detail: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .min_h(px(32.))
        .child(div().flex_shrink_0().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(c(ui::muted()))
                .child(detail),
        )
}

fn on_off(id: &'static str, on: bool) -> Stateful<Div> {
    settings_button(id, if on { "✓ On" } else { "Off" }).when(on, |d| {
        d.bg(theme::glass(0.13)).font_weight(FontWeight::SEMIBOLD)
    })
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
