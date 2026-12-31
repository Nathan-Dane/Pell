//! Shared native window lifecycle for the desktop and component gallery.
mod accessibility;
#[cfg(target_os = "linux")]
mod linux_files;
mod materials;
mod quit;
#[cfg(windows)]
mod session;
#[cfg(all(target_os = "macos", feature = "native-checks"))]
#[doc(hidden)]
pub use pell_appkit::test_quit_refused;
#[cfg(all(target_os = "macos", feature = "native-checks"))]
#[doc(hidden)]
pub use quit::mac::send_test_quit;
pub use quit::{CloseOrigin, CloseProgress, QuitHost};
#[cfg(windows)]
pub use session::clear_session_reason;
mod urls;
#[cfg(target_os = "linux")]
pub use linux_files::{RevealOutcome, RevealTarget, reveal_in_file_manager};
pub use materials::{MaterialCapabilities, WindowMaterials, increased_contrast, reduced_motion};
#[cfg(windows)]
pub use pell_windows_caption::show_startup_error;
pub use urls::OpenEvents;

use gpui::{
    App, AppContext, Bounds, Context, Render, TitlebarOptions, Window, WindowBounds, WindowOptions,
    px, size,
};
use std::{cell::Cell, rc::Rc};

pub fn run<V: Render + 'static>(
    title: &'static str,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    let _ = run_window(title, false, None, move |_| build);
}

fn launch_size(accept_files: bool) -> gpui::Size<gpui::Pixels> {
    if accept_files {
        size(px(1080.), px(720.))
    } else {
        size(px(740.), px(510.))
    }
}

#[derive(Debug)]
pub struct WindowOpenFailed;

pub fn run_window<V: Render + 'static, B>(
    title: &'static str,
    accept_files: bool,
    app_id: Option<&'static str>,
    prepare: impl FnOnce(OpenEvents) -> B + 'static,
) -> Result<(), WindowOpenFailed>
where
    B: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
{
    let platform = gpui_platform::current_platform(false);
    #[cfg(target_os = "macos")]
    let text = platform.text_system();
    let application = gpui::Application::with_platform(platform);
    let events = OpenEvents::default();
    if accept_files {
        events.register(&application);
    }
    accessibility::install();
    #[cfg(target_os = "macos")]
    quit::mac::install();
    // Only the Windows desktop reports after the event loop returns.
    let failed = (cfg!(windows) && accept_files).then(|| Rc::new(Cell::new(false)));
    let opening_failed = failed.clone();
    application.run(move |cx: &mut App| {
        let build = prepare(events);
        #[cfg(target_os = "macos")]
        materials::install_text_system(cx, text);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                let quit: fn(&mut App) = |cx| cx.quit();
                #[cfg(target_os = "macos")]
                if quit::mac::closed(quit) {
                    return;
                }
                quit(cx);
            }
        })
        .detach();
        let bounds = Bounds::centered(None, launch_size(accept_files), cx);
        let options = window_options(title, bounds, app_id);
        let opening = cx.open_window(options, move |window, cx| cx.new(|cx| build(window, cx)));
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                if let Some(failed) = opening_failed {
                    failed.set(true);
                } else {
                    eprintln!("Could not open {title}: {error:#}");
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    if failed.is_some_and(|failed| failed.get()) {
        Err(WindowOpenFailed)
    } else {
        Ok(())
    }
}

fn window_options(
    title: &'static str,
    bounds: Bounds<gpui::Pixels>,
    app_id: Option<&'static str>,
) -> WindowOptions {
    WindowOptions {
        app_id: if cfg!(target_os = "linux") {
            app_id.map(str::to_owned)
        } else {
            None
        },
        // The macOS close bridge distinguishes this class from GPUIPanel.
        kind: gpui::WindowKind::Normal,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(430.), px(390.))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: None,
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        ..Default::default()
    }
}

#[test]
fn window_options_forward_the_supplied_app_id_only_on_linux() {
    for app_id in [None, Some("example.app")] {
        let options = window_options("Pell", Bounds::default(), app_id);
        #[cfg(target_os = "linux")]
        assert_eq!(options.app_id.as_deref(), app_id);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(options.app_id, None);
    }
}

/// Veto native close synchronously. Run the decision outside the platform
/// callback, against the live root of this window, even for a clean close.
pub fn guard_close<V: QuitHost>(window: &Window, cx: &Context<V>, request: quit::Request<V>) {
    let handle = window.window_handle().downcast::<V>().expect("window root");
    #[cfg(windows)]
    session::guard(window, handle, cx.to_async());
    #[cfg(target_os = "macos")]
    quit::mac::register(handle, cx.to_async(), request);
    #[cfg(not(target_os = "macos"))]
    window.on_window_should_close(cx, move |_, cx| {
        cx.spawn(async move |cx| {
            // A previous close may already have removed this window.
            let _ = handle.update(cx, |host, window, cx| {
                request(host, window, cx, CloseOrigin::Window)
            });
        })
        .detach();
        false
    });
}

