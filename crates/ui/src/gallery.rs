//! The original Controls gallery and its sample reset behavior.
pub(crate) mod appearance;
mod markdown;
pub(super) mod patterns;
pub(super) mod review;
pub(super) mod table;
pub(super) mod workspace;

use super::{
    ButtonKind, Host, Palette, Screen, application, button,
    chrome::Chrome,
    controls::{Face, keyboard_cue},
    heading, island, modal,
};
use gpui::{
    Context, Div, ElementId, Pixels, Point, ScrollEvent, Stateful, Window, div, prelude::*, px, rgb,
};
use pell_design::placement::{GROUP, TOP};
use pell_platform::Caption;
use pell_views::presentation::{Content, Control, Intent, Presentation, Presenter};

#[derive(Clone, Copy)]
struct DiscardTarget {
    serial: u64,
    generation: usize,
    intent: Intent,
}

impl DiscardTarget {
    fn element_id(self, name: &'static str) -> ElementId {
        (
            ElementId::from((name, self.serial)),
            self.generation.to_string(),
        )
            .into()
    }

    fn is_current(self, serial: u64, presenter: &Presenter) -> bool {
        self.serial == serial && presenter.accepts_example_reset(self.intent)
    }
}

impl Host {
    pub(super) fn gallery_controls(
        &mut self,
        p: Palette,
        view: Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Content::Gallery {
            title,
            appearance,
            help,
            commands,
            example,
            task,
            discard,
            discard_generation,
        } = view.content
        else {
            unreachable!("Controls requires a gallery presentation");
        };
        self.patterns
            .get_or_insert_with(|| Box::new(patterns::Gallery::new(cx)));
        if self.showing_gallery_panel() {
            // Keep the gallery heading without mounting background tab stops.
            let (top, padding) = controls_scroll_insets(self.caption, self.chrome(window));
            return div()
                .id("passive-gallery")
                .size_full()
                .p_6()
                .pt(top + padding)
                .text_color(rgb(p.ink))
                .flex()
                .flex_col()
                .gap_5()
                .child(
                    div()
                        .text_size(px(28.))
                        .child(gpui::Text::new_inaccessible(title.into())),
                )
                .child(
                    div()
                        .text_size(px(pell_design::LABEL_SIZE))
                        .text_color(rgb(p.quiet))
                        .child(gpui::Text::new_inaccessible(help.into())),
                );
        }
        if self.showing_pattern() {
            return self.gallery_pattern(p, window, cx);
        }
        let gallery = self.patterns.as_mut().expect("Controls gallery");
        let caption = self.caption;
        let width = window.viewport_size().width;
        let chrome = Chrome::layout(caption, width);
        let (top, padding) = controls_scroll_insets(caption, chrome);
        let reveal = gallery.reveal_on_change(window, &self.buttons, top);
        let root = div()
            .id("controls-scroll")
            .absolute()
            .top(top)
            .bottom_0()
            .left_0()
            .right_0()
            .overflow_y_scroll()
            .track_scroll(&gallery.launch_scroll)
            .p_6()
            .pt(padding)
            .flex()
            .flex_col()
            .gap_5();
        let serial = gallery.serial;
        let section = |id: &'static str, label: &'static str| {
            div()
                .text_size(px(pell_design::LABEL_SIZE))
                .text_color(rgb(p.quiet))
                .child(gpui::text!(id = id, label))
        };
        let scroll = gallery.launch_scroll.clone();
        let appearance = self.gallery_appearance(p, *appearance, reveal, &scroll, serial, cx);
        let commands_row = self.gallery_control_group(
            p,
            view.modes.into_iter().chain([view.undo]),
            reveal,
            &scroll,
            cx,
        );
        let task_focus = [task.id, discard.id]
            .iter()
            .position(|&id| reveal == Some(patterns::Key::Control(id)));
        let reset = self.gallery_discard(p, discard, discard_generation, task.id, serial, cx);
        let controls = root
            .child(heading(title).text_size(px(28.)))
            .child(section("help", help))
            .child(appearance)
            .child(section("commands", commands))
            .child(div().flex().child(commands_row))
            .child(section("example", example))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.tracked_button(p, task, Face::Label, cx))
                    .child(island(p).child(reset))
                    .when_some(task_focus, |row, i| {
                        patterns::reveal_control(row, i, &scroll)
                    }),
            )
            .child(self.pattern_launchers(p, reveal, cx))
            .child(self.gallery_panel_launcher(p, reveal, cx))
            .child(markdown::icons(p));
        application("surface", p)
            .relative()
            .track_focus(&self.focus)
            .child(controls)
            .when(top > px(0.), |root| {
                root.on_scroll(cx.listener(move |_, event: &ScrollEvent, window, cx| {
                    if !is_controls_caption_gap(caption, chrome, width, top, event.position) {
                        return;
                    }
                    let delta = event.delta.pixel_delta(window.line_height());
                    // Match GPUI's vertical scroller, which accepts horizontal-only deltas too.
                    let dy = if delta.y == px(0.) { delta.x } else { delta.y };
                    let mut offset = scroll.offset();
                    let next = (offset.y + dy).clamp(-scroll.max_offset().y, px(0.));
                    if next != offset.y {
                        offset.y = next;
                        scroll.set_offset(offset);
                        cx.notify();
                    }
                }))
            })
    }

    fn gallery_discard(
        &mut self,
        p: Palette,
        item: Control,
        generation: Option<usize>,
        task: super::ControlId,
        serial: u64,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (Some(intent), Some(generation)) = (item.activation, generation) else {
            return button(false, cx, p, item.id, item.label, ButtonKind::Disabled)
                .child(item.label);
        };
        let key = (item.id.0, generation);
        let target = modal::Target::Gallery(serial, patterns::Key::Control(key));
        let discard = DiscardTarget {
            serial,
            generation,
            intent,
        };
        let focus = self.button_focus(item.id, cx).clone();
        let current = move |host: &Host| {
            host.dialog.is_none()
                && host.panel.is_none()
                && !host.showing_pattern()
                && matches!((&host.patterns, host.sessions.active()),
                    (Some(gallery), Some(Screen::Example(p))) if discard.is_current(gallery.serial, p))
        };
        let activate = move |host: &mut Host, window: &mut Window, cx: &mut Context<Host>| {
            if current(host) {
                host.modal_press = None;
                host.activate(item.id, intent, window, cx);
                // Discard leaves the tab order on this redraw.
                if let Some(task) = host.buttons.get(&task) {
                    window.focus(task, cx);
                }
            }
        };
        let host = cx.weak_entity();
        let face = button(
            false,
            cx,
            p,
            discard.element_id(item.id.0),
            item.label,
            ButtonKind::Destructive,
        )
        .capture_any_mouse_down(cx.listener(move |host, _, window, cx| {
            // A stale enabled hitbox can receive a press before the next redraw.
            if !current(host) {
                host.modal_press = None;
                window.prevent_default();
                cx.stop_propagation();
            }
        }))
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| activate(host, window, cx));
        })
        .child(item.label);
        let face = keyboard_cue(
            face,
            self.tab_navigation,
            p,
            ButtonKind::Destructive,
            &focus,
        );
        self.guarded_action_when(face, target, &focus, cx, current, activate)
    }

    fn gallery_control_group(
        &mut self,
        p: Palette,
        controls: impl IntoIterator<Item = Control>,
        reveal: Option<patterns::Key>,
        scroll: &gpui::ScrollHandle,
        cx: &Context<Self>,
    ) -> Div {
        let mut row = island(p).max_w_full();
        for (index, item) in controls.into_iter().enumerate() {
            if reveal == Some(patterns::Key::Control(item.id)) {
                row = patterns::reveal_control(row, index, scroll);
            }
            row = row.child(
                self.tracked_button(p, item, Face::Label, cx)
                    .max_w_full()
                    .whitespace_normal(),
            );
        }
        row
    }
}

