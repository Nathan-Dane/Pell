//! A caption-safe modal layer. The owner supplies the content, focus policy
//! and dismissal intent, and retires the press when its active layer changes.
use crate::{Palette, surfaces};
use gpui::{
    Context, Div, MouseButton, Pixels, Point, Role, Stateful, Window, div, prelude::*, px, rgb,
};
use pell_design::{
    appearance::{BorderPolicy, SurfaceRole},
    placement::ModalPanel,
};

pub(crate) fn layout(window: &Window, caption: f32) -> ModalPanel {
    let size = window.viewport_size();
    ModalPanel::below_caption(size.width.into(), size.height.into(), caption)
}

fn scrim(p: Palette) -> gpui::Hsla {
    surfaces::color(scrim_color(p))
}

fn scrim_color(p: Palette) -> pell_design::appearance::Color {
    // Keep Settings deeper than a question even after 8-bit compositing.
    // On dark window paper (27), the question leaves 18 and Settings 17.
    let mut scrim = p.theme.decision_scrim();
    scrim.alpha = match p.theme.scheme {
        crate::ColorScheme::Light => 0.30,
        crate::ColorScheme::Dark => 0.36,
    };
    scrim
}

#[derive(Default)]
pub(crate) struct Backdrop {
    press: Option<(ModalPanel, Point<Pixels>)>,
}
impl Backdrop {
    pub(crate) fn cancel(&mut self) {
        self.press = None
    }
    pub(crate) fn refit(&mut self, fit: ModalPanel) {
        if self.press.is_some_and(|(start, _)| start != fit) {
            self.cancel()
        }
    }

    fn down(&mut self, fit: ModalPanel, event: &gpui::MouseDownEvent, ready: bool) {
        self.press = (ready && event.button == MouseButton::Left && !event.first_mouse)
            .then_some((fit, event.position));
    }

    fn motion(&mut self, position: Point<Pixels>) {
        if self
            .press
            .is_some_and(|(_, origin)| (position - origin).magnitude() > 2.)
        {
            self.cancel();
        }
    }

