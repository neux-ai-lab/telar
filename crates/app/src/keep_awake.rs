//! Keep the screen on: a macOS power assertion that stops the display (and the
//! Mac) from sleeping while idle. It holds until dropped; macOS also releases it
//! when Telar exits, so a crash never leaves the Mac awake.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Holds the assertion; dropping it lets the screen sleep again.
pub struct KeepAwake(#[allow(dead_code)] native::Assertion);

impl KeepAwake {
    pub fn start() -> Result<Self, String> {
        native::Assertion::create().map(Self)
    }
}

/// Repeats of one terminal's "waiting" inside this window play no second sound
/// (hooks and the screen fallback can both report the change).
const SOUND_WINDOW: Duration = Duration::from_secs(10);

/// The toolbar toggle and its menu options. Pure: no GPUI, no I/O.
#[derive(Default)]
pub struct Awake {
    pub held: Option<KeepAwake>,
    /// Let the screen sleep again once agents ran and none is working any more.
    pub auto_off: bool,
    /// Play a sound when an agent starts waiting for input.
    pub waiting_sound: bool,
    pub menu_open: bool,
    /// When a click outside closed the menu, so that same click on the
    /// chevron does not open it again.
    pub menu_closed_at: Option<Instant>,
    /// An agent has worked since keep-awake (or auto-off) was turned on.
    saw_running: bool,
    sounded: HashMap<i64, Instant>,
}

impl Awake {
    pub fn new(held: Option<KeepAwake>, auto_off: bool, waiting_sound: bool) -> Self {
        Self {
            held,
            auto_off,
            waiting_sound,
            ..Self::default()
        }
    }

    pub fn is_on(&self) -> bool {
        self.held.is_some()
    }

    pub fn set_held(&mut self, held: Option<KeepAwake>) {
        self.held = held;
        self.saw_running = false;
    }

    pub fn set_auto_off(&mut self, on: bool) {
        self.auto_off = on;
        // Only agents that work from now on count, or turning the option on
        // after an earlier run would let the screen sleep at once.
        self.saw_running = false;
    }

    /// Called after agent states change. True when keep-awake should turn off:
    /// auto-off is on, an agent worked, and now none does (all finished, wait
    /// for input, failed or closed).
    pub fn observe(&mut self, any_running: bool) -> bool {
        self.step(self.held.is_some(), any_running)
    }

    fn step(&mut self, on: bool, any_running: bool) -> bool {
        if !on {
            self.saw_running = false;
            return false;
        }
        if any_running {
            self.saw_running = true;
            return false;
        }
        self.auto_off && self.saw_running
    }

    /// Whether a terminal that just started waiting plays the sound.
    pub fn admit_sound(&mut self, terminal: i64, now: Instant) -> bool {
        if !self.waiting_sound {
            return false;
        }
        self.sounded
            .retain(|_, at| now.saturating_duration_since(*at) < SOUND_WINDOW);
        if self.sounded.contains_key(&terminal) {
            return false;
        }
        self.sounded.insert(terminal, now);
        true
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

#[cfg(test)]
mod awake_tests {
    use super::*;

    #[test]
    fn auto_off_waits_for_an_agent_to_work_then_stop() {
        let mut awake = Awake::default();
        awake.set_auto_off(true);
        // Nothing has run yet: idle agents must not turn it off right away.
        assert!(!awake.step(true, false));
        assert!(!awake.step(true, true));
        assert!(awake.step(true, false));
    }

    #[test]
    fn without_auto_off_it_stays_on() {
        let mut awake = Awake::default();
        assert!(!awake.step(true, true));
        assert!(!awake.step(true, false));
    }

    #[test]
    fn enabling_auto_off_ignores_earlier_runs() {
        let mut awake = Awake::default();
        assert!(!awake.step(true, true));
        assert!(!awake.step(true, false));
        awake.set_auto_off(true);
        assert!(!awake.step(true, false));
    }

    #[test]
    fn off_never_asks_to_release() {
        let mut awake = Awake::default();
        awake.set_auto_off(true);
        assert!(!awake.step(false, true));
        assert!(!awake.step(false, false));
        // Turning it on later starts over.
        assert!(!awake.step(true, false));
    }

    #[test]
    fn sound_plays_once_per_terminal_within_the_window() {
        let mut awake = Awake::default();
        let now = Instant::now();
        assert!(!awake.admit_sound(1, now));
        awake.waiting_sound = true;
        assert!(awake.admit_sound(1, now));
        assert!(!awake.admit_sound(1, now + Duration::from_secs(3)));
        assert!(awake.admit_sound(2, now + Duration::from_secs(3)));
        assert!(awake.admit_sound(1, now + SOUND_WINDOW));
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
