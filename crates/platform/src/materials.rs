//! Native composition for one host window. GPUI sizes the background with the
//! content view, so moving between displays needs no cached pixel geometry.
#[cfg(any(target_os = "macos", test))]
use gpui::WindowBackgroundAppearance;
use gpui::{App, Window};

/// Effective support after applying the system's accessibility preferences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialCapabilities {
    /// Blur behind the native window.
    pub window_blur: bool,
    /// Blur of content painted under a surface inside the window.
    pub local_blur: bool,
}

/// Keep on the window root. Dropping the root cancels preference monitoring.
pub struct WindowMaterials {
    #[cfg(target_os = "macos")]
    current: std::rc::Rc<std::cell::Cell<MaterialCapabilities>>,
    #[cfg(target_os = "macos")]
    _monitor: gpui::Task<()>,
}

impl WindowMaterials {
    /// Attach once during construction, before the first frame.
    #[cfg(target_os = "macos")]
    pub fn new(window: &Window, cx: &App) -> Self {
        use std::{cell::Cell, rc::Rc, time::Duration};

        let current = Rc::new(Cell::new(MaterialCapabilities::default()));
        apply(window, &current);

        // AppKit observer registration requires unsafe code. Sample on the
        // foreground executor even when the window is inactive and not drawing.
        let state = current.clone();
        let monitor = window.spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let result = cx.update(|window, _| {
                    if apply(window, &state) {
                        window.refresh();
                    }
                });
                if result.is_err() {
                    break;
                }
            }
        });
        Self {
            current,
            _monitor: monitor,
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn new(_window: &Window, _cx: &App) -> Self {
        Self {}
    }

    pub fn capabilities(&self) -> MaterialCapabilities {
        #[cfg(target_os = "macos")]
        {
            self.current.get()
        }
        #[cfg(not(target_os = "macos"))]
        {
            MaterialCapabilities::default()
        }
    }
}

#[cfg(target_os = "macos")]
fn apply(window: &Window, current: &std::cell::Cell<MaterialCapabilities>) -> bool {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    let next = MaterialCapabilities::macos(
        workspace.accessibilityDisplayShouldReduceTransparency(),
        workspace.accessibilityDisplayShouldIncreaseContrast(),
    );
    next.apply_to(current, |mode| window.set_background_appearance(mode))
}

#[cfg(any(target_os = "macos", test))]
impl MaterialCapabilities {
    fn macos(reduce_transparency: bool, increase_contrast: bool) -> Self {
        Self {
            window_blur: !reduce_transparency && !increase_contrast,
            local_blur: false,
        }
    }

    fn apply_to(
        self,
        current: &std::cell::Cell<Self>,
        set_mode: impl FnOnce(WindowBackgroundAppearance),
    ) -> bool {
        let previous = current.replace(self);
        if previous.window_blur != self.window_blur {
            set_mode(if self.window_blur {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        previous != self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_accessibility_setting_requires_opaque_surfaces() {
        let opaque = MaterialCapabilities::default();
        assert!(!opaque.window_blur && !opaque.local_blur);
        for (reduce, contrast) in [(true, false), (false, true), (true, true)] {
            assert_eq!(MaterialCapabilities::macos(reduce, contrast), opaque);
        }
        let allowed = MaterialCapabilities::macos(false, false);
        assert!(allowed.window_blur && !allowed.local_blur);
    }

    #[test]
    fn only_window_changes_reset_native_composition() {
        use WindowBackgroundAppearance::{Blurred, Opaque};
        let first = std::cell::Cell::new(MaterialCapabilities::default());
        let second = first.clone();
        let allowed = MaterialCapabilities::macos(false, false);
        let reduced = MaterialCapabilities::macos(true, false);
        let mut modes = Vec::new();
        let mut apply = |next: MaterialCapabilities| next.apply_to(&first, |mode| modes.push(mode));

        assert!(!apply(reduced));
        assert!(apply(allowed));
        assert!(!apply(allowed));
        assert_eq!(first.get(), allowed);
        assert_eq!(second.get(), reduced);
        assert!(apply(MaterialCapabilities {
            local_blur: true,
            ..allowed
        }));
        assert!(apply(reduced));
        assert!(!apply(MaterialCapabilities::macos(false, true)));
        assert!(apply(allowed));
        assert_eq!(modes, [Blurred, Opaque, Blurred]);
    }
}