fn controls_scroll_insets(caption: Caption, chrome: Chrome) -> (Pixels, Pixels) {
    let top = if caption == Caption::System {
        px(0.)
    } else {
        chrome.depth.max(px(TOP + GROUP))
    };
    // Keep the initial heading at its original client position when it fits below the caption.
    (top, (px(60.) - top).max(px(0.)))
}

fn is_controls_caption_gap(
    caption: Caption,
    chrome: Chrome,
    width: Pixels,
    top: Pixels,
    position: Point<Pixels>,
) -> bool {
    // The inset scroller handles its own events below the strip.
    if position.y >= top {
        return false;
    }
    // Shield the full native button bounds, including the rounded mask corners.
    match caption {
        Caption::System => false,
        Caption::TrafficLights => position.x >= chrome.leading || position.y >= chrome.depth,
        Caption::Overlay { right, height } => position.x < width - right || position.y >= height,
    }
}

#[test]
fn controls_caption_wheel_routes_only_the_empty_client_strip() {
    let width = px(430.);
    for (caption, gap_x, button_x) in [
        (
            Caption::Overlay {
                right: px(140.),
                height: px(32.),
            },
            289.,
            290.,
        ),
        (Caption::TrafficLights, 74., 73.),
    ] {
        let chrome = Chrome::layout(caption, width);
        let (top, _) = controls_scroll_insets(caption, chrome);
        let routes = |x, y| is_controls_caption_gap(caption, chrome, width, top, gpui::point(x, y));
        assert!(routes(px(gap_x), px(12.)));
        assert!(!routes(px(button_x), px(12.)));
        assert!(!routes(px(button_x), chrome.depth - px(1.)));
        if caption == Caption::TrafficLights {
            // The scroller starts exactly at the bottom of the native buttons.
            assert_eq!(top, chrome.depth);
            assert!(!routes(px(button_x), chrome.depth));
        } else {
            assert!(routes(px(button_x), chrome.depth));
        }
        assert!(routes(px(gap_x), top - px(1.)));
        assert!(!routes(px(gap_x), top));
    }
    let caption = Caption::System;
    let chrome = Chrome::layout(caption, width);
    let (top, _) = controls_scroll_insets(caption, chrome);
    assert!(!is_controls_caption_gap(
        caption,
        chrome,
        width,
        top,
        gpui::point(px(100.), px(12.)),
    ));
}

