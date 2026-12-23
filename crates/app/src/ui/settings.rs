//! In-window settings: keeps the live workspace mounted behind the panel.
mod blur;
mod picker;
mod rows;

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
use rows::*;
use std::rc::Rc;
use telarterm_hooks::install::{Agent as HookAgent, Status as HookStatus};
use telarterm_term::blocks::Style as BlockStyle;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Notifications,
    Agents,
}

pub struct SettingsPanel {
    section: Section,
    color: Entity<TextInput>,
    agent: Option<String>,
    /// Rows of the Agents page, in order: hooks, then colors.
    agent_focus: Vec<FocusHandle>,
    page_scroll: gpui::ScrollHandle,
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
            section: Section::General,
            color,
            agent: None,
            agent_focus: (0..HookAgent::ALL.len() + self.registry.agents.len())
                .map(|_| cx.focus_handle())
                .collect(),
            page_scroll: gpui::ScrollHandle::new(),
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
                // Each of the two groups starts with its title.
                let titles = if index < HookAgent::ALL.len() { 1 } else { 2 };
                panel.page_scroll.scroll_to_item(index + titles);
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
            panel.page_scroll.set_offset(gpui::Point::default());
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
                        .max_h(px(620.))
                        .flex()
                        .flex_col()
                        .rounded(px(theme::PIECE_RADIUS))
                        .border_1()
                        .border_color(theme::glass(0.16))
                        .bg(theme::overlay_surface())
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_4()
                                .pt_4()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Settings"),
                                )
                                .child(
                                    segmented().children(
                                        [
                                            ("General", Section::General),
                                            ("Notifications", Section::Notifications),
                                            ("Agents", Section::Agents),
                                        ]
                                        .map(
                                            |(label, section)| {
                                                settings_tab(label, panel.section == section)
                                                    .activate(cx, move |this, w, cx| {
                                                        this.set_section(section, w, cx)
                                                    })
                                            },
                                        ),
                                    ),
                                )
                                .child(
                                    settings_button("close-settings", "Done")
                                        .activate(cx, |this, w, cx| this.close_settings(w, cx)),
                                ),
                        )
                        .children(self.appearance_error.as_ref().map(|e| {
                            div()
                                .flex_shrink_0()
                                .px_4()
                                .pt_3()
                                .text_color(c(ui::red()))
                                .child(e.clone())
                        }))
                        .child(
                            div()
                                .id("settings-page")
                                .track_scroll(&panel.page_scroll)
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .px_4()
                                .pb_4()
                                .children(match panel.section {
                                    Section::General => self.general_page(panel, cx),
                                    Section::Notifications => self.notifications_page(cx),
                                    Section::Agents => self.agents_page(panel, cx),
                                }),
                        ),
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

    /// A row that opens the palette picker for `kind`.
    fn picker_row(
        &self,
        id: &'static str,
        label: &'static str,
        detail: Option<&'static str>,
        value: String,
        kind: PickerKind,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row_action(id, label, detail, Some(value)).activate(cx, move |this, window, cx| {
            this.open_picker(kind, window, cx)
        })
    }

    fn general_page(&self, panel: &SettingsPanel, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.appearance;
        let blur = match prefs.blur {
            WindowBlur::On => format!(
                "{}% opacity, blur radius {}",
                prefs.window_opacity, prefs.blur_radius
            ),
            blur => BLUR_CHOICES
                .iter()
                .find(|(_, choice)| *choice == blur)
                .map(|(label, _)| label.to_string())
                .unwrap_or_default(),
        };
        let import = if panel.importing {
            "Importing…"
        } else if self.local_warp_scan_pending {
            "Looking for Warp themes on this Mac…"
        } else {
            "Adds a theme from a Warp YAML file"
        };
        let appearance = vec![
            self.picker_row(
                "theme",
                "Theme",
                None,
                self.current_theme_name(),
                PickerKind::Theme,
                cx,
            ),
            row_action("import-warp", "Import Warp theme", Some(import), None)
                .activate(cx, |this, w, cx| this.import_theme(w, cx)),
            self.picker_row(
                "window-blur",
                "Window blur",
                Some("Lets the desktop show through the window"),
                blur,
                PickerKind::Blur,
                cx,
            ),
        ];
        let terminal = vec![
            self.picker_row(
                "command-blocks",
                "Command blocks",
                Some("Shows each command with its folder, duration and result"),
                prefs.block_style.label().to_string(),
                PickerKind::Blocks,
                cx,
            ),
            row_switch(
                "highlight-commands",
                "Highlight commands",
                "Colors programs, flags, strings and variables",
                prefs.highlight_commands,
            )
            .activate(cx, |this, window, cx| {
                let mut prefs = this.appearance.clone();
                prefs.highlight_commands = !prefs.highlight_commands;
                this.apply_appearance(prefs, window, cx);
            }),
        ];
        let layout = vec![
            row_switch(
                "focus-mode",
                "Focus mode",
                "Hides files, Git changes and the file viewer",
                prefs.focus_mode,
            )
            .activate(cx, |this, window, cx| this.toggle_focus_mode(window, cx)),
            if prefs.focus_mode {
                row_switch_disabled(
                    "show-changes",
                    "Git changes",
                    "Hidden while focus mode is on",
                    prefs.show_changes,
                )
            } else {
                row_switch(
                    "show-changes",
                    "Git changes",
                    "Lists edited files under each folder",
                    prefs.show_changes,
                )
                .activate(cx, |this, _, cx| this.toggle_show_changes(cx))
            },
        ];
        [
            ("Appearance", appearance),
            ("Terminal", terminal),
            ("Layout", layout),
        ]
        .into_iter()
        .flat_map(|(title, rows)| group(title, None, rows))
        .collect()
    }

    fn notifications_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = self.appearance.notifications;
        let kinds = [
            (
                "notify-done",
                "Finishes",
                "It is done with what you asked",
                NotifyKind::Done,
            ),
            (
                "notify-waiting",
                "Needs input",
                "It is waiting for your answer or approval",
                NotifyKind::Waiting,
            ),
            (
                "notify-error",
                "Fails",
                "It stopped because of an error",
                NotifyKind::Error,
            ),
        ]
        .map(|(id, label, detail, kind)| {
            let on = kind.get(prefs);
            if prefs.quiet {
                row_switch_disabled(id, label, "Paused by quiet mode", on)
            } else {
                row_switch(id, label, detail, on)
                    .activate(cx, move |this, _, cx| this.toggle_notification(kind, cx))
            }
        });
        let quiet = row_switch(
            "quiet-mode",
            "Quiet mode",
            "Pauses every agent notification and keeps your choices",
            prefs.quiet,
        )
        .activate(cx, |this, _, cx| this.toggle_quiet_mode(cx));
        let mut page = group("Notify when an agent", None, kinds.into());
        page.extend(group("Pause", None, vec![quiet]));
        page
    }

    fn agents_page(&self, panel: &SettingsPanel, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (hook_focus, color_focus) = panel.agent_focus.split_at(HookAgent::ALL.len());
        let hooks = HookAgent::ALL
            .into_iter()
            .zip(self.hooks_status.agents)
            .zip(hook_focus)
            .enumerate()
            .map(|(index, ((agent, status), focus))| {
                let (text, install) = match status {
                    HookStatus::NotInstalled => ("Not installed", Some("Install")),
                    HookStatus::Installed => ("Installed", None),
                    HookStatus::UpdateAvailable => ("Update available", Some("Update")),
                };
                row(("hook", index), agent.label(), Some(text.into()))
                    .track_focus(focus)
                    .children(install.map(|label| {
                        settings_button(("hook-install", index), label)
                            .activate(cx, move |this, w, cx| {
                                this.confirm_agent_hook(agent, false, w, cx)
                            })
                    }))
                    .when(status != HookStatus::NotInstalled, |d| {
                        d.child(
                            settings_button(("hook-uninstall", index), "Uninstall")
                                .activate(cx, move |this, w, cx| {
                                    this.uninstall_agent_hook(agent, w, cx)
                                }),
                        )
                    })
            })
            .collect();
        let colors = self
            .registry
            .agents
            .iter()
            .zip(color_focus)
            .map(|(agent, focus)| self.agent_color_row(panel, agent, focus, cx))
            .collect();
        let mut page = group(
            "Hooks",
            Some("Let each coding agent tell Telar what it is doing"),
            hooks,
        );
        page.extend(group(
            "Colors",
            Some("Identify each agent across all workspaces"),
            colors,
        ));
        page
    }

    fn agent_color_row(
        &self,
        panel: &SettingsPanel,
        agent: &telarterm_agents::AgentDef,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let value = self.color_for_agent(&agent.id);
        let edit_id = agent.id.clone();
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(swatch(value))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(agent.name.clone()),
            )
            .when(self.appearance.agents.contains_key(&agent.id), |d| {
                let id = agent.id.clone();
                let row = focus.clone();
                d.child(
                    settings_button("reset", "Reset").activate(cx, move |this, window, cx| {
                        // This button goes away: keep the keyboard on its row.
                        window.focus(&row);
                        this.save_agent_color(&id, None, cx)
                    }),
                )
            })
            .child(
                settings_button("edit", &format!("#{value:06X}"))
                    .activate(cx, move |this, w, cx| {
                        this.edit_agent(edit_id.clone(), w, cx)
                    }),
            );
        let editor = (panel.agent.as_ref() == Some(&agent.id)).then(|| {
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
                .child(
                    settings_button("apply", "Apply").activate(cx, |this, _, cx| {
                        if let Some(panel) = &this.settings_panel {
                            let text = panel.color.read(cx).text().to_owned();
                            this.save_agent_hex(&text, cx);
                        }
                    }),
                )
                .children(ui::WS_COLORS.into_iter().map(|(value, name)| {
                    let id = agent.id.clone();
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
                }))
        });
        div()
            .id(SharedString::from(format!("agent:{}", agent.id)))
            .track_focus(focus)
            .flex()
            .flex_col()
            .flex_shrink_0()
            .justify_center()
            .gap_2()
            .min_h(px(44.))
            .px_3()
            .py(px(6.))
            .bg(theme::glass(0.05))
            .child(header)
            .children(editor)
    }
}

