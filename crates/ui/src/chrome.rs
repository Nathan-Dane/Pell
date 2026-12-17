//! Non-scrolling window controls. Pane renderers never position native chrome.
use super::{Host, Screen, clear_focus_cues, window_palette};
use gpui::{
    Context, Div, MouseButton, Pixels, Role, Stateful, Window, WindowControlArea as Area, div,
    prelude::*, px, rgb,
};
use pell_platform::Caption;
use pell_views::presentation::{CLOSE_WINDOW, MAXIMIZE, MINIMIZE, RESTORE};

const HEIGHT: f32 = 48.;
const DRAG: f32 = 80.;
const LIGHTS: f32 = 60.;

#[derive(Clone, Copy)]
pub(super) struct Chrome {
    pub leading: Pixels,
    pub trailing: Pixels,
    pub depth: Pixels,
    pub edge: Pixels,
    pub gap: Pixels,
    pub button: Pixels,
    pitch: Pixels,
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
        let pitch = if width <= px(520.) {
            21.
        } else if width <= px(770.) {
            27.
        } else {
            37.
        };
        let leading = px(if caption == Caption::TrafficLights {
            edge + LIGHTS + if width <= px(630.) { 10. } else { 16. }
        } else {
            0.
        });
        let trailing = px(if caption == Caption::Windows {
            edge + pitch * 3.
        } else {
            0.
        });
        // Leave room for a leading action and a trailing view island at minimum width.
        let left = leading + px(64.);
        let right = (width - trailing - px(114. + DRAG)).max(left);
        Self {
            edge: px(edge),
            gap: px(gap),
            button: px(button),
            pitch: px(pitch),
            leading,
            trailing,
            depth: px(if caption == Caption::System {
                0.
            } else {
                HEIGHT
            }),
            drag_left: ((width - px(DRAG)) / 2.).clamp(left, right),
        }
    }
}

pub(super) fn window(content: Stateful<Div>, window: &Window, cx: &Context<Host>) -> Div {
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
            if caption == Caption::TrafficLights {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            }
        });
    if caption == Caption::TrafficLights {
        // A local backing keeps scrolled text out from under native traffic lights.
        return root.child(drag).child(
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
        );
    }
    let p = window_palette(window);
    let restored = !window.is_maximized();
    let controls = [
        (Area::Min, MINIMIZE, "\u{e921}"),
        (
            Area::Max,
            if restored { MAXIMIZE } else { RESTORE },
            if restored { "\u{e922}" } else { "\u{e923}" },
        ),
        (Area::Close, CLOSE_WINDOW, "\u{e8bb}"),
    ];
    let mut cluster = div()
        .absolute()
        .top_0()
        .right_0()
        .flex()
        .bg(rgb(p.paper))
        .rounded_bl(px(8.));
    for (index, (area, label, glyph)) in controls.into_iter().enumerate() {
        let host = cx.weak_entity();
        // Windows handles non-client releases (including Snap and WM_CLOSE).
        // A second pointer click handler would execute the command twice.
        let item = div()
            .id(("caption", index))
            .role(Role::Button)
            .aria_label(label)
            .w(layout.pitch + if index == 2 { layout.edge } else { px(0.) })
            .pr(if index == 2 { layout.edge } else { px(0.) })
            .pt(px(14.))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .font_family("Segoe MDL2 Assets")
            .text_size(px(13.))
            .text_color(rgb(p.ink))
            .hover(move |el| {
                if matches!(area, Area::Close) {
                    el.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                } else {
                    el.bg(rgb(p.hover))
                }
            })
            .block_mouse_except_scroll()
            .window_control_area(area)
            .capture_any_mouse_down(cx.listener(clear_focus_cues))
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_a11y_action(
                gpui::accesskit::Action::Click,
                move |_, window, cx| match area {
                    Area::Min => window.minimize_window(),
                    Area::Max => pell_platform::toggle_maximize(window),
                    Area::Close => {
                        let _ = host.update(cx, |host, cx| {
                            if matches!(&host.screen, Screen::Example(p) if p.is_editable()) {
                                host.request_close(window, cx);
                            } else {
                                pell_platform::close(window);
                            }
                        });
                    }
                    _ => {}
                },
            )
            .child(glyph);
        cluster = cluster.child(item);
    }
    root.child(drag.window_control_area(Area::Drag))
        .child(cluster)
}

#[test]
fn compact_drag_patch_clears_captions_and_document_actions() {
    for caption in [Caption::Windows, Caption::TrafficLights] {
        for width in [430., 740., 5120.] {
            let frame = Chrome::layout(caption, px(width));
            assert!(frame.drag_left >= frame.leading + px(64.));
            assert!(frame.drag_left + px(DRAG + 64.) <= px(width) - frame.trailing);
        }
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
        for caption in [Caption::Windows, Caption::TrafficLights, Caption::System] {
            let frame = Chrome::layout(caption, px(width));
            assert_eq!(
                (frame.edge, frame.gap, frame.button),
                (px(edge), px(gap), px(button))
            );
            assert!(frame.drag_left + px(DRAG + 100.) <= px(width) - frame.trailing);
        }
    }
}
