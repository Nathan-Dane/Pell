//! Platform controls occupy overlay space only. The client always fills the window.
use super::window_palette;
use gpui::{Div, MouseButton, Pixels, Stateful, Window, div, prelude::*, px, rgb};
use pell_platform::Caption;

const HEIGHT: f32 = 48.;
const DRAG: f32 = 80.;
const LIGHTS: f32 = 60.;

#[derive(Clone, Copy)]
pub(super) struct Chrome {
    pub trailing: Pixels,
    pub leading: Pixels,
    pub show_identity: bool,
    pub depth: Pixels,
    pub edge: Pixels,
    pub gap: Pixels,
    pub button: Pixels,
    drag_left: Pixels,
}

impl Chrome {
    pub(super) fn layout(caption: Caption, width: Pixels) -> Self {
        let (edge, gap, button) = if width <= px(630.) {
            (4., 3., 26.)
        } else if width <= px(930.) {
            (10., 7., 30.)
        } else {
            (14., 10., 32.)
        };
        let leading = px(if caption == Caption::TrafficLights {
            edge + LIGHTS + if width <= px(630.) { 10. } else { 16. }
        } else {
            0.
        });
        // Leave room for a leading action and a trailing view island at minimum width.
        let left = leading + px(64.);
        let right = (width - px(114. + DRAG)).max(left);
        let (trailing, depth, show_identity) = match caption {
            Caption::System => (px(edge), px(0.), !cfg!(windows)),
            Caption::TrafficLights => (px(edge), px(HEIGHT), true),
            Caption::Overlay { right, height } => (right + px(gap), height, true),
        };
        Self {
            trailing,
            edge: px(edge),
            gap: px(gap),
            button: px(button),
            leading,
            show_identity,
            depth,
            drag_left: ((width - px(DRAG)) / 2.).clamp(left, right),
        }
    }
}

pub(super) fn window(content: Stateful<Div>, window: &Window, caption: Caption) -> Div {
    let root = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(content);
    if let Caption::Overlay { right, height } = caption {
        // Keep scrolled content legible beside the system-owned glyphs.
        return root.child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(right)
                .h(height)
                .bg(rgb(window_palette(window).paper))
                .rounded_bl(px(10.))
                .block_mouse_except_scroll(),
        );
    }
    if caption == Caption::System {
        return root;
    }
    let layout = Chrome::layout(caption, window.viewport_size().width);
    let drag = div()
        .absolute()
        .top_0()
        .left(layout.drag_left)
        .w(px(DRAG))
        .h(px(28.))
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, move |event, window, _| {
            window.prevent_default();
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        });
    // Preserve wheel access through the backing without selecting underneath.
    root.child(drag).child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .block_mouse_except_scroll()
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .w(layout.leading)
            .h(layout.depth)
            .bg(rgb(window_palette(window).paper))
            .rounded_br(px(10.)),
    )
}

#[test]
fn native_decorations_reserve_no_client_space() {
    for width in [430., 740., 5120.] {
        let frame = Chrome::layout(Caption::System, px(width));
        assert_eq!((frame.leading, frame.depth), (px(0.), px(0.)));
        assert_eq!((frame.leading + frame.gap).max(frame.edge), frame.edge);
        #[cfg(target_os = "windows")]
        assert!(!frame.show_identity);
        let mac = Chrome::layout(Caption::TrafficLights, px(width));
        assert!(mac.drag_left >= mac.leading + px(64.));
    }
}

#[test]
fn header_buttons_follow_window_width_without_affecting_the_document() {
    for (width, edge, gap, button) in [
        (430., 4., 3., 26.),
        (630., 4., 3., 26.),
        (631., 10., 7., 30.),
        (930., 10., 7., 30.),
        (931., 14., 10., 32.),
    ] {
        for caption in [Caption::TrafficLights, Caption::System] {
            let frame = Chrome::layout(caption, px(width));
            assert_eq!(
                (frame.edge, frame.gap, frame.button),
                (px(edge), px(gap), px(button))
            );
            assert!(frame.drag_left + px(DRAG + 100.) <= px(width));
        }
    }
}

impl super::Host {
    pub(super) fn chrome(&self, window: &Window) -> Chrome {
        Chrome::layout(self.caption, window.viewport_size().width)
    }

    #[cfg(windows)]
    pub(super) fn sync_caption(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        let key = (
            window.viewport_size(),
            window.scale_factor(),
            window.is_maximized(),
            window.is_fullscreen(),
        );
        if self.caption_key == Some(key) {
            return;
        }
        self.caption_key = Some(key);
        if window.is_fullscreen() {
            self.caption = Caption::System;
            return;
        }
        let host = cx.weak_entity();
        // Changes to the nonclient area can synchronously resize this window.
        // Leave the render pass and release the entity before calling the OS.
        window.defer(cx, move |window, cx| {
            if window.is_fullscreen() || host.upgrade().is_none() {
                return;
            }
            let width = window.viewport_size().width;
            let gap = Chrome::layout(Caption::System, width).gap;
            let caption = pell_platform::extend_caption(
                window,
                gpui::size(px(DRAG), px(28.)),
                px(106.) + gap,
            );
            // The OS can resize synchronously while GPUI is updating this
            // window. Reconcile any missed bounds notification before paint.
            if window.bounds().size != window.viewport_size() {
                window.bounds_changed(cx);
            }
            let _ = host.update(cx, |host, cx| {
                if host.caption_key == Some(key) && host.caption != caption {
                    host.caption = caption;
                    cx.notify();
                }
            });
        });
    }
}

#[test]
fn native_overlay_excludes_only_its_measured_width() {
    for (width, gap) in [(430., 3.), (740., 7.), (1024., 10.)] {
        let native = Caption::Overlay {
            right: px(120.5),
            height: px(28.),
        };
        let frame = Chrome::layout(native, px(width));
        let stock = Chrome::layout(Caption::System, px(width));
        assert_eq!(frame.leading, px(0.));
        assert_eq!(frame.trailing, px(120.5 + gap));
        assert_eq!(frame.depth, px(28.));
        assert!(frame.show_identity);
        assert_eq!((frame.edge, frame.button), (stock.edge, stock.button));
        assert!(px(width) - frame.trailing - px(96.) > frame.edge + frame.button + px(8. + DRAG));
    }
}