    fn release(&mut self, fit: ModalPanel, position: Point<Pixels>, active: bool) -> bool {
        self.motion(position);
        self.press
            .take()
            .is_some_and(|(start, _)| active && start == fit)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Shell {
    pub fit: ModalPanel,
    pub palette: Palette,
    pub alpha: f32,
    pub reduced_motion: bool,
}
impl Shell {
    pub(crate) fn rail(self) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id("panel-rail")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.fit.rail))
            .ml(px(self.fit.inset()))
            .my(px(self.fit.inset()))
            .rounded(px(12.))
            .bg(surfaces::color(p.theme.rail_overlay()))
            .when(p.theme.borders == BorderPolicy::HighContrast, |b| {
                b.border_1().border_color(rgb(p.ink))
            })
            .p(px(8.))
            .gap(px(1.))
    }

    pub(crate) fn main(self) -> Div {
        div().flex().flex_col().flex_1().h_full().min_w_0()
    }

    pub(crate) fn card(
        self,
        label: &'static str,
        covered: bool,
        rail: Option<Stateful<Div>>,
        main: Div,
    ) -> Stateful<Div> {
        self.card_over(Default::default(), label, covered, rail, main)
    }

    pub(crate) fn card_over(
        self,
        layer: surfaces::Layer,
        label: &'static str,
        covered: bool,
        rail: Option<Stateful<Div>>,
        main: Div,
    ) -> Stateful<Div> {
        let fit = self.fit;
        let inset = if self.reduced_motion {
            0.
        } else {
            4. * (1. - self.alpha)
        };
        let mut face = surfaces::recipe(self.palette, SurfaceRole::Dialog);
        face.geometry.radius = 20.;
        let card = div().id("panel-card");
        let card = if layer.enabled() {
            surfaces::Layer::dialog(
                card,
                self.palette,
                scrim_color(self.palette),
                self.alpha,
                move |_, _| layer,
            )
        } else {
            surfaces::paint(card, face)
        };
        card.absolute()
            .left(px(fit.left + inset))
            .top(px(fit.top - fit.clearance + inset))
            .w(px((fit.width - 2. * inset).max(0.)))
            .h(px((fit.height - 2. * inset).max(0.)))
            .flex()
            .overflow_hidden()
            .occlude()
            .role(Role::Dialog)
            .aria_label(label)
            .a11y_synthetic_children(move |b| {
                let node = b.parent_node();
                node.set_modal();
                if covered {
                    node.set_hidden()
                }
            })
            .children(rail)
            .child(main)
    }

    /// The backdrop and paper are occluding siblings. A release anywhere
    /// else (including the caption or an overlaid list) consumes the press.
    pub(crate) fn layer<T: 'static>(
        self,
        cx: &Context<T>,
        current: impl Fn(&mut T) -> Option<&mut Backdrop> + Copy + 'static,
        dismiss: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Stateful<Div> {
        let fit = self.fit;
        let p = self.palette;
        // GPUI synthesizes both halves of a touch tap at its end point,
        // so it cannot prove that the tap started outside the dialog.
        let ready = move |w: &Window| {
            w.is_window_active() && !w.last_input_was_touch() && layout(w, fit.clearance) == fit
        };
        // Paper and caption hitboxes hide moves from the backdrop. Observe
        // the whole path without taking pointer capture from those controls.
        let motion = cx.listener(move |owner, event: &gpui::MouseMoveEvent, _, _| {
            if let Some(state) = current(owner) {
                if event.pressed_button == Some(MouseButton::Left) {
                    state.motion(event.position);
                } else {
                    state.cancel();
                }
            }
        });
        let observer = gpui::canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase.capture() {
                        motion(event, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0();
        let backdrop = div()
            .absolute()
            .inset_0()
            .bg(scrim(p))
            .occlude()
            .on_any_mouse_down(cx.listener(move |owner, e: &gpui::MouseDownEvent, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
                if let Some(state) = current(owner) {
                    state.down(fit, e, ready(w));
                }
            }))
            .on_mouse_down_out(cx.listener(move |owner, _, _, _| {
                if let Some(state) = current(owner) {
                    state.cancel()
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |owner, _, _, _| {
                    if let Some(state) = current(owner) {
                        state.cancel()
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |owner, e: &gpui::MouseUpEvent, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    if current(owner).is_some_and(|s| s.release(fit, e.position, ready(w))) {
                        dismiss(owner, w, cx)
                    }
                }),
            );
        div()
            .id("panel-layer")
            .absolute()
            .top(px(fit.clearance))
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .opacity(self.alpha)
            .text_size(px(13.))
            .text_color(rgb(p.ink))
            .capture_key_down(cx.listener(move |owner, _, _, _| {
                if let Some(state) = current(owner) {
                    state.cancel()
                }
            }))
            .child(observer)
            .child(backdrop)
            // Paint through the caption without intercepting native clicks.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(-fit.clearance))
                    .h(px(fit.clearance))
                    .bg(scrim(p)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn returning_to_the_backdrop_after_a_drag_requires_a_fresh_click() {
        let fit = ModalPanel::fit(430., 390.);
        let at = gpui::point(px(3.), px(90.));
        let event = gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            ..Default::default()
        };
        let mut guard = Backdrop::default();
        for away in [
            gpui::point(px(6.), at.y),   // still on the backdrop
            gpui::point(px(100.), at.y), // paper
            gpui::point(at.x, px(20.)),  // caption
        ] {
            guard.down(fit, &event, true);
            guard.motion(away);
            guard.motion(at);
            assert!(!guard.release(fit, at, true));

            guard.down(fit, &event, true);
            guard.motion(gpui::point(px(5.), at.y));
            assert!(guard.release(fit, at, true));
        }
    }

    #[test]
    fn only_a_fresh_stationary_backdrop_press_can_dismiss() {
        let fit = ModalPanel::fit(430., 390.);
        let at = gpui::point(px(3.), px(90.));
        let mut guard = Backdrop::default();
        let mut event = gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Right,
            ..Default::default()
        };
        guard.down(fit, &event, true);
        assert!(!guard.release(fit, at, true));
        event.button = MouseButton::Left;
        event.first_mouse = true;
        guard.down(fit, &event, true);
        assert!(!guard.release(fit, at, true));
        event.first_mouse = false;
        guard.down(fit, &event, false);
        assert!(!guard.release(fit, at, true));
        guard.down(fit, &event, true);
        guard.refit(ModalPanel::fit(431., 390.));
        assert!(!guard.release(fit, at, true));
        for (next, end, active) in [
            (fit, at, false),
            (ModalPanel::fit(431., 390.), at, true),
            (fit, gpui::point(px(428.), at.y), true),
        ] {
            guard.down(fit, &event, true);
            assert!(!guard.release(next, end, active));
            assert!(!guard.release(fit, at, true));
        }
        guard.down(fit, &event, true);
        guard.cancel();
        assert!(!guard.release(fit, at, true));
        guard.down(fit, &event, true);
        assert!(guard.release(fit, at, true));
        assert!(!guard.release(fit, at, true));
    }
    #[test]
    fn settings_dim_more_than_a_standard_decision() {
        for scheme in [crate::ColorScheme::Light, crate::ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let window = rgb(p.theme.surface(SurfaceRole::Window).fill.rgb);
            let decision = window.blend(surfaces::color(p.theme.decision_scrim()).to_rgb());
            let settings = window.blend(scrim(p).to_rgb());
            let channel = |value: f32| (value * 255.).round() as u8;
            assert!(channel(settings.r) < channel(decision.r));
            assert!(channel(settings.g) < channel(decision.g));
            assert!(channel(settings.b) < channel(decision.b));
            for base in [window, decision] {
                assert!(
                    settings.r < base.r && settings.g < base.g && settings.b < base.b,
                    "{scheme:?} Settings {settings:?} should darken every channel of {base:?}"
                );
            }
        }
    }
}
