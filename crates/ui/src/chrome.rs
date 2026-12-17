//! The operating system draws all caption buttons. Only native Mac traffic
//! lights occupy space inside the client, above the document viewport.
use super::window_palette;
use gpui::{Div, MouseButton, Pixels, Stateful, Window, div, prelude::*, px, rgb};
use pell_platform::Caption;

const HEIGHT: f32 = 48.;
const DRAG: f32 = 80.;
const LIGHTS: f32 = 60.;

#[derive(Clone, Copy)]
pub(super) struct Chrome {
    pub leading: Pixels,
    pub show_identity: bool,
    pub depth: Pixels,
    pub edge: Pixels,
    pub gap: Pixels,
    pub button: Pixels,
    drag_left: Pixels,
}

impl Chrome {
    pub fn new(window: &Window) -> Self {
        Self::layout(pell_platform::caption(window), window.viewport_size().width)
    }

    fn layout(caption: Caption, width: Pixels) -> Self {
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
        Self {
            edge: px(edge),
            gap: px(gap),
            button: px(button),
            leading,
            show_identity: !cfg!(target_os = "windows"),
            depth: px(if caption == Caption::System {
                0.
            } else {
                HEIGHT
            }),
            drag_left: ((width - px(DRAG)) / 2.).clamp(left, right),
        }
    }
}

pub(super) fn window(content: Stateful<Div>, window: &Window) -> Div {
    let root = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(content);
    let caption = pell_platform::caption(window);
    if caption == Caption::System {
        return root;
    }
    let layout = Chrome::new(window);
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