/// Call in the same window update that authorized removal.
pub fn close(window: &mut Window) {
    window.remove_window();
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrimaryPointer {
    Unknown,
    Coarse,
}

/// Report coarse only when the backend identifies the primary pointer as coarse.
pub fn primary_pointer(_window: &Window) -> PrimaryPointer {
    // GPUI reports input events, and the Windows caption adapter reports frame
    // geometry. Neither supplies a classification for the primary pointer.
    PrimaryPointer::Unknown
}

/// Native decorations remain in charge outside supported full-client backends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Caption {
    System,
    TrafficLights,
    Overlay {
        right: gpui::Pixels,
        height: gpui::Pixels,
    },
}

pub fn caption(window: &Window) -> Caption {
    if window.is_fullscreen() {
        Caption::System
    } else if cfg!(target_os = "macos") {
        Caption::TrafficLights
    } else {
        Caption::System
    }
}

/// Bounds of the draggable top surface. Offsets measure inward from
/// the respective edges, excluding any native caption buttons.
#[derive(Clone, Copy)]
pub struct DragBand {
    pub top: gpui::Pixels,
    pub bottom: gpui::Pixels,
    pub leading_start: gpui::Pixels,
    pub leading_end: gpui::Pixels,
    /// Draggable interval between the leading tools and centered tabs.
    pub gap: Option<(gpui::Pixels, gpui::Pixels)>,
    pub trailing_start: gpui::Pixels,
    pub trailing_end: gpui::Pixels,
}

#[cfg(windows)]
pub fn extend_caption(window: &Window, band: DragBand) -> Caption {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return Caption::System;
    };
    let RawWindowHandle::Win32(native) = handle.as_raw() else {
        return Caption::System;
    };
    let scale = window.scale_factor();
    // Round drag areas inward so fractional scaling cannot steal an island edge.
    let start = |value: gpui::Pixels| (f32::from(value) * scale).floor() as i32;
    let end = |value: gpui::Pixels| (f32::from(value) * scale).ceil() as i32;
    let bounds = pell_windows_caption::extend(
        native.hwnd.get(),
        pell_windows_caption::Band {
            top: start(band.top),
            bottom: start(band.bottom),
            leading_start: start(band.leading_start),
            leading_end: end(band.leading_end),
            gap_start: band.gap.map_or(0, |(left, _)| end(left)),
            gap_end: band.gap.map_or(0, |(_, right)| start(right)),
            trailing_start: start(band.trailing_start),
            trailing_end: end(band.trailing_end),
        },
    );
    if bounds.right <= 0 || bounds.height <= 0 {
        return Caption::System;
    }
    Caption::Overlay {
        right: px(bounds.right as f32 / scale),
        height: px(bounds.height as f32 / scale),
    }
}

#[derive(Debug)]
pub struct PickerFailed;

/// Start on the UI thread, then await the native dialog outside its callback.
pub fn pick_file(
    cx: &App,
    save: bool,
    suggestion: Option<(&std::path::Path, Option<&str>)>,
) -> impl Future<Output = Result<Option<std::path::PathBuf>, PickerFailed>> + use<> {
    // The caller checks the suggested folder off the input thread.
    let save_rx = save.then(|| match suggestion {
        Some((folder, name)) => cx.prompt_for_new_path(folder, name),
        None => cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), None),
    });
    let open = (!save).then(|| pick_existing(cx, false));
    async move {
        if let Some(rx) = save_rx {
            return rx
                .await
                .map_err(|_| PickerFailed)?
                .map_err(|_| PickerFailed);
        }
        open.ok_or(PickerFailed)?.await
    }
}

/// Like [`pick_file`], for one existing folder.
pub fn pick_folder(
    cx: &App,
) -> impl Future<Output = Result<Option<std::path::PathBuf>, PickerFailed>> + use<> {
    pick_existing(cx, true)
}

fn pick_existing(
    cx: &App,
    folder: bool,
) -> impl Future<Output = Result<Option<std::path::PathBuf>, PickerFailed>> + use<> {
    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: None,
    });
    async move {
        match paths
            .await
            .map_err(|_| PickerFailed)?
            .map_err(|_| PickerFailed)?
        {
            None => Ok(None),
            Some(mut paths) if paths.len() == 1 => Ok(paths.pop()),
            _ => Err(PickerFailed),
        }
    }
}

pub use pell_clipboard::Error as ClipboardError;

/// Capture on the UI thread. Run the finite text exchange on a background
/// executor because the system can request data from another application.
pub struct Clipboard(isize);

impl Clipboard {
    pub fn for_window(window: &Window) -> Option<Self> {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let handle = HasWindowHandle::window_handle(window).ok()?;
            let RawWindowHandle::Win32(native) = handle.as_raw() else {
                return None;
            };
            Some(Self(native.hwnd.get()))
        }
        #[cfg(target_os = "linux")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let handle = HasWindowHandle::window_handle(window).ok()?;
            // Never route a Wayland client's clipboard to an unrelated DISPLAY.
            match handle.as_raw() {
                RawWindowHandle::Xcb(h) => Some(Self(h.window.get() as isize)),
                RawWindowHandle::Xlib(h) => Some(Self(h.window as isize)),
                _ => None,
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = window;
            Some(Self(0))
        }
    }

    pub fn exchange(self, write: Option<&str>, limit: usize) -> Result<String, ClipboardError> {
        pell_clipboard::exchange(self.0, write, limit)
    }
}

#[test]
fn launch_size_is_larger_only_for_the_desktop() {
    assert_eq!(launch_size(true), size(px(1080.), px(720.)));
    assert_eq!(launch_size(false), size(px(740.), px(510.)));
}
