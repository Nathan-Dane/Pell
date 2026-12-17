//! Shared native window lifecycle for the desktop and component gallery.
use gpui::{
    App, AppContext, Bounds, Context, Render, TitlebarOptions, Window, WindowBounds, WindowOptions,
    px, size,
};

pub fn run<V: Render + 'static>(
    title: &'static str,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(740.), px(510.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(430.), px(390.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opening = cx.open_window(options, move |window, cx| cx.new(|cx| build(window, cx)));
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                eprintln!("Could not open {title}: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Veto native close synchronously. Run the decision outside the platform
/// callback, against the live root of this window, even for a clean close.
pub fn guard_close<V: Render + 'static>(
    window: &Window,
    cx: &Context<V>,
    request: fn(&mut V, &mut Window, &mut Context<V>),
) {
    let handle = window.window_handle().downcast::<V>().expect("window root");
    window.on_window_should_close(cx, move |_, cx| {
        cx.spawn(async move |cx| {
            // A previous close may already have removed this window.
            let _ = handle.update(cx, request);
        })
        .detach();
        false
    });
}

/// Call in the same window update that authorized removal.
pub fn close(window: &mut Window) {
    window.remove_window();
}

/// Window composition and effects on individual surfaces are independent.
pub enum Surface {
    Window,
    Local,
}

pub enum Backdrop {
    Opaque,
}

pub fn backdrop(surface: Surface) -> Backdrop {
    match surface {
        Surface::Window => Backdrop::Opaque,
        Surface::Local => Backdrop::Opaque,
    }
}
