//! Shared presentation for decision dialogs. Callers own modal semantics and intent.
use crate::{Palette, heading, surfaces};
use gpui::{Div, ElementId, FontWeight, Stateful, Window, div, prelude::*, px, rgb};
use pell_design::appearance::{COMPACT_DIALOG_INSET, COMPACT_DIALOG_MAX_WIDTH, SurfaceRole};
use std::{cell::Cell, rc::Rc};

pub(crate) struct DecisionLayout(Rc<Cell<bool>>);

pub(crate) const CLIENT_MARGIN: f32 = 14.;
pub(crate) const DECISION_WIDTH: f32 = 418.;

fn compact(width: gpui::Pixels) -> bool {
    width <= px(COMPACT_DIALOG_MAX_WIDTH)
}

impl DecisionLayout {
    pub(crate) fn new(window: &Window) -> Self {
        Self(Rc::new(Cell::new(compact(window.viewport_size().width))))
    }

    fn inset(&self, standard: f32) -> f32 {
        if self.0.get() {
            COMPACT_DIALOG_INSET
        } else {
            standard
        }
    }

    /// The room inside a shell at most `max` wide.
    pub(crate) fn body_width(&self, window: &Window, p: Palette, max: f32) -> f32 {
        let client = window.viewport_size().width.as_f32();
        let inset = self.inset(surfaces::recipe(p, SurfaceRole::Dialog).geometry.inset);
        (client - 2. * CLIENT_MARGIN).min(max) - 2. * inset
    }

    pub(crate) fn shell(&self, id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
        let compact_width = self.0.clone();
        let recipe = surfaces::recipe(p, SurfaceRole::Dialog);
        let inset = self.inset(recipe.geometry.inset);
        let card = div().on_children_prepainted(move |_, window, _| {
            let next = compact(window.viewport_size().width);
            if compact_width.replace(next) != next {
                window.request_animation_frame();
            }
        });
        // The layout outlives each paint. Resolve this window's current
        // passive layer at prepaint, after the host has built its backdrop.
        surfaces::Layer::dialog(
            card.id(id),
            p,
            surfaces::DialogBackdrop::Question(p.theme.decision_scrim()),
            1.,
            |window, cx| {
                window
                    .root::<crate::Host>()
                    .flatten()
                    .and_then(|host| {
                        let host = host.read(cx);
                        host.dialog.as_ref().map(|_| host.local.layer.above())
                    })
                    .unwrap_or_default()
            },
        )
        .w_full()
        .max_w(px(DECISION_WIDTH))
        .max_h_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .p(px(inset))
        .gap(px(15.))
    }
}

pub(crate) fn scrim(p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .bg(surfaces::color(p.theme.decision_scrim()))
}

pub(crate) fn attention_heading(
    p: Palette,
    title: &'static str,
    summary: &'static str,
    hint: Option<&'static str>,
    symbol: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(13.))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(44.))
                .rounded(px(13.))
                .bg(surfaces::color(p.theme.attention_wash()))
                .child(symbol),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .whitespace_normal()
                .child(
                    heading(title)
                        .text_size(px(17.))
                        .line_height(px(23.37))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .mt_1()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(p.quiet))
                        .child(gpui::Text::new_inaccessible(summary.into()))
                        .when_some(hint, |el, hint| {
                            el.child(div().child(gpui::text!(id = "decision-hint", hint)))
                        }),
                ),
        )
}

pub(crate) fn footer(
    cancel: Stateful<Div>,
    actions: impl IntoIterator<Item = Stateful<Div>>,
) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(7.))
        .pt(px(2.))
        .child(cancel)
        .child(div().flex().gap(px(7.)).children(actions))
}

#[test]
fn compact_padding_includes_480_logical_pixels() {
    assert!(compact(px(480.)));
    assert!(!compact(px(481.)));
}
