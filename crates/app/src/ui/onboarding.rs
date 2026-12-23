//! First-run tour: pick a theme and a command block style, color the coding
//! agents found on this Mac and install Telar's plugins (hooks) for them.
//! Every choice applies at once and is saved; the tour can be skipped.
//!
//! It also announces new features: a step with a `feature` key opens by itself,
//! alone, for whoever finished the tour before that step existed.
use super::*;
use gpui::FocusHandle;
use std::path::PathBuf;
use telarterm_hooks::install::{self, Agent as HookAgent, Status};
use telarterm_term::blocks::Style as BlockStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Theme,
    Blocks,
    Mode,
    Agents,
    Plugins,
}

impl Step {
    const ALL: [Step; 5] = [
        Step::Theme,
        Step::Blocks,
        Step::Mode,
        Step::Agents,
        Step::Plugins,
    ];

    /// Set on the step of a feature added after the first release of the tour,
    /// for existing users to be asked about it once. The key is saved: never
    /// change or reuse one. To announce a feature, add its step with a new key.
    fn feature(self) -> Option<&'static str> {
        match self {
            Step::Mode => Some("focus-mode"),
            Step::Theme | Step::Blocks | Step::Agents | Step::Plugins => None,
        }
    }

    /// Steps to open at launch: the whole tour the first time, later only the
    /// features this user has not been asked about.
    fn due(prefs: &crate::settings::Preferences) -> Vec<Step> {
        Self::ALL
            .into_iter()
            .filter(|step| {
                !prefs.onboarded
                    || step
                        .feature()
                        .is_some_and(|key| !prefs.seen_features.contains(key))
            })
            .collect()
    }

    fn title(self) -> &'static str {
        match self {
            Step::Theme => "Pick a theme",
            Step::Blocks => "Command blocks",
            Step::Mode => "Choose your view",
            Step::Agents => "Your coding agents",
            Step::Plugins => "Install Telar plugins",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Step::Theme => "Theme",
            Step::Blocks => "Blocks",
            Step::Mode => "View",
            Step::Agents => "Agents",
            Step::Plugins => "Plugins",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Step::Theme => {
                "The most popular themes. Applies right away; every theme and variant is in Settings → Theme."
            }
            Step::Blocks => {
                "How each finished command is headed. Disabled keeps your shell prompt (Starship, Powerlevel10k…) as is."
            }
            Step::Mode => {
                "How much Telar shows around your terminals. Change it any time in Settings → Focus mode."
            }
            Step::Agents => {
                "Agents Telar found on this Mac. Give each a color for its tabs and status."
            }
            Step::Plugins => {
                "Plugins let Telar show when an agent is working, waiting for you, or done. Nothing else is changed."
            }
        }
    }
}

/// A coding agent whose program was found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoundAgent {
    pub id: String,
    pub name: String,
    pub binary: PathBuf,
}

/// Keys of every feature the tour announces.
pub(crate) fn feature_keys() -> impl Iterator<Item = String> {
    Step::ALL
        .into_iter()
        .filter_map(Step::feature)
        .map(str::to_string)
}

pub(crate) struct Onboarding {
    /// What this run shows, in order: every step, or just the new features.
    steps: Vec<Step>,
    step: Step,
    focus: FocusHandle,
    agents: Vec<FoundAgent>,
    /// Colors of the default theme, read once (it loads Ghostty's config).
    default_palette: crate::settings::Palette,
}

impl Onboarding {
    /// Position of the current step in this run.
    fn index(&self) -> usize {
        self.steps
            .iter()
            .position(|step| *step == self.step)
            .unwrap_or(0)
    }

    /// Steps of this run, for the headless dump.
    pub(crate) fn step_names(&self) -> Vec<&'static str> {
        self.steps.iter().map(|step| step.short()).collect()
    }

    /// Only new features, for someone who already knows Telar.
    fn is_news(&self) -> bool {
        self.steps.len() < Step::ALL.len()
    }
}

/// Registry ids of the agents Telar has a plugin for.
fn hook_agent_id(agent: HookAgent) -> &'static str {
    match agent {
        HookAgent::Claude => "claude",
        HookAgent::Codex => "codex",
        HookAgent::OpenCode => "opencode",
    }
}

pub(crate) use telarterm_agents::launch::{find_binary, usual_dirs};

