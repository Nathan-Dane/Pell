//! Native composition for one host window. GPUI sizes the background with the
//! content view, so moving between displays needs no cached pixel geometry.
#[cfg(any(target_os = "macos", test))]
use gpui::WindowBackgroundAppearance;
use gpui::{App, Window};

mod preferences;
#[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
use preferences::Preferences;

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

/// The setting belongs to the system, so every window shares its last sample.
#[cfg(target_os = "macos")]
static INCREASED_CONTRAST: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the system asks for more contrast, as of the last sample by
/// [`WindowMaterials`]. Only macOS reports it. GPUI has no contrast signal, and
/// Pell reads none from Windows or Linux yet, so those keep standard borders.
pub fn increased_contrast() -> bool {
    #[cfg(target_os = "macos")]
    {
        INCREASED_CONTRAST.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
static REDUCED_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The last macOS Reduce Motion sample from [`WindowMaterials`]. Returns false
/// before the first sample and on unsupported platforms, including Windows and
/// Linux. Callers combine this with GPUI's app preference.
pub fn reduced_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// What one window last applied.
#[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
#[derive(Default)]
struct Applied {
    /// Whether this window may ever blur.
    #[cfg(any(target_os = "macos", test))]
    translucent: bool,
    #[cfg(any(target_os = "macos", test))]
    force_opaque: std::cell::Cell<bool>,
    #[cfg(any(target_os = "macos", test))]
    capabilities: std::cell::Cell<MaterialCapabilities>,
    #[cfg(any(target_os = "macos", test))]
    increased_contrast: std::cell::Cell<bool>,
    #[cfg(any(target_os = "macos", test))]
    reduced_transparency: std::cell::Cell<bool>,
    preferences: std::cell::Cell<Preferences>,
    #[cfg(target_os = "linux")]
    motion: std::cell::Cell<preferences::LinuxMotion>,
    #[cfg(target_os = "linux")]
    monitor: std::cell::Cell<Option<gpui::Task<()>>>,
}

#[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
impl Applied {
    fn update_preferences(&self, sample: Preferences) -> bool {
        let previous = self.preferences.get();
        let next = previous.merge(sample);
        self.preferences.set(next);
        next.changed_from(previous)
    }

    #[cfg(any(target_os = "macos", test))]
    /// Whether the window needs another frame. Contrast and motion changes
    /// also redraw windows that are already opaque.
    fn update(
        &self,
        reduce_transparency: bool,
        increase_contrast: bool,
        sample: Preferences,
        set_mode: impl FnOnce(WindowBackgroundAppearance),
    ) -> bool {
        self.reduced_transparency.set(reduce_transparency);
        let contrast = self.increased_contrast.replace(increase_contrast) != increase_contrast;
        let preferences = self.update_preferences(sample);
        self.apply_surfaces(set_mode) || contrast || preferences
    }

    #[cfg(any(target_os = "macos", test))]
    fn apply_surfaces(&self, set_mode: impl FnOnce(WindowBackgroundAppearance)) -> bool {
        let next = if self.translucent && !self.force_opaque.get() {
            MaterialCapabilities::macos(
                self.reduced_transparency.get(),
                self.increased_contrast.get(),
            )
        } else {
            MaterialCapabilities::default()
        };
        next.apply_to(&self.capabilities, set_mode)
    }
}

/// Keep on the window root. Dropping the root cancels preference monitoring.
pub struct WindowMaterials {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    current: std::rc::Rc<Applied>,
    #[cfg(any(target_os = "macos", windows))]
    _monitor: gpui::Task<()>,
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    _activation: gpui::Subscription,
}

impl WindowMaterials {
    /// Attach once during construction, before the first frame. A window that is
    /// not `translucent` stays opaque and still follows contrast and motion settings.
    #[cfg(any(target_os = "macos", windows))]
    pub fn new<T: 'static>(_translucent: bool, window: &mut Window, cx: &gpui::Context<T>) -> Self {
        use std::{rc::Rc, time::Duration};

        #[cfg(windows)]
        let current = Rc::new(Applied::default());
        #[cfg(target_os = "macos")]
        let current = Rc::new(Applied {
            translucent: _translucent,
            ..Applied::default()
        });
        apply(window, &current);

        // Both paths read and apply synchronously on the foreground thread.
        // A queued callback cannot extend the lifetime of the host.
        let state = Rc::downgrade(&current);
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if window.is_window_active() {
                refresh(window, &state);
            }
        });
        let state = Rc::downgrade(&current);
        let monitor = window.spawn(cx, async move |cx| {
            observe_preferences(async || {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|window, _| refresh(window, &state))
            })
            .await
        });
        Self {
            current,
            _monitor: monitor,
            _activation: activation,
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    pub fn new(_translucent: bool, _window: &Window, _cx: &App) -> Self {
        Self {}
    }

    /// The window can opt out of both blur layers. Removing that restriction
    /// restores blur only when the current system preferences allow it.
    pub fn set_force_opaque(&self, _opaque: bool, _window: &Window) {
        #[cfg(target_os = "macos")]
        if self.current.force_opaque.replace(_opaque) != _opaque {
            self.current
                .apply_surfaces(|mode| _window.set_background_appearance(mode));
        }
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
            self.current.capabilities.get()
        }
        #[cfg(not(target_os = "macos"))]
        {
            MaterialCapabilities::default()
        }
    }
}