#[test]
fn controls_scrollport_clears_the_caption_without_moving_the_initial_heading() {
    let width = px(430.);
    for (caption, expected_top, expected_heading) in [
        (Caption::System, px(0.), px(60.)),
        (
            Caption::TrafficLights,
            px(TOP + GROUP).max(px(48.)),
            px(60.),
        ),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(32.),
            },
            px(TOP + GROUP),
            px(60.),
        ),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(68.),
            },
            px(68.),
            px(68.),
        ),
    ] {
        let (top, padding) = controls_scroll_insets(caption, Chrome::layout(caption, width));
        assert_eq!(top, expected_top);
        assert_eq!(top + padding, expected_heading);
    }
}

#[test]
fn gallery_discard_retires_accessibility_targets_on_pattern_return_and_reset() {
    use pell_views::presentation::{Gallery, State};

    let mut presenter = Presenter::gallery(Gallery::default());
    let Content::Gallery { task, .. } = presenter.present().content else {
        unreachable!("expected Controls gallery");
    };
    presenter.activate(task.activation.expect("toggle task"));
    let Content::Gallery {
        discard,
        discard_generation,
        ..
    } = presenter.present().content
    else {
        unreachable!("expected Controls gallery");
    };
    let before_pattern = DiscardTarget {
        serial: 0,
        generation: discard_generation.expect("discard generation"),
        intent: discard.activation.expect("discard changes"),
    };
    assert!(before_pattern.is_current(0, &presenter));

    let returned = DiscardTarget {
        serial: 2,
        ..before_pattern
    };
    assert_ne!(
        before_pattern.element_id(discard.id.0),
        returned.element_id(discard.id.0)
    );
    assert!(!before_pattern.is_current(returned.serial, &presenter));
    let Content::Gallery { task, .. } = presenter.present().content else {
        unreachable!("expected Controls gallery");
    };
    assert!(matches!(task.state, State::Checked(true)));

    assert!(returned.is_current(returned.serial, &presenter));
    presenter.activate(returned.intent);
    // The enabled AccessKit node can still be dispatched before repaint.
    assert!(!returned.is_current(returned.serial, &presenter));
    let Content::Gallery { task, discard, .. } = presenter.present().content else {
        unreachable!("expected Controls gallery");
    };
    assert!(matches!(task.state, State::Checked(false)));
    assert!(task.activation.is_some());
    assert!(discard.activation.is_none());
}

#[test]
fn gallery_theme_overrides_the_native_palette_for_the_window_surface() {
    use super::{effective_palette, surfaces};
    use pell_design::appearance::{ColorScheme, SurfaceRole};
    use pell_views::presentation::Gallery;

    let mut presenter = Presenter::gallery(Gallery::default());
    let light = presenter.present();
    let Content::Gallery { appearance, .. } = &light.content else {
        unreachable!()
    };
    presenter.activate(
        appearance.schemes.controls[1]
            .activation
            .expect("dark theme"),
    );
    let dark = presenter.present();

    for (view, native, expected) in [
        (light, ColorScheme::Dark, ColorScheme::Light),
        (dark, ColorScheme::Light, ColorScheme::Dark),
    ] {
        let p = effective_palette(Palette::for_scheme(native), &view);
        assert_eq!(p.theme.scheme, expected);
        assert_eq!(
            surfaces::recipe(p, SurfaceRole::Window).fill,
            surfaces::recipe(Palette::for_scheme(expected), SurfaceRole::Window).fill,
        );
    }
}