/// A title and its card, as separate children of the page.
fn group(
    title: &'static str,
    detail: Option<&'static str>,
    rows: Vec<Stateful<Div>>,
) -> Vec<AnyElement> {
    std::iter::once(group_title(title, detail).into_any_element())
        .chain(card(rows).map(IntoElement::into_any_element))
        .collect()
}

fn swatch(color: u32) -> Div {
    div()
        .size(px(14.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::glass(0.2))
        .bg(c(color))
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
                // The ring marks where the keyboard is; a click should not leave it.
                if let Some(panel) = &this.settings_panel {
                    window.focus(&panel.focus);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn section(telar: &Entity<Telar>, cx: &mut gpui::VisualTestContext) -> Section {
        telar.read_with(cx, |t, _| t.settings_panel.as_ref().unwrap().section)
    }

    #[gpui::test]
    fn every_page_works_from_the_keyboard(cx: &mut gpui::TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        cx.update(|window, cx| telar.update(cx, |t, cx| t.toggle_settings(window, cx)));
        cx.run_until_parked();

        // Tabs and Done, then theme, import, blur, blocks and highlight.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab enter");
        assert!(telar.read_with(cx, |t, _| t.appearance.highlight_commands));
        cx.simulate_keystrokes("tab space");
        assert!(telar.read_with(cx, |t, _| t.appearance.focus_mode));
        // Git changes is overridden now, so the next stop is the first tab.
        cx.simulate_keystrokes("tab tab enter");
        assert!(section(&telar, cx) == Section::Notifications);

        cx.simulate_keystrokes("tab tab tab tab tab enter");
        assert!(!telar.read_with(cx, |t, _| t.appearance.notifications.done));

        cx.simulate_keystrokes("shift-tab shift-tab enter");
        assert!(section(&telar, cx) == Section::Agents);
    }

    #[gpui::test]
    fn general_fits_without_scrolling(cx: &mut gpui::TestAppContext) {
        let (_dir, telar, cx) = test_window::toured(cx);
        cx.update(|window, cx| telar.update(cx, |t, cx| t.toggle_settings(window, cx)));
        cx.run_until_parked();
        let hidden = telar.read_with(cx, |t, _| {
            t.settings_panel.as_ref().unwrap().page_scroll.max_offset()
        });
        assert_eq!(hidden.height, px(0.));
    }
}
