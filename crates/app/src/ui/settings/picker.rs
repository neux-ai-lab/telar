//! Palette-style pickers for appearance settings (theme, command blocks,
//! window blur): ↑↓ or Tab preview each option live, Enter keeps it and Esc
//! restores what was there before.
use super::*;
use gpui::{Bounds, canvas, fill, point, size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerKind {
    Theme,
    Blocks,
    Blur,
}

impl PickerKind {
    fn placeholder(self) -> &'static str {
        match self {
            Self::Theme => "Search themes…",
            Self::Blocks => "Search command block styles…",
            Self::Blur => "Window blur…",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum PickerValue {
    Theme(String),
    Blocks(BlockStyle),
    Blur(WindowBlur),
}

#[derive(Clone)]
pub(super) struct PickerItem {
    value: PickerValue,
    label: String,
    detail: Option<&'static str>,
    palette: Option<settings::Palette>,
}

pub(super) struct Picker {
    pub(super) kind: PickerKind,
    search: Entity<TextInput>,
    query: String,
    items: Rc<Vec<PickerItem>>,
    index: usize,
    scroll: UniformListScrollHandle,
    /// Appearance when the picker opened: Esc goes back to it.
    original: settings::Preferences,
    _subscription: Subscription,
}

pub(super) const BLUR_CHOICES: [(&str, WindowBlur); 3] = [
    ("Follow theme", WindowBlur::FollowTheme),
    ("Custom", WindowBlur::On),
    ("Off", WindowBlur::Off),
];

const ROW_HEIGHT: f32 = 34.;
const VISIBLE_ROWS: f32 = 10.;

impl Telar {
    pub(super) fn picker_open(&self) -> bool {
        self.settings_panel
            .as_ref()
            .is_some_and(|panel| panel.picker.is_some())
    }

    pub(super) fn open_picker(
        &mut self,
        kind: PickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_blur_preview(window);
        let search = cx.new(|cx| TextInput::new(kind.placeholder(), "", cx));
        let subscription = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Changed) {
                    this.picker_search_changed(window, cx);
                }
            },
        );
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx));
        let original = self.appearance.clone();
        let Some(panel) = self.settings_panel.as_mut() else {
            return;
        };
        panel.picker = Some(Picker {
            kind,
            search,
            query: String::new(),
            items: Rc::default(),
            index: 0,
            scroll: UniformListScrollHandle::new(),
            original,
            _subscription: subscription,
        });
        self.rebuild_picker_items(true, cx);
        cx.notify();
    }

    /// The current value of the setting a picker edits.
    fn picker_current(&self, kind: PickerKind) -> PickerValue {
        match kind {
            PickerKind::Theme => PickerValue::Theme(self.appearance.active.clone()),
            PickerKind::Blocks => PickerValue::Blocks(self.appearance.block_style),
            PickerKind::Blur => PickerValue::Blur(self.appearance.blur),
        }
    }

    fn picker_items(&self, kind: PickerKind, query: &str) -> Vec<PickerItem> {
        let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(query);
        let mut items = Vec::new();
        match kind {
            PickerKind::Theme => {
                if matches(settings::DEFAULT_THEME_NAME) || matches("ghostty") {
                    items.push(PickerItem {
                        value: PickerValue::Theme(GHOSTTY.into()),
                        label: settings::DEFAULT_THEME_NAME.into(),
                        detail: Some("Telar"),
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
                    items.extend(
                        themes
                            .iter()
                            .filter(|theme| matches(group) || matches(&theme.name))
                            .map(|theme| PickerItem {
                                value: PickerValue::Theme(theme.id.clone()),
                                label: theme.name.clone(),
                                detail: Some(group),
                                palette: Some(theme.palette.clone()),
                            }),
                    );
                }
            }
            PickerKind::Blocks => items.extend(
                BlockStyle::ALL
                    .into_iter()
                    .filter(|style| matches(style.label()))
                    .map(|style| PickerItem {
                        value: PickerValue::Blocks(style),
                        label: style.label().into(),
                        detail: style.nerd_font().then_some("Nerd Font"),
                        palette: None,
                    }),
            ),
            PickerKind::Blur => items.extend(
                BLUR_CHOICES
                    .into_iter()
                    .filter(|(label, _)| matches(label))
                    .map(|(label, blur)| PickerItem {
                        value: PickerValue::Blur(blur),
                        label: label.into(),
                        detail: (blur == WindowBlur::On).then_some("Opacity and radius"),
                        palette: None,
                    }),
            ),
        }
        items
    }

    /// Refills the open picker. `to_current` highlights the setting's current
    /// value; otherwise the highlighted item stays put when it still matches.
    pub(super) fn rebuild_picker_items(&mut self, to_current: bool, cx: &mut Context<Self>) {
        let Some((kind, query)) = self
            .settings_panel
            .as_ref()
            .and_then(|panel| panel.picker.as_ref())
            .map(|picker| (picker.kind, picker.query.clone()))
        else {
            return;
        };
        let items = self.picker_items(kind, &query);
        let current = self.picker_current(kind);
        let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.as_mut())
        else {
            return;
        };
        let keep = if to_current {
            Some(current)
        } else {
            picker
                .items
                .get(picker.index)
                .map(|item| item.value.clone())
        };
        picker.index = keep
            .and_then(|value| items.iter().position(|item| item.value == value))
            .unwrap_or(0);
        picker.items = Rc::new(items);
        if !picker.items.is_empty() {
            picker
                .scroll
                .scroll_to_item(picker.index, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn picker_search_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.as_mut())
        else {
            return;
        };
        let query = picker.search.read(cx).text().trim().to_lowercase();
        if query == picker.query {
            return;
        }
        picker.query = query;
        self.rebuild_picker_items(false, cx);
        self.preview_picker_item(window, cx);
    }

    fn move_picker(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.as_mut())
        else {
            return;
        };
        let count = picker.items.len();
        if count == 0 {
            return;
        }
        // Single steps wrap around like a palette; page jumps stop at the ends.
        picker.index = if delta.abs() == 1 {
            (picker.index as isize + delta).rem_euclid(count as isize) as usize
        } else {
            picker
                .index
                .saturating_add_signed(delta)
                .min(count.saturating_sub(1))
        };
        picker
            .scroll
            .scroll_to_item(picker.index, ScrollStrategy::Center);
        self.preview_picker_item(window, cx);
    }

    /// Shows the highlighted item everywhere, without saving it.
    fn preview_picker_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self
            .settings_panel
            .as_ref()
            .and_then(|panel| panel.picker.as_ref())
        else {
            return;
        };
        let Some(item) = picker.items.get(picker.index) else {
            return;
        };
        let mut prefs = match picker.kind {
            // Start from the original so previewed local themes do not pile up.
            PickerKind::Theme => picker.original.clone(),
            _ => self.appearance.clone(),
        };
        match &item.value {
            PickerValue::Theme(id) if id.starts_with("local:") => {
                let Some(theme) = self
                    .local_warp_themes
                    .as_deref()
                    .and_then(|themes| themes.iter().find(|t| &t.id == id))
                else {
                    return;
                };
                prefs.select(theme.clone());
            }
            PickerValue::Theme(id) => prefs.active = id.clone(),
            PickerValue::Blocks(style) => prefs.block_style = *style,
            PickerValue::Blur(blur) => prefs.blur = *blur,
        }
        if prefs != self.appearance {
            self.preview_appearance(prefs, window, cx);
        }
    }

    /// Enter: keeps (and saves) the previewed choice.
    pub(super) fn commit_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.take())
        else {
            return;
        };
        let imported = picker.original.imported.len() != self.appearance.imported.len();
        self.apply_appearance(self.appearance.clone(), window, cx);
        if imported {
            self.rebuild_picker_items(false, cx);
        }
        self.focus_settings(window);
        cx.notify();
    }

    /// Esc: restores the appearance from before the picker opened.
    pub(super) fn cancel_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_blur_preview(window);
        let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.take())
        else {
            return;
        };
        if picker.original != self.appearance {
            self.apply_appearance(picker.original, window, cx);
        }
        self.focus_settings(window);
        cx.notify();
    }

    fn focus_settings(&self, window: &mut Window) {
        if let Some(panel) = &self.settings_panel {
            window.focus(&panel.focus);
        }
    }

    fn picker_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let composing = self
            .settings_panel
            .as_ref()
            .and_then(|panel| panel.picker.as_ref())
            .is_some_and(|picker| picker.search.read(cx).is_composing());
        if composing || key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
            return;
        }
        let delta = match (key.key.as_str(), key.modifiers.shift) {
            ("up", _) | ("tab", true) => -1,
            ("down", _) | ("tab", false) => 1,
            ("pageup", _) => -10,
            ("pagedown", _) => 10,
            ("enter", _) => {
                self.commit_picker(window, cx);
                cx.stop_propagation();
                return;
            }
            ("escape", _) => {
                self.cancel_picker(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.move_picker(delta, window, cx);
        cx.stop_propagation();
    }

    fn click_picker_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self
            .settings_panel
            .as_mut()
            .and_then(|panel| panel.picker.as_mut())
        {
            picker.index = index;
        }
        self.preview_picker_item(window, cx);
        // Custom blur has sliders below the list: stay open to adjust them.
        if !self.picker_has_controls() {
            self.commit_picker(window, cx);
        }
        cx.notify();
    }

    /// The highlighted item shows controls under the list.
    fn picker_has_controls(&self) -> bool {
        self.settings_panel
            .as_ref()
            .and_then(|panel| panel.picker.as_ref())
            .and_then(|picker| picker.items.get(picker.index))
            .is_some_and(|item| item.value == PickerValue::Blur(WindowBlur::On))
    }

    fn picker_item_row(
        &self,
        item: &PickerItem,
        index: usize,
        highlighted: bool,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("picker-item", index as u64))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .h(px(ROW_HEIGHT))
            .px_3()
            .rounded(px(8.))
            .cursor_pointer()
            .when(highlighted, |d| d.bg(c(ui::blue()).opacity(0.18)))
            .hover(|d| d.bg(c(ui::blue()).opacity(0.10)))
            .child(
                div()
                    .w(px(14.))
                    .text_color(c(ui::blue()))
                    .child(if current { "✓" } else { "" }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(item.label.clone()),
            )
            .children(item.detail.map(|detail| {
                div()
                    .text_size(px(11.))
                    .text_color(c(ui::muted()))
                    .child(detail)
            }))
            .children(item.palette.as_ref().map(|p| {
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
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.click_picker_item(index, window, cx)
            }))
            .into_any_element()
    }

    pub(super) fn render_picker(
        &self,
        panel: &SettingsPanel,
        picker: &Picker,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = picker.items.clone();
        let count = items.len();
        let highlighted = picker.index;
        let current = self.picker_current(picker.kind);
        let list_height = px(ROW_HEIGHT * VISIBLE_ROWS.min(count.max(1) as f32));
        let list = uniform_list(
            "settings-picker",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|index| {
                        let item = items.get(index)?;
                        let is_current = item.value == current;
                        Some(this.picker_item_row(
                            item,
                            index,
                            index == highlighted,
                            is_current,
                            cx,
                        ))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(picker.scroll.clone())
        .w_full()
        .h(list_height);
        let position = if count == 0 {
            "No matches".to_string()
        } else {
            format!("{} of {count}", highlighted + 1)
        };
        div()
            .id("settings-picker-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(90.))
            // No scrim: what is previewed stays fully visible behind.
            .on_click(cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)))
            .child(
                div()
                    .id("settings-picker")
                    .w(px(560.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(14.))
                    .bg(theme::overlay_surface())
                    .border_1()
                    .border_color(theme::glass(0.16))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::picker_key))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px_4()
                            .py(px(12.))
                            .border_b_1()
                            .border_color(theme::glass(0.08))
                            .child(icon(icons::SEARCH, 15., c(ui::muted())))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(15.))
                                    .child(picker.search.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child(position),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .p_1()
                            .child(list)
                            .child(scrollbar(picker.scroll.clone())),
                    )
                    .children(self.picker_extra(panel, picker, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .py_2()
                            .border_t_1()
                            .border_color(theme::glass(0.08))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .text_color(c(ui::muted()))
                                    .child("↑↓ or Tab preview · Enter apply · Esc cancel"),
                            )
                            .child(
                                settings_button("picker-cancel", "Cancel")
                                    .activate(cx, |this, w, cx| this.cancel_picker(w, cx)),
                            )
                            .child(
                                settings_button("picker-apply", "Apply")
                                    .border_color(c(ui::blue()))
                                    .activate(cx, |this, w, cx| this.commit_picker(w, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Below the list: a sample of the highlighted block style, or the custom
    /// blur sliders.
    fn picker_extra(
        &self,
        panel: &SettingsPanel,
        picker: &Picker,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = picker.items.get(picker.index)?;
        let body = match &item.value {
            PickerValue::Blocks(BlockStyle::Disabled) => div()
                .text_sm()
                .text_color(c(ui::muted()))
                .child("Blocks off: your shell prompt (Starship, Powerlevel10k…) is shown as is.")
                .into_any_element(),
            PickerValue::Blocks(style) => div()
                .rounded(px(8.))
                .px_2()
                .py_1()
                .bg(telarterm_term::colors::to_hsla(
                    self.style.palette.background(),
                ))
                .child(telarterm_term::view::block_preview(
                    *style,
                    self.appearance.highlight_commands,
                    self.style.palette.clone(),
                    self.style.font_family.clone(),
                    self.style.font_size,
                ))
                .into_any_element(),
            PickerValue::Blur(WindowBlur::On) => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.render_window_slider(panel, blur::Slider::Opacity, cx))
                .child(self.render_window_slider(panel, blur::Slider::Radius, cx))
                .when(self.window_material.custom_failed(), |d| {
                    d.child(
                        div()
                            .text_sm()
                            .child("Custom radius unavailable; using system blur."),
                    )
                })
                .into_any_element(),
            _ => return None,
        };
        Some(
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme::glass(0.08))
                .child(body)
                .into_any_element(),
        )
    }
}

/// A thin scroll thumb for a uniform list, so a longer list reads as one.
fn scrollbar(handle: UniformListScrollHandle) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let state = handle.0.borrow();
            let base = &state.base_handle;
            let max = f32::from(base.max_offset().height);
            let view = f32::from(base.bounds().size.height);
            if max <= 0. || view <= 0. {
                return;
            }
            let track = f32::from(bounds.size.height) - 8.;
            let thumb = (track * view / (view + max)).max(24.);
            let scrolled = (-f32::from(base.offset().y) / max).clamp(0., 1.);
            let y = bounds.origin.y + px(4. + (track - thumb) * scrolled);
            window.paint_quad(
                fill(
                    Bounds::new(point(bounds.right() - px(6.), y), size(px(4.), px(thumb))),
                    theme::glass(0.35),
                )
                .corner_radii(px(2.)),
            );
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
