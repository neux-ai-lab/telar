//! Independent controls for the native backdrop radius and window tint.
use super::*;
use gpui::{Bounds, Pixels, canvas, fill, point, size};
use std::cell::Cell;

pub(super) type SliderBounds = Rc<Cell<Option<Bounds<Pixels>>>>;
const THUMB_RADIUS: f32 = 6.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slider {
    Opacity,
    Radius,
}

impl Slider {
    fn index(self) -> usize {
        self as usize
    }
    fn max(self) -> u8 {
        match self {
            Self::Opacity => 100,
            Self::Radius => 64,
        }
    }
    fn get(self, prefs: &settings::Preferences) -> u8 {
        match self {
            Self::Opacity => prefs.window_opacity,
            Self::Radius => prefs.blur_radius,
        }
    }
    fn set(self, prefs: &mut settings::Preferences, value: u8) {
        match self {
            Self::Opacity => prefs.window_opacity = value,
            Self::Radius => prefs.blur_radius = value,
        }
    }
    fn label(self, value: u8) -> String {
        match self {
            Self::Opacity => format!("Window Opacity: {value}%"),
            Self::Radius => format!("Window Blur Radius: {value}"),
        }
    }
    fn amount_at(self, bounds: Bounds<Pixels>, x: Pixels) -> Option<u8> {
        let width = f32::from(bounds.size.width) - 2. * THUMB_RADIUS;
        if width <= 0. {
            return None;
        }
        let fraction = ((f32::from(x - bounds.left()) - THUMB_RADIUS) / width).clamp(0., 1.);
        Some((fraction * f32::from(self.max() - 1)).round() as u8 + 1)
    }
}

impl Telar {
    pub(super) fn cancel_blur_preview(&mut self, window: &mut Window) {
        if let Some(panel) = &mut self.settings_panel
            && panel.blur_preview.take().is_some()
        {
            self.sync_window_backdrop(window);
        }
    }

    fn sync_window_backdrop(&mut self, window: &mut Window) {
        self.window_material.update(
            window,
            self.appearance.blur,
            self.appearance.blur_radius,
            self.config.background_opacity,
        );
        theme::set_opacity(self.config.background_opacity);
    }

    fn preview_window_slider(
        &mut self,
        slider: Slider,
        value: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &mut self.settings_panel
            && panel.blur_preview != Some((slider, value))
        {
            panel.blur_preview = Some((slider, value));
            let (opacity, radius) = match slider {
                Slider::Opacity => (f32::from(value) / 100., self.appearance.blur_radius),
                Slider::Radius => (self.config.background_opacity, value),
            };
            self.window_material
                .update(window, self.appearance.blur, radius, opacity);
            theme::set_opacity(opacity);
            cx.notify();
        }
    }

    fn commit_window_slider(
        &mut self,
        slider: Slider,
        value: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &mut self.settings_panel {
            panel.blur_preview = None;
        }
        if self.appearance.blur == WindowBlur::On && slider.get(&self.appearance) != value {
            let mut prefs = self.appearance.clone();
            slider.set(&mut prefs, value);
            if self.save_appearance(prefs, cx) {
                self.config.background_opacity = self.appearance.custom_opacity();
            }
        }
        self.sync_window_backdrop(window);
        cx.notify();
    }

    fn finish_window_slider(
        &mut self,
        slider: Slider,
        x: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.settings_panel else {
            return;
        };
        if let Some((active, preview)) = panel.blur_preview
            && active == slider
        {
            let amount = panel.blur_bounds[slider.index()]
                .get()
                .and_then(|b| slider.amount_at(b, x))
                .unwrap_or(preview);
            self.commit_window_slider(slider, amount, window, cx);
        }
    }

    pub(super) fn render_window_slider(
        &self,
        panel: &SettingsPanel,
        slider: Slider,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let value = panel
            .blur_preview
            .filter(|(active, _)| *active == slider)
            .map(|(_, value)| value)
            .unwrap_or_else(|| slider.get(&self.appearance));
        let bounds_cell = panel.blur_bounds[slider.index()].clone();
        let focus = panel.blur_focus[slider.index()].clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_sm().child(slider.label(value)))
            .child(
                div()
                    .id(("window-slider", slider.index()))
                    .track_focus(&focus)
                    .w(px(200.))
                    .h(px(24.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c(ui::blue()).opacity(0.0))
                    .focus(|s| s.border_color(c(ui::blue())))
                    .cursor_pointer()
                    .child(
                        canvas(
                            move |bounds, _, _| bounds_cell.set(Some(bounds)),
                            move |bounds, (), window, _| {
                                let radius = px(THUMB_RADIUS);
                                let x = bounds.left() + radius;
                                let width = (bounds.size.width - radius * 2.).max(px(0.));
                                let y = bounds.center().y;
                                let filled =
                                    width * (f32::from(value - 1) / f32::from(slider.max() - 1));
                                let bar =
                                    |width| Bounds::new(point(x, y - px(2.)), size(width, px(4.)));
                                window.paint_quad(
                                    fill(bar(width), theme::glass(0.23)).corner_radii(px(2.)),
                                );
                                if filled > px(0.) {
                                    window.paint_quad(
                                        fill(bar(filled), c(ui::blue())).corner_radii(px(2.)),
                                    );
                                }
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(x + filled - radius, y - radius),
                                            size(radius * 2., radius * 2.),
                                        ),
                                        c(ui::blue()),
                                    )
                                    .corner_radii(radius),
                                );
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            let Some(panel) = &this.settings_panel else {
                                return;
                            };
                            let Some(value) = panel.blur_bounds[slider.index()]
                                .get()
                                .and_then(|b| slider.amount_at(b, event.position.x))
                            else {
                                return;
                            };
                            window.focus(&panel.blur_focus[slider.index()]);
                            this.preview_window_slider(slider, value, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(
                        move |this, event: &gpui::MouseMoveEvent, window, cx| {
                            if let Some(panel) = &this.settings_panel
                                && panel
                                    .blur_preview
                                    .is_some_and(|(active, _)| active == slider)
                                && let Some(value) = panel.blur_bounds[slider.index()]
                                    .get()
                                    .and_then(|b| slider.amount_at(b, event.position.x))
                            {
                                this.preview_window_slider(slider, value, window, cx);
                            }
                        },
                    ))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                            this.finish_window_slider(slider, event.position.x, window, cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                            this.finish_window_slider(slider, event.position.x, window, cx);
                        }),
                    )
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let current = slider.get(&this.appearance);
                            let value = match event.keystroke.key.as_str() {
                                "left" | "down" => current.saturating_sub(1).max(1),
                                "right" | "up" => current.saturating_add(1).min(slider.max()),
                                "home" => 1,
                                "end" => slider.max(),
                                _ => return,
                            };
                            this.commit_window_slider(slider, value, window, cx);
                            cx.stop_propagation();
                        },
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_clamp_to_independent_ranges() {
        let track = Bounds::new(point(px(100.), px(0.)), size(px(102.), px(24.)));
        for (slider, max) in [(Slider::Opacity, 100), (Slider::Radius, 64)] {
            assert_eq!(slider.amount_at(track, px(90.)), Some(1));
            assert_eq!(slider.amount_at(track, px(230.)), Some(max));
        }
    }
}
