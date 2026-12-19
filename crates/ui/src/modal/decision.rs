//! Shared presentation for decision dialogs. Callers own modal semantics and intent.
use crate::{Palette, heading, surfaces};
use gpui::{Div, ElementId, FontWeight, Stateful, Window, div, prelude::*, px, rgb, rgba};
use pell_design::appearance::{
    COMPACT_DIALOG_INSET, COMPACT_DIALOG_MAX_WIDTH, ColorScheme, SurfaceRole,
};
use std::{cell::Cell, rc::Rc};

pub(crate) struct DecisionLayout(Rc<Cell<bool>>);

fn compact(width: gpui::Pixels) -> bool {
    width <= px(COMPACT_DIALOG_MAX_WIDTH)
}

impl DecisionLayout {
    pub(crate) fn new(window: &Window) -> Self {
        Self(Rc::new(Cell::new(compact(window.viewport_size().width))))
    }

    pub(crate) fn shell(&self, id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
        let compact_width = self.0.clone();
        let recipe = surfaces::recipe(p, SurfaceRole::Dialog);
        let inset = if compact_width.get() {
            COMPACT_DIALOG_INSET
        } else {
            recipe.geometry.inset
        };
        let card = div().on_children_prepainted(move |_, window, _| {
            let next = compact(window.viewport_size().width);
            if compact_width.replace(next) != next {
                window.request_animation_frame();
            }
        });
        surfaces::paint(card.id(id), recipe)
            .w_full()
            .max_w(px(418.))
            .max_h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(px(inset))
            .gap(px(15.))
    }
}

pub(crate) fn scrim() -> Div {
    div().absolute().inset_0().bg(rgba(0x192d491f))
}

pub(crate) fn attention_heading(
    p: Palette,
    title: &'static str,
    summary: &'static str,
    hint: Option<&'static str>,
    symbol: impl IntoElement,
) -> Div {
    let wash = match p.theme.scheme {
        ColorScheme::Light => 0xf0ac3421,
        ColorScheme::Dark => 0xf0ac3426,
    };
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
                .bg(rgba(wash))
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
                        .text_size(px(19.))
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
