//! Native composition for one host window. GPUI sizes the background with the
//! content view, so moving between displays needs no cached pixel geometry.
#[cfg(any(target_os = "macos", test))]
use gpui::WindowBackgroundAppearance;
use gpui::{App, Window};

#[cfg(target_os = "macos")]
struct PlatformText(std::sync::Arc<dyn gpui::PlatformTextSystem>);
#[cfg(target_os = "macos")]
impl gpui::Global for PlatformText {}

#[cfg(target_os = "macos")]
pub(super) fn install_text_system(
    cx: &mut App,
    text: std::sync::Arc<dyn gpui::PlatformTextSystem>,
) {
    cx.set_global(PlatformText(text));
}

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
            observe_preferences(async || {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|window, _| {
                    if apply(window, &state) {
                        window.refresh();
                    }
                })
            })
            .await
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

    /// Font and glyph identifiers are local to the platform that shaped them.
    pub fn text_system(&self, _cx: &App) -> Option<std::sync::Arc<dyn gpui::PlatformTextSystem>> {
        #[cfg(target_os = "macos")]
        {
            _cx.try_global::<PlatformText>().map(|text| text.0.clone())
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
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

// A busy GPUI app borrow can fail a window update. Only the owning task's
// cancellation ends observation; every attempt waits for its own timer.
#[cfg(any(target_os = "macos", test))]
async fn observe_preferences<E>(mut tick: impl AsyncFnMut() -> Result<(), E>) {
    loop {
        let _ = tick().await;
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
            local_blur: !reduce_transparency && !increase_contrast,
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

    /// The UI starts its filter only when this offers one.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_macos_offers_window_or_local_blur() {
        let materials = WindowMaterials {};
        assert_eq!(materials.capabilities(), MaterialCapabilities::default());
    }

    #[test]
    fn busy_window_still_receives_the_next_preference_change() {
        use std::{
            cell::Cell,
            future::poll_fn,
            task::{Context, Poll, Waker},
        };
        let current = Cell::new(MaterialCapabilities::macos(false, false));
        let mode = Cell::new(None);
        let mut busy = true;
        let mut observer = std::pin::pin!(observe_preferences(async || {
            let mut waiting = true;
            poll_fn(|_| {
                if std::mem::take(&mut waiting) {
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            if std::mem::take(&mut busy) {
                return Err(());
            }
            MaterialCapabilities::macos(true, false).apply_to(&current, |m| mode.set(Some(m)));
            Ok(())
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(observer.as_mut().poll(&mut cx).is_pending());
        assert!(observer.as_mut().poll(&mut cx).is_pending());
        assert_eq!(mode.get(), None);
        assert!(observer.as_mut().poll(&mut cx).is_pending());
        assert_eq!(mode.get(), Some(WindowBackgroundAppearance::Opaque));
    }

    #[test]
    fn either_accessibility_setting_requires_opaque_surfaces() {
        let opaque = MaterialCapabilities::default();
        assert!(!opaque.window_blur && !opaque.local_blur);
        for (reduce, contrast) in [(true, false), (false, true), (true, true)] {
            assert_eq!(MaterialCapabilities::macos(reduce, contrast), opaque);
        }
        let allowed = MaterialCapabilities::macos(false, false);
        assert!(allowed.window_blur && allowed.local_blur);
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
            local_blur: false,
            ..allowed
        }));
        assert!(apply(reduced));
        assert!(!apply(MaterialCapabilities::macos(false, true)));
        assert!(apply(allowed));
        assert_eq!(modes, [Blurred, Opaque, Blurred]);
    }
}