// A busy GPUI app borrow can fail a window update. Only the owning task's
// cancellation ends observation; every attempt waits for its own timer.
#[cfg(any(target_os = "macos", windows, test))]
async fn observe_preferences<E>(mut tick: impl AsyncFnMut() -> Result<(), E>) {
    loop {
        let _ = tick().await;
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
fn sample_if_live(state: &std::rc::Weak<Applied>, sample: impl FnOnce(&Applied) -> bool) -> bool {
    state.upgrade().is_some_and(|current| sample(&current))
}

#[cfg(any(target_os = "macos", windows))]
fn refresh(window: &mut Window, state: &std::rc::Weak<Applied>) {
    if sample_if_live(state, |current| apply(window, current)) {
        window.refresh();
    }
}

#[cfg(windows)]
fn apply(_window: &Window, applied: &Applied) -> bool {
    applied.update_preferences(Preferences::windows(
        pell_windows_caption::caret_blink_time(),
        pell_windows_caption::client_area_animation(),
    ))
}

#[cfg(target_os = "macos")]
fn apply(window: &Window, applied: &Applied) -> bool {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    let contrast = workspace.accessibilityDisplayShouldIncreaseContrast();
    let motion = workspace.accessibilityDisplayShouldReduceMotion();
    REDUCED_MOTION.store(motion, std::sync::atomic::Ordering::Relaxed);
    INCREASED_CONTRAST.store(contrast, std::sync::atomic::Ordering::Relaxed);
    applied.update(
        workspace.accessibilityDisplayShouldReduceTransparency(),
        contrast,
        Preferences::macos(motion, pell_appkit::prefers_non_blinking_caret()),
        |mode| window.set_background_appearance(mode),
    )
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

    fn motion_sample(value: bool) -> Preferences {
        Preferences {
            reduce_motion: Some(value),
            ..Default::default()
        }
    }

    /// The UI starts its filter only when this offers one.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_macos_offers_window_or_local_blur() {
        #[cfg(not(any(target_os = "linux", windows)))]
        let materials = WindowMaterials {};
        #[cfg(any(target_os = "linux", windows))]
        let materials = WindowMaterials {
            current: Default::default(),
            #[cfg(windows)]
            _monitor: gpui::Task::ready(()),
            _activation: gpui::Subscription::new(|| {}),
        };
        assert_eq!(materials.capabilities(), MaterialCapabilities::default());
        assert!(!increased_contrast());
        assert!(!reduced_motion());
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
    fn stored_opacity_survives_system_changes_and_never_weakens_them() {
        let applied = Applied {
            translucent: true,
            ..Default::default()
        };
        let update = |reduce, contrast| {
            applied.update(reduce, contrast, motion_sample(false), |_| {});
            applied.capabilities.get()
        };
        let opaque = MaterialCapabilities::default();
        let blurred = MaterialCapabilities::macos(false, false);
        assert_eq!(update(false, false), blurred);
        applied.force_opaque.set(true);
        assert_eq!(update(false, false), opaque);
        assert_eq!(update(true, true), opaque);
        assert_eq!(update(false, false), opaque);
        applied.force_opaque.set(false);
        assert_eq!(update(true, false), opaque);
        assert_eq!(update(false, true), opaque);
        assert_eq!(update(false, false), blurred);
    }

    #[test]
    fn contrast_redraws_a_window_that_is_already_opaque() {
        for translucent in [true, false] {
            let applied = Applied {
                translucent,
                ..Applied::default()
            };
            let update = |reduce, contrast| {
                applied.update(reduce, contrast, motion_sample(false), |mode| {
                    assert!(
                        translucent,
                        "an opaque window keeps its background: {mode:?}"
                    );
                })
            };
            update(true, false);
            assert!(!update(true, false));
            assert!(update(true, true));
            assert!(applied.increased_contrast.get());
            assert!(!update(true, true));
            assert_eq!(applied.capabilities.get(), MaterialCapabilities::default());
            assert!(update(true, false));
            assert!(!applied.increased_contrast.get());
            // Clearing both offers blur only where the window asked for it.
            assert_eq!(update(false, false), translucent);
            assert_eq!(applied.capabilities.get().window_blur, translucent);
        }
    }

    #[test]
    fn motion_redraws_each_window_once_without_changing_composition() {
        let opaque = Applied::default();
        let blurred = Applied {
            translucent: true,
            ..Applied::default()
        };
        let unchanged = |mode| panic!("unexpected background change: {mode:?}");
        assert!(opaque.update(false, false, motion_sample(true), unchanged));
        assert!(blurred.update(false, false, motion_sample(true), |mode| {
            assert_eq!(mode, WindowBackgroundAppearance::Blurred);
        }));
        for window in [&opaque, &blurred] {
            assert_eq!(window.preferences.get().reduce_motion, Some(true));
            assert!(!window.update(false, false, motion_sample(true), unchanged));
        }

        for motion in [false, true] {
            for window in [&opaque, &blurred] {
                assert!(window.update(false, false, motion_sample(motion), unchanged));
                assert_eq!(window.preferences.get().reduce_motion, Some(motion));
                assert!(!window.increased_contrast.get());
                assert!(!window.update(false, false, motion_sample(motion), unchanged));
            }
        }
        assert!(opaque.update(false, true, motion_sample(true), unchanged));
        assert_eq!(opaque.preferences.get().reduce_motion, Some(true));
        assert!(opaque.update(false, true, motion_sample(false), unchanged));
        assert!(opaque.increased_contrast.get());
        assert!(!opaque.update(false, true, motion_sample(false), unchanged));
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
