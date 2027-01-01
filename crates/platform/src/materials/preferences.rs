use super::WindowMaterials;
use std::time::Duration;

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "linux")]
pub(super) use linux::LinuxMotion;

/// Individual native readings. Missing data leaves the last successful reading
/// intact. Design owns fallback timing when the system has supplied none.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Preferences {
    pub(super) blink: Option<bool>,
    pub(super) cycle: Option<Duration>,
    pub(super) timeout: Option<Duration>,
    pub(super) reduce_motion: Option<bool>,
}

impl Preferences {
    #[cfg(any(windows, test))]
    pub(super) fn windows(inversion_ms: u32, client_animation: Option<bool>) -> Self {
        let (blink, cycle) = match inversion_ms {
            0 => (None, None),
            u32::MAX => (Some(false), None), // INFINITE
            ms => (Some(true), Some(Duration::from_millis(u64::from(ms) * 2))),
        };
        Self {
            blink,
            cycle,
            timeout: None,
            reduce_motion: client_animation.map(|enabled| !enabled),
        }
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn macos(reduce_motion: bool, non_blinking: Option<bool>) -> Self {
        Self {
            blink: non_blinking.map(|steady| !steady),
            reduce_motion: Some(reduce_motion),
            ..Self::default()
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
    pub(super) fn merge(self, sample: Self) -> Self {
        Self {
            blink: sample.blink.or(self.blink),
            cycle: sample.cycle.or(self.cycle),
            timeout: sample.timeout.or(self.timeout),
            reduce_motion: sample.reduce_motion.or(self.reduce_motion),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
    pub(super) fn changed_from(self, previous: Self) -> bool {
        self.enabled() != previous.enabled()
            || self.cycle != previous.cycle
            || self.timeout != previous.timeout
            || self.reduce_motion != previous.reduce_motion
    }

    fn enabled(self) -> Option<bool> {
        if self.timeout == Some(Duration::ZERO) {
            Some(false)
        } else {
            self.blink
        }
    }
}

impl WindowMaterials {
    fn preferences(&self) -> Preferences {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        {
            self.current.preferences.get()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            Preferences::default()
        }
    }

    /// Cached system blink policy. A zero idle timeout also disables blinking.
    /// None leaves the choice to Design.
    pub fn caret_blink_enabled(&self) -> Option<bool> {
        self.preferences().enabled()
    }

    /// One full on/off cycle, when specified by the system.
    pub fn caret_blink_cycle(&self) -> Option<Duration> {
        self.preferences().cycle
    }

    /// System idle cutoff. Only shorten Design's blinking interval with this.
    pub fn caret_blink_timeout(&self) -> Option<Duration> {
        self.preferences().timeout
    }

    /// Combine with GPUI's app preference using logical OR.
    pub fn native_reduced_motion(&self) -> Option<bool> {
        self.preferences().reduce_motion
    }
}

#[cfg(test)]
mod tests;
