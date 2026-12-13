//! Keep the screen on: a macOS power assertion that stops the display (and the
//! Mac) from sleeping while idle. It holds until dropped; macOS also releases it
//! when Telar exits, so a crash never leaves the Mac awake.

/// Holds the assertion; dropping it lets the screen sleep again.
pub struct KeepAwake(#[allow(dead_code)] native::Assertion);

impl KeepAwake {
    pub fn start() -> Result<Self, String> {
        native::Assertion::create().map(Self)
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::c_void;

    use objc2::rc::Retained;
    use objc2_foundation::NSString;

    /// `kIOPMAssertionLevelOn`.
    const LEVEL_ON: u32 = 255;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            assertion_type: *const c_void,
            level: u32,
            name: *const c_void,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    pub struct Assertion(u32);

    impl Assertion {
        pub fn create() -> Result<Self, String> {
            // kIOPMAssertionTypePreventUserIdleDisplaySleep: also keeps the system awake.
            let kind = NSString::from_str("PreventUserIdleDisplaySleep");
            let name = NSString::from_str("Telar: keep screen awake");
            let mut id = 0;
            // SAFETY: NSString is toll-free bridged to CFStringRef; both strings
            // outlive the call and IOKit copies what it keeps. `id` is a valid out pointer.
            let status = unsafe {
                IOPMAssertionCreateWithName(
                    Retained::as_ptr(&kind).cast(),
                    LEVEL_ON,
                    Retained::as_ptr(&name).cast(),
                    &mut id,
                )
            };
            if status == 0 {
                Ok(Self(id))
            } else {
                Err(format!("IOKit error {status:#x}"))
            }
        }
    }

    impl Drop for Assertion {
        fn drop(&mut self) {
            // SAFETY: `self.0` was returned by a successful create and is released once.
            unsafe {
                IOPMAssertionRelease(self.0);
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    pub struct Assertion;

    impl Assertion {
        pub fn create() -> Result<Self, String> {
            Err("only supported on macOS".into())
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::KeepAwake;

    #[test]
    fn assertion_is_held_until_dropped() {
        let awake = KeepAwake::start().expect("power assertion");
        // Only this process: the telar and telar-dev test binaries run in parallel.
        let ours = format!("pid {}(", std::process::id());
        let held = || {
            let out = std::process::Command::new("pmset")
                .args(["-g", "assertions"])
                .output()
                .expect("pmset");
            String::from_utf8_lossy(&out.stdout).lines().any(|l| {
                l.trim_start().starts_with(&ours) && l.contains("Telar: keep screen awake")
            })
        };
        assert!(held());
        drop(awake);
        assert!(!held());
    }
}
