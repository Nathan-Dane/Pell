//! Platform controls occupy overlay space only. The client always fills the window.
use super::{
    Palette,
    frame::{GROUP, IDENTITY, TOP},
    surfaces,
};
use gpui::{Div, MouseButton, Pixels, Stateful, Window, div, prelude::*, px};
use pell_design::appearance::SurfaceRole;
use pell_design::placement;
use pell_platform::Caption;

const HEIGHT: f32 = 48.;
const LIGHTS: f32 = 60.;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) struct Islands {
    pub new_note: bool,
    pub identity: bool,
    pub view: bool,
}

#[cfg(windows)]
pub(super) type CaptionKey = (gpui::Size<Pixels>, f32, bool, bool, Islands);

#[derive(Clone, Copy)]
pub(super) struct Chrome {
    pub trailing: Pixels,
    pub leading: Pixels,
    pub show_identity: bool,
    pub depth: Pixels,
    pub edge: Pixels,
    pub gap: Pixels,
    pub button: Pixels,
}

impl Chrome {
    pub(super) fn new_left(self) -> Pixels {
        (self.leading + self.gap).max(self.edge)
    }

    // Exclude the complete island including its inset and disabled controls.
    // Trailing offsets are relative to the inner edge of the native buttons.
    fn drag(self, islands: Islands) -> pell_platform::DragBand {
        let single = self.button + px(2. * pell_design::ISLAND_INSET);
        let leading = if islands.new_note {
            self.new_left()
        } else {
            self.leading
        };
        let trailing = if islands.identity || islands.view {
            if self.leading > px(0.) {
                self.edge
            } else {
                self.gap
            }
        } else {
            px(0.)
        };
        pell_platform::DragBand {
            top: px(TOP),
            bottom: px(TOP + GROUP),
            leading_start: leading,
            leading_end: leading + if islands.new_note { single } else { px(0.) },
            trailing_start: trailing,
            trailing_end: trailing
                + if islands.identity {
                    px(IDENTITY)
                } else if islands.view {
                    single
                } else {
                    px(0.)
                },
        }
    }

    fn regions(
        self,
        width: Pixels,
        native_right: Pixels,
        islands: Islands,
    ) -> impl Iterator<Item = (Pixels, Pixels, Pixels, Pixels)> {
        let band = self.drag(islands);
        let edge = width - native_right;
        let zero = px(0.);
        [
            (self.leading, zero, edge, band.top),
            (self.leading, band.top, band.leading_start, band.bottom),
            (
                band.leading_end,
                band.top,
                edge - band.trailing_end,
                band.bottom,
            ),
            (edge - band.trailing_start, band.top, edge, band.bottom),
            (zero, self.depth, self.leading, band.bottom),
            (edge, self.depth, width, band.bottom),
        ]
        .into_iter()
        .filter(|(left, top, right, bottom)| left < right && top < bottom)
    }

    pub(super) fn layout(caption: Caption, width: Pixels) -> Self {
        let placement::Header { edge, gap, button } = placement::header(width.into());
        let leading = px(if caption == Caption::TrafficLights {
            edge + LIGHTS
                + if width <= px(placement::COMPACT_WIDTH) {
                    10.
                } else {
                    16.
                }
        } else {
            0.
        });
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
        }
    }
}

pub(super) fn window(
    content: Stateful<Div>,
    window: &Window,
    caption: Caption,
    islands: Islands,
    p: Palette,
) -> Div {
    let mut root = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(content);
    if caption == Caption::System {
        return root;
    }
    let width = window.viewport_size().width;
    let layout = Chrome::layout(caption, width);
    let native_right = match caption {
        Caption::Overlay { right, .. } => right,
        _ => px(0.),
    };
    // GPUI can forward native caption presses to the client. Shield the
    // document without consuming OS drag events or wheel scrolling.
    for (x, y, end, bottom) in layout.regions(width, native_right, islands) {
        root = root.child(
            div()
                .absolute()
                .left(x)
                .top(y)
                .w(end - x)
                .h(bottom - y)
                .block_mouse_except_scroll()
                .on_any_mouse_down(move |event, window, _| {
                    window.prevent_default();
                    if caption == Caption::TrafficLights && event.button == MouseButton::Left {
                        if event.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }
                }),
        );
    }
    let mask = surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Window));
    if let Caption::Overlay { right, height } = caption {
        return root.child(
            mask.absolute()
                .top_0()
                .right_0()
                .w(right)
                .h(height)
                .rounded_bl(px(10.))
                .block_mouse_except_scroll(),
        );
    }
    root.child(
        mask.absolute()
            .top_0()
            .left_0()
            .block_mouse_except_scroll()
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .w(layout.leading)
            .h(layout.depth)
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
            self.islands,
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
            let band = Chrome::layout(Caption::System, width).drag(key.4);
            let caption = pell_platform::extend_caption(window, band);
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
        assert!(px(width) - frame.trailing - px(96.) > frame.edge + frame.button + px(8.));
    }
}

#[test]
fn drag_clears_whole_islands_and_reclaims_absent_controls() {
    for width in [430., 740., 5120.] {
        for native in [
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.),
                height: px(32.),
            },
        ] {
            let frame = Chrome::layout(native, px(width));
            let offset = if native == Caption::TrafficLights {
                px(0.)
            } else {
                px(138.)
            };
            let single = frame.button + px(2. * pell_design::ISLAND_INSET);
            let blank = frame.drag(Islands::default());
            assert_eq!(blank.leading_end, frame.leading);
            assert_eq!(blank.trailing_end, px(0.));
            for identity in [true, false] {
                let band = frame.drag(Islands {
                    new_note: true,
                    identity,
                    view: !identity,
                });
                assert_eq!(band.top, px(11.));
                assert_eq!(band.bottom, px(51.));
                assert_eq!(band.leading_start, frame.new_left());
                assert_eq!(band.leading_end, frame.new_left() + single);
                assert_eq!(band.trailing_start + offset, frame.trailing);
                assert_eq!(
                    band.trailing_end + offset,
                    frame.trailing + if identity { px(96.) } else { single }
                );
                assert!(band.leading_end < px(width) - offset - band.trailing_end);
            }
        }
    }
}

#[test]
fn empty_space_above_and_beside_islands_drags_without_covering_controls() {
    for native in [
        Caption::TrafficLights,
        Caption::Overlay {
            right: px(138.),
            height: px(32.),
        },
    ] {
        let frame = Chrome::layout(native, px(430.));
        let win = native != Caption::TrafficLights;
        let right = if win { px(138.) } else { px(0.) };
        let drag = |x: Pixels, y: f32| {
            frame
                .regions(
                    px(430.),
                    right,
                    Islands {
                        new_note: true,
                        identity: true,
                        view: false,
                    },
                )
                .any(|(l, t, r, b)| l <= x && x < r && t <= px(y) && px(y) < b)
        };
        for x in [
            frame.new_left(),
            frame.new_left() + px(33.),
            px(430.) - frame.trailing - px(96.),
            px(430.) - frame.trailing - px(1.),
        ] {
            assert!(drag(x, 9.));
            assert!(!drag(x, 11.));
            assert!(!drag(x, 50.));
        }
        let buttons = px(if win { 410. } else { 22. });
        assert!(!drag(buttons, 18.));
        assert!(drag(buttons, 49.));
        assert!(drag(px(175.), 31.));
        assert!(!drag(px(175.), 51.));
    }
}
