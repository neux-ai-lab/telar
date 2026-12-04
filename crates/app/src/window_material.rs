//! Owns the single window backdrop; do not stack GPUI's fixed blur with custom blur.
use crate::settings::WindowBlur;
use gpui::{Window, WindowBackgroundAppearance};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    Opaque,
    SystemBlur,
    Custom(u8),
}

#[derive(Default)]
pub struct WindowMaterial {
    requested: Option<Material>,
    native_radius: Option<u8>,
    custom_failed: bool,
}

impl WindowMaterial {
    pub fn update(&mut self, window: &mut Window, mode: WindowBlur, radius: u8, opacity: f32) {
        let next = if opacity >= 1.0 {
            Material::Opaque
        } else if mode == WindowBlur::On {
            Material::Custom(radius.clamp(1, 64))
        } else {
            Material::SystemBlur
        };
        if self.requested == Some(next) {
            return;
        }
        self.requested = Some(next);
        match next {
            Material::Custom(radius) => {
                if self.native_radius.is_none() {
                    window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                }
                if native::set_radius(window, radius) {
                    self.native_radius = Some(radius);
                    self.custom_failed = false;
                } else {
                    self.clear_custom(window);
                    self.custom_failed = true;
                    window.set_background_appearance(WindowBackgroundAppearance::Blurred);
                }
            }
            Material::Opaque | Material::SystemBlur => {
                self.clear_custom(window);
                self.custom_failed = false;
                window.set_background_appearance(if next == Material::Opaque {
                    WindowBackgroundAppearance::Opaque
                } else {
                    WindowBackgroundAppearance::Blurred
                });
            }
        }
    }

    fn clear_custom(&mut self, window: &Window) {
        if self.native_radius.take().is_some() {
            native::set_radius(window, 0);
        }
    }

    pub fn applied_radius(&self) -> Option<u8> {
        self.native_radius
    }

    pub fn custom_failed(&self) -> bool {
        self.custom_failed
    }
}

#[cfg(target_os = "macos")]
mod native {
    use gpui::Window;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSMainConnectionID() -> i32;
        fn CGSSetWindowBackgroundBlurRadius(connection: i32, window: u32, radius: i32) -> i32;
    }

    pub fn set_radius(window: &Window, radius: u8) -> bool {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return false;
        };
        // SAFETY: GPUI supplies its live AppKit NSView; borrow it only during this call
        // with the owning window alive, on the main thread. AppKit retains its window.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let Some(native_window) = view.window() else {
            return false;
        };
        let Ok(number) = u32::try_from(native_window.windowNumber()) else {
            return false;
        };
        if number == 0 {
            return false;
        }
        // SAFETY: This is our own live NSWindow's positive ID and the process's
        // WindowServer connection. The same CoreGraphics symbols are used by GPUI.
        unsafe {
            let connection = CGSMainConnectionID();
            connection > 0
                && CGSSetWindowBackgroundBlurRadius(connection, number, i32::from(radius)) == 0
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    pub fn set_radius(_: &gpui::Window, _: u8) -> bool {
        false
    }
}
