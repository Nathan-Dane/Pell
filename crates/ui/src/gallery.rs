//! The original Controls gallery and its sample reset behavior.
pub(crate) mod appearance;
pub(super) mod patterns;

use super::{
    ButtonKind, Host, Palette, Screen, application, button, chrome::Chrome, heading, island,
};
use gpui::{Context, Div, Pixels, Stateful, Window, div, prelude::*, px, rgb};
use pell_design::placement::{GROUP, TOP};
use pell_platform::Caption;
use pell_views::presentation::{Content, Control, Intent, Presentation, Presenter};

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
        } = view.content
        else {
            unreachable!("Controls requires a gallery presentation");
        };
        let gallery = self
            .patterns
            .get_or_insert_with(|| Box::new(patterns::Gallery::new(cx)));
        if let Some(view) = gallery.view() {
            let reveal = gallery.reveal_on_change(window, &self.buttons, px(0.));
            return self.pattern_card(view, p, reveal, window, cx);
        }
        let (top, padding) = controls_scroll_insets(self.caption, window.viewport_size().width);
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
        let enabled = discard.activation.is_some().then_some(discard.id);
        let reset = gallery_discard(self.tab_navigation, p, discard, cx)
            .when_some(enabled, |button, id| {
                button.track_focus(self.button_focus(id, cx))
            });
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
                    .child(self.tracked_button(p, task, None, cx))
                    .child(island(p).child(reset))
                    .when_some(task_focus, |row, i| {
                        patterns::reveal_control(row, i, &scroll)
                    }),
            )
            .child(self.pattern_launchers(p, reveal, cx));
        application("surface", p)
            .relative()
            .track_focus(&self.focus)
            .child(controls)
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
                self.tracked_button(p, item, None, cx)
                    .max_w_full()
                    .whitespace_normal(),
            );
        }
        row
    }
}

fn controls_scroll_insets(caption: Caption, width: Pixels) -> (Pixels, Pixels) {
    let top = if caption == Caption::System {
        px(0.)
    } else {
        Chrome::layout(caption, width).depth.max(px(TOP + GROUP))
    };
    // Keep the initial heading at its original client position when it fits below the caption.
    (top, (px(60.) - top).max(px(0.)))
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
        let (top, padding) = controls_scroll_insets(caption, width);
        assert_eq!(top, expected_top);
        assert_eq!(top + padding, expected_heading);
    }
}

fn gallery_reset_target(presenter: &Presenter) -> Option<(&'static str, usize)> {
    if presenter.is_editable() {
        return None;
    }
    let Content::Gallery { task, discard, .. } = presenter.present().content else {
        return None;
    };
    discard.activation?;
    task.activation?;
    Some(task.id)
}

// A queued click after reset must not steal focus from another control.
fn reset_gallery(presenter: &mut Presenter, intent: Intent) -> Option<(&'static str, usize)> {
    let target = gallery_reset_target(presenter)?;
    presenter.activate(intent);
    Some(target)
}

fn gallery_discard(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    cx: &Context<Host>,
) -> Stateful<Div> {
    // GPUI focuses the button (or its focusable parent) on mouse down, before
    // click. The old enabled hitbox can still receive a press before redraw.
    let Some(intent) = item.activation else {
        return button(
            tab_navigation,
            cx,
            p,
            item.id,
            item.label,
            ButtonKind::Disabled,
        )
        .child(item.label);
    };
    button(
        tab_navigation,
        cx,
        p,
        item.id,
        item.label,
        ButtonKind::Destructive,
    )
    .capture_any_mouse_down(cx.listener(|host, _, window, _| {
        if let Screen::Example(presenter) = &host.screen
            && gallery_reset_target(presenter).is_none()
        {
            window.prevent_default();
        }
    }))
    .on_click(cx.listener(move |host, _, window, cx| {
        if host.dialog.is_none()
            && !host.showing_pattern()
            && let Screen::Example(presenter) = &mut host.screen
            && let Some(id) = reset_gallery(presenter, intent)
        {
            // Discard leaves the tab order on this redraw.
            if let Some(task) = host.buttons.get(&id) {
                window.focus(task, cx);
            }
            cx.notify();
        }
    }))
    .child(item.label)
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

#[test]
fn gallery_reset_targets_the_enabled_task_only_while_discard_is_available() {
    use pell_views::presentation::Gallery;

    let mut presenter = Presenter::gallery(Gallery::default());
    let Content::Gallery { task, .. } = presenter.present().content else {
        unreachable!()
    };
    presenter.activate(task.activation.expect("toggle task"));
    let Content::Gallery { discard, .. } = presenter.present().content else {
        unreachable!()
    };
    let intent = discard.activation.expect("discard changes");
    assert_eq!(gallery_reset_target(&presenter), Some(task.id));
    assert_eq!(reset_gallery(&mut presenter, intent), Some(task.id));
    // A second mouse down can precede the disabled button's first frame.
    assert_eq!(gallery_reset_target(&presenter), None);
    assert_eq!(reset_gallery(&mut presenter, intent), None);
    let Content::Gallery { task: reset, .. } = presenter.present().content else {
        unreachable!()
    };
    assert_eq!(reset.id, task.id);
    assert!(reset.activation.is_some());
}