impl Telar {
    /// Shows the tour on the first launch that has not finished it, and later
    /// only the steps of features added since.
    pub(super) fn maybe_start_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding_checked {
            return;
        }
        self.onboarding_checked = true;
        self.open_steps(Step::due(&self.appearance), window, cx);
    }

    /// The whole tour, from the command palette.
    pub(crate) fn open_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_steps(Step::ALL.to_vec(), window, cx);
    }

    fn open_steps(&mut self, steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = steps.first().copied() else {
            return;
        };
        if self.settings_panel.is_some() {
            self.close_settings(window, cx);
        }
        let focus = cx.focus_handle();
        window.focus(&focus);
        // Looks through folders on disk: only for the steps that list them.
        let agents = if steps.contains(&Step::Agents) || steps.contains(&Step::Plugins) {
            self.installed_agents()
        } else {
            Vec::new()
        };
        let default = crate::settings::Preferences {
            active: crate::settings::GHOSTTY.into(),
            ..Default::default()
        }
        .resolve(&self.appearance_baseline, &self.theme_catalog);
        self.onboarding = Some(Onboarding {
            steps,
            step,
            focus,
            agents,
            default_palette: crate::settings::Palette::from_config(&default.config),
        });
        self.refresh_hooks_status(cx);
        cx.notify();
    }

    /// Ends the tour (finished or skipped): neither it nor the features it
    /// covers show again.
    fn close_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding.take().is_none() {
            return;
        }
        let mut prefs = self.appearance.clone();
        prefs.onboarded = true;
        prefs.seen_features.extend(feature_keys());
        if prefs != self.appearance {
            self.save_appearance(prefs, cx);
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub(super) fn onboarding_open(&self) -> bool {
        self.onboarding.is_some()
    }

    pub(super) fn dismiss_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_onboarding(window, cx);
    }

    fn go_to_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if let Some(tour) = self.onboarding.as_mut() {
            tour.step = step;
            if step == Step::Plugins {
                self.refresh_hooks_status(cx);
            }
            cx.notify();
        }
    }

    fn next_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.onboarding.as_ref() else {
            return;
        };
        match tour.steps.get(tour.index() + 1).copied() {
            Some(next) => self.go_to_step(next, cx),
            None => self.close_onboarding(window, cx),
        }
    }

    fn previous_step(&mut self, cx: &mut Context<Self>) {
        if let Some(tour) = self.onboarding.as_ref()
            && let Some(previous) = tour.index().checked_sub(1)
        {
            self.go_to_step(tour.steps[previous], cx);
        }
    }

    /// Folders to look for agent programs in: the shell's PATH (as the
    /// terminals report it), Telar's own PATH and the usual install folders.
    pub(crate) fn agent_search_dirs(&mut self) -> Vec<PathBuf> {
        let ids: Vec<i64> = self.terms.keys().copied().collect();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for id in ids {
            dirs.extend(self.shell_context(id).path.iter().cloned());
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        dirs.extend(usual_dirs(dirs::home_dir().as_deref()));
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|dir| seen.insert(dir.clone()));
        dirs
    }

    /// Agents from the registry whose program is in [`Self::agent_search_dirs`].
    fn installed_agents(&mut self) -> Vec<FoundAgent> {
        let dirs = self.agent_search_dirs();
        self.registry
            .agents
            .iter()
            .filter_map(|agent| {
                find_binary(&agent.binaries, &dirs).map(|binary| FoundAgent {
                    id: agent.id.clone(),
                    name: agent.name.clone(),
                    binary,
                })
            })
            .collect()
    }

    fn refresh_hooks_status(&mut self, cx: &mut Context<Self>) {
        let hook = self.hook_bin.clone();
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { HooksStatus::read(&hook) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.installing_hook {
                    this.hooks_status = status;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Installs (or updates) Telar's plugin for each of `agents`, one after
    /// another, off the UI thread; the banner reports the outcome.
    fn install_plugins(&mut self, agents: Vec<HookAgent>, cx: &mut Context<Self>) {
        if self.installing_hook || agents.is_empty() {
            return;
        }
        let updates = agents
            .iter()
            .filter(|agent| self.hook_update_available(**agent, false))
            .count();
        let installs = agents.len() - updates;
        self.installing_hook = true;
        let hook = self.hook_bin.clone();
        cx.spawn(async move |this, cx| {
            let (results, status) = cx
                .background_executor()
                .spawn(async move {
                    let results: Vec<(HookAgent, anyhow::Result<install::Outcome>)> = agents
                        .into_iter()
                        .map(|agent| {
                            let result = if hook.is_file() {
                                agent.install_at(&agent.path(), &hook)
                            } else {
                                Err(anyhow::anyhow!(
                                    "telar-hook is missing; build or reinstall Telar"
                                ))
                            };
                            (agent, result)
                        })
                        .collect();
                    (results, HooksStatus::read(&hook))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.installing_hook = false;
                this.hooks_status = status;
                this.pending_hook_nudge = None;
                let failed: Vec<String> = results
                    .iter()
                    .filter_map(|(agent, result)| {
                        result
                            .as_ref()
                            .err()
                            .map(|err| format!("{}: {err}", agent.label()))
                    })
                    .collect();
                let names: Vec<&str> = results
                    .iter()
                    .filter(|(_, result)| result.is_ok())
                    .map(|(agent, _)| agent.label())
                    .collect();
                let verb = match (installs, updates) {
                    (0, _) => "updated",
                    (_, 0) => "installed",
                    _ => "installed and updated",
                };
                this.banner = Some(if failed.is_empty() {
                    (
                        false,
                        format!(
                            "Telar plugins {verb} for {}. Restart the agents.",
                            names.join(", ")
                        ),
                    )
                } else {
                    (true, format!("Could not configure {}", failed.join("; ")))
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_onboarding_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.active != id || id == crate::settings::GHOSTTY {
            let mut prefs = self.appearance.clone();
            prefs.active = id;
            self.apply_appearance(prefs, window, cx);
        }
    }

    fn choose_onboarding_blocks(
        &mut self,
        style: BlockStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance.block_style != style {
            let mut prefs = self.appearance.clone();
            prefs.block_style = style;
            self.apply_appearance(prefs, window, cx);
        }
    }

    /// Themes the first step offers: Telar's default and the best-known
    /// themes, one variant each (Settings lists them all).
    fn onboarding_themes(&self) -> Vec<(String, String, Option<crate::settings::Palette>)> {
        let default_palette = self.onboarding.as_ref().map(|t| t.default_palette.clone());
        std::iter::once((
            crate::settings::GHOSTTY.to_string(),
            crate::settings::DEFAULT_THEME_NAME.to_string(),
            default_palette,
        ))
        .chain(crate::settings::POPULAR_THEMES.iter().filter_map(|id| {
            self.theme_catalog
                .iter()
                .find(|t| t.id == *id)
                .map(|t| (t.id.clone(), t.name.clone(), Some(t.palette.clone())))
        }))
        .collect()
    }

    fn onboarding_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.modifiers.modified() && !(key.key == "tab" && key.modifiers.shift) {
            return;
        }
        let Some(step) = self.onboarding.as_ref().map(|t| t.step) else {
            return;
        };
        let delta: isize = match key.key.as_str() {
            "enter" => {
                self.next_step(window, cx);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                self.close_onboarding(window, cx);
                cx.stop_propagation();
                return;
            }
            "left" | "up" => -1,
            "right" | "down" => 1,
            "tab" if key.modifiers.shift => -1,
            "tab" => 1,
            _ => return,
        };
        match step {
            Step::Theme => {
                let themes = self.onboarding_themes();
                let at = themes
                    .iter()
                    .position(|(id, ..)| *id == self.appearance.active)
                    .unwrap_or(0);
                let next = (at as isize + delta).rem_euclid(themes.len() as isize) as usize;
                self.choose_onboarding_theme(themes[next].0.clone(), window, cx);
            }
            Step::Blocks => {
                let all = BlockStyle::ALL;
                let at = all
                    .iter()
                    .position(|s| *s == self.appearance.block_style)
                    .unwrap_or(0);
                let next = (at as isize + delta).rem_euclid(all.len() as isize) as usize;
                self.choose_onboarding_blocks(all[next], window, cx);
            }
            Step::Mode => {
                let on = !self.appearance.focus_mode;
                self.set_focus_mode(on, window, cx);
            }
            Step::Agents | Step::Plugins => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn render_onboarding(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tour = self.onboarding.as_ref()?;
        // Modal: keep keyboard focus on the tour while it is open.
        if !tour.focus.contains_focused(window, cx) {
            window.focus(&tour.focus);
        }
        let step = tour.step;
        let at = tour.index();
        let last = at + 1 == tour.steps.len();
        let single = tour.steps.len() == 1;
        let body = match step {
            Step::Theme => self.onboarding_theme_step(cx),
            Step::Blocks => self.onboarding_blocks_step(cx),
            Step::Mode => self.onboarding_mode_step(cx),
            Step::Agents => self.onboarding_agents_step(tour, cx),
            Step::Plugins => self.onboarding_plugins_step(tour, cx),
        };
        let progress = div().flex().items_center().gap_2().children(
            tour.steps.iter().copied().enumerate().map(|(i, s)| {
                let done = i < at;
                div()
                    .id(SharedString::from(format!("tour-step-{}", s.short())))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(2.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .text_size(px(11.))
                    .when(s == step, |d| d.bg(c(ui::blue()).opacity(0.18)))
                    .text_color(if s == step {
                        c(ui::text())
                    } else {
                        c(ui::muted())
                    })
                    .child(if done {
                        "✓".to_string()
                    } else {
                        format!("{}", i + 1)
                    })
                    .child(s.short())
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to_step(s, cx)),
                    )
            }),
        );
        Some(
            div()
                .id("onboarding-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(theme::modal_scrim())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("onboarding")
                        .track_focus(&tour.focus)
                        .capture_key_down(cx.listener(Self::onboarding_key))
                        .w(px(660.))
                        .max_w_full()
                        // Fits the window; the body scrolls only if it must.
                        .max_h(gpui::relative(0.92))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_5()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(theme::glass(0.16))
                        .bg(theme::overlay_surface())
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .child(div().text_size(px(11.)).text_color(c(ui::muted())).child(
                                    if tour.is_news() {
                                        "NEW IN TELAR"
                                    } else {
                                        "WELCOME TO TELAR"
                                    },
                                ))
                                .when(!single, |d| d.child(progress)),
                        )
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(step.title()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(c(ui::muted()))
                                .child(step.subtitle()),
                        )
                        .child(
                            div()
                                .id("onboarding-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(body),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .pt_2()
                                .border_t_1()
                                .border_color(theme::glass(0.08))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(11.))
                                        .text_color(c(ui::muted()))
                                        .child(match step {
                                            _ if single => "←→ or Tab change · Enter done",
                                            Step::Theme | Step::Blocks | Step::Mode => {
                                                "←→ or Tab change · Enter next · Esc skip"
                                            }
                                            _ => "Enter next · Esc skip",
                                        }),
                                )
                                // One choice, already applied: nothing to skip.
                                .when(!single, |d| {
                                    d.child(button("tour-skip", "Skip").on_click(cx.listener(
                                        |this, _, window, cx| this.close_onboarding(window, cx),
                                    )))
                                })
                                .when(at > 0, |d| {
                                    d.child(button("tour-back", "Back").on_click(
                                        cx.listener(|this, _, _, cx| this.previous_step(cx)),
                                    ))
                                })
                                .child(
                                    button(
                                        "tour-next",
                                        match (single, last) {
                                            (true, _) => "Done",
                                            (_, true) => "Finish",
                                            _ => "Next",
                                        },
                                    )
                                    .border_color(c(ui::blue()))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.next_step(window, cx)
                                        }),
                                    ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn onboarding_theme_step(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(self.onboarding_themes().into_iter().enumerate().map(
                |(index, (id, name, palette))| {
                    let palette = palette
                        .unwrap_or_else(|| crate::settings::Palette::from_config(&self.config));
                    let active = self.appearance.active == id;
                    div()
                        .id(("tour-theme", index as u64))
                        .w(px(146.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(if active {
                            c(ui::blue())
                        } else {
                            theme::glass(0.10)
                        })
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::glass(0.06)))
                        .child(
                            // A tiny terminal in the theme's own colors.
                            div()
                                .h(px(46.))
                                .rounded(px(6.))
                                .p_1()
                                .bg(c(palette.background))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(c(palette.foreground))
                                        .child("~ ❯ ls"),
                                )
                                .child(
                                    div().flex().gap(px(3.)).children(
                                        [1, 2, 3, 4, 5, 6]
                                            .into_iter()
                                            .filter_map(|i| palette.ansi[i])
                                            .map(|color| {
                                                div().size(px(9.)).rounded(px(2.)).bg(c(color))
                                            }),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_sm()
                                .child(div().truncate().child(name))
                                .when(active, |d| d.child("✓")),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.choose_onboarding_theme(id.clone(), window, cx)
                        }))
                },
            ))
            .into_any_element()
    }

    fn onboarding_blocks_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.appearance.block_style;
        let preview = if current == BlockStyle::Disabled {
            div()
                .text_sm()
                .text_color(c(ui::muted()))
                .child("Blocks off: your shell prompt is shown as is.")
                .into_any_element()
        } else {
            telarterm_term::view::block_preview(
                current,
                self.appearance.highlight_commands,
                self.style.palette.clone(),
                self.style.font_family.clone(),
                self.style.font_size,
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(telarterm_term::colors::to_hsla(
                        self.style.palette.background(),
                    ))
                    .child(preview),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(BlockStyle::ALL.into_iter().map(|style| {
                        let active = style == current;
                        div()
                            .id(style.label())
                            .px_2()
                            .py_1()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(if active {
                                c(ui::blue())
                            } else {
                                theme::glass(0.10)
                            })
                            .when(active, |d| {
                                d.bg(c(ui::blue()).opacity(0.16))
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::glass(0.08)))
                            .text_sm()
                            .child(if style.nerd_font() {
                                format!("{} ·NF", style.label())
                            } else {
                                style.label().to_string()
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.choose_onboarding_blocks(style, window, cx)
                            }))
                    })),
            )
            .child({
                let on = self.appearance.highlight_commands;
                div()
                    .id("onboarding-highlight-commands")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if on {
                        c(ui::blue())
                    } else {
                        theme::glass(0.10)
                    })
                    .when(on, |d| {
                        d.bg(c(ui::blue()).opacity(0.16))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::glass(0.08)))
                    .text_sm()
                    .child(if on { "✓" } else { "○" })
                    .child("Highlight commands: programs, flags, strings and variables in color")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let mut prefs = this.appearance.clone();
                        prefs.highlight_commands = !prefs.highlight_commands;
                        this.apply_appearance(prefs, window, cx);
                    }))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(c(ui::muted()))
                    .child("·NF styles use Nerd Font icons."),
            )
            .into_any_element()
    }

    /// Everything or focus, side by side with what each one shows.
    fn onboarding_mode_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let card = |id: &'static str, focus: bool, title: &'static str, lines: &[&'static str]| {
            let on = self.appearance.focus_mode == focus;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded(px(10.))
                .border_1()
                .border_color(if on {
                    c(ui::blue())
                } else {
                    theme::glass(0.10)
                })
                .when(on, |d| d.bg(c(ui::blue()).opacity(0.16)))
                .cursor_pointer()
                .hover(|d| d.bg(theme::glass(0.08)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title)
                        .when(on, |d| d.child(icon(icons::CHECK, 14., c(ui::blue())))),
                )
                .children(
                    lines
                        .iter()
                        .map(|line| div().text_sm().text_color(c(ui::muted())).child(*line)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_focus_mode(focus, window, cx)
                }))
        };
        div()
            .flex()
            .gap_3()
            .child(card(
                "tour-mode-full",
                false,
                "Everything",
                &[
                    "Terminals and agents",
                    "File tree and file viewer",
                    "Git changes in the sidebar",
                ],
            ))
            .child(card(
                "tour-mode-focus",
                true,
                "Focus",
                &["Terminals and agents", "Nothing else on screen"],
            ))
            .into_any_element()
    }

    fn onboarding_agents_step(&self, tour: &Onboarding, cx: &mut Context<Self>) -> AnyElement {
        if tour.agents.is_empty() {
            return div()
                .p_3()
                .rounded(px(8.))
                .bg(theme::glass(0.05))
                .text_sm()
                .text_color(c(ui::muted()))
                .child(
                    "No coding agents found yet. Install Claude Code, Codex or opencode and they will show up in Settings → Agents.",
                )
                .into_any_element();
        }
        let mut rows = Vec::new();
        for agent in &tour.agents {
            let current = self.color_for_agent(&agent.id);
            let mut swatches = Vec::new();
            for (color, name) in ui::WS_COLORS {
                let id = agent.id.clone();
                swatches.push(
                    div()
                        .id(SharedString::from(format!("tour-color-{id}-{name}")))
                        .size(px(16.))
                        .rounded_full()
                        .border_2()
                        .border_color(if color == current {
                            c(ui::text())
                        } else {
                            gpui::transparent_black()
                        })
                        .bg(c(color))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.save_agent_color(&id, Some(color), cx)
                        })),
                );
            }
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(8.))
                    .bg(theme::glass(0.05))
                    .child(div().size(px(10.)).rounded_full().bg(c(current)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(agent.name.clone())
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(c(ui::muted()))
                                    .child(agent.binary.display().to_string()),
                            ),
                    )
                    .child(div().flex().gap_1().children(swatches)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(rows)
            .into_any_element()
    }

    fn onboarding_plugins_step(&self, tour: &Onboarding, cx: &mut Context<Self>) -> AnyElement {
        let found = |agent: HookAgent| tour.agents.iter().any(|a| a.id == hook_agent_id(agent));
        let pending: Vec<HookAgent> = HookAgent::ALL
            .into_iter()
            .enumerate()
            .filter(|(index, agent)| {
                found(*agent) && self.hooks_status.agents[*index] != Status::Installed
            })
            .map(|(_, agent)| agent)
            .collect();
        let busy = self.installing_hook;
        let updates = pending
            .iter()
            .filter(|agent| self.hook_update_available(**agent, false))
            .count();
        let all_label = match (pending.len() - updates, updates) {
            (0, _) => "Update all",
            (_, 0) => "Install all",
            _ => "Install & update all",
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(
                HookAgent::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, agent)| {
                        let status = self.hooks_status.agents[index];
                        let on_disk = found(agent);
                        let (label, action) = match (on_disk, status) {
                            (false, _) => ("Agent not found on this Mac", None),
                            (true, Status::Installed) => ("Plugin installed", None),
                            (true, Status::UpdateAvailable) => ("Update available", Some("Update")),
                            (true, Status::NotInstalled) => ("Not installed", Some("Install")),
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded(px(8.))
                            .bg(theme::glass(0.05))
                            .when(!on_disk, |d| d.opacity(0.55))
                            .child(
                                div().flex_1().flex().flex_col().child(agent.label()).child(
                                    div()
                                        .text_xs()
                                        .text_color(if status == Status::Installed && on_disk {
                                            c(ui::green())
                                        } else {
                                            c(ui::muted())
                                        })
                                        .child(label),
                                ),
                            )
                            .children(action.map(|action| {
                                button(("tour-install", index), action)
                                    .when(busy, |b| b.opacity(0.5))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.install_plugins(vec![agent], cx)
                                    }))
                            }))
                    }),
            )
            .when(pending.len() > 1, |d| {
                d.child(
                    div().flex().justify_end().child(
                        button(
                            "tour-install-all",
                            if busy { "Working…" } else { all_label },
                        )
                        .border_color(c(ui::blue()))
                        .when(busy, |b| b.opacity(0.5))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.install_plugins(pending.clone(), cx)
                        })),
                    ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_map_to_registry_ids() {
        assert_eq!(
            HookAgent::ALL.map(hook_agent_id),
            ["claude", "codex", "opencode"]
        );
        let dirs = usual_dirs(Some(std::path::Path::new("/Users/me")));
        assert!(dirs.contains(&PathBuf::from("/Users/me/.local/bin")));
        assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
    }

    #[test]
    fn only_unseen_features_are_due_after_the_tour() {
        let mut prefs = crate::settings::Preferences::default();
        assert_eq!(Step::due(&prefs), Step::ALL, "first launch: everything");
        prefs.onboarded = true;
        assert_eq!(Step::due(&prefs), [Step::Mode]);
        prefs.seen_features.extend(feature_keys());
        assert!(Step::due(&prefs).is_empty());

        let keys: Vec<_> = feature_keys().collect();
        let unique: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(keys.len(), unique.len(), "each feature has its own key");
    }

    /// Someone who finished the tour before focus mode existed.
    #[gpui::test]
    fn a_new_feature_opens_alone_and_only_once(cx: &mut gpui::TestAppContext) {
        let (_dir, telar, cx) = test_window::open(
            crate::settings::Preferences {
                onboarded: true,
                ..Default::default()
            },
            cx,
        );
        let steps = |cx: &mut gpui::VisualTestContext| {
            telar.read_with(cx, |t, _| t.onboarding.as_ref().map(|o| o.steps.clone()))
        };
        assert_eq!(steps(cx), Some(vec![Step::Mode]));
        cx.simulate_keystrokes("right");
        assert!(telar.read_with(cx, |t, _| t.appearance.focus_mode));
        assert!(steps(cx).is_some(), "choosing does not close it");
        cx.simulate_keystrokes("enter");
        assert_eq!(steps(cx), None);
        let saved = telar.read_with(cx, |t, _| crate::settings::Preferences::load(&t.store).0);
        assert!(saved.focus_mode && Step::due(&saved).is_empty());

        cx.update(|window, cx| telar.update(cx, |t, cx| t.open_onboarding(window, cx)));
        assert_eq!(steps(cx), Some(Step::ALL.to_vec()), "asked for: all of it");
    }
}
