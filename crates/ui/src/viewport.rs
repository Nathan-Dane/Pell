//! The renderer owns its entire clipped pane and its own scrolling.
//! Siblings added after mounting are stationary, never children of the scroller.
use gpui::{Bounds, Div, Pixels, Stateful, Window, div, fill, point, prelude::*, px, rgb, size};
pub(super) use pell_design::placement::CLEAR;
use pell_design::placement::{self, panels};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Insets {
    pub side: Pixels,
    pub start: Pixels,
    pub end: Pixels,
    pub above: Pixels,
    pub below: Pixels,
}

impl From<placement::Insets> for Insets {
    fn from(value: placement::Insets) -> Self {
        Self {
            side: px(value.side),
            start: px(value.start),
            end: px(value.end),
            above: px(value.above),
            below: px(value.below),
        }
    }
}

impl Insets {
    pub fn clear_top(&mut self, obstruction: Pixels) {
        let mut logical = placement::Insets {
            side: self.side.into(),
            start: self.start.into(),
            end: self.end.into(),
            above: self.above.into(),
            below: self.below.into(),
        };
        logical.clear_top(obstruction.into());
        *self = logical.into();
    }
}

pub(super) const SCROLL_THUMB_WIDTH: Pixels = px(3.);
pub(super) const SCROLL_THUMB_INSET: Pixels = px(2.);

/// Where the visible page sits in the full content, scaled to the track.
/// `scrolled` is the distance from the start of the content.
pub(super) fn scroll_thumb(
    track: Bounds<Pixels>,
    page: Pixels,
    overflow: Pixels,
    scrolled: Pixels,
) -> Option<Bounds<Pixels>> {
    let length = track.size.height;
    if overflow <= px(0.) || page <= px(0.) || length <= px(0.) {
        return None;
    }
    let height = (length * (page / (page + overflow))).clamp(px(12.).min(length), length);
    let top = (length - height) * (scrolled / overflow).clamp(0., 1.);
    Some(Bounds::new(
        track.origin + point(px(0.), top),
        size(track.size.width, height),
    ))
}

/// Position only. It takes no pointer input, focus or accessible node.
pub(super) fn paint_scroll_thumb(thumb: Bounds<Pixels>, quiet: u32, window: &mut Window) {
    window.paint_quad(fill(thumb, rgb(quiet).opacity(0.5)));
}

/// Horizontal bounds of the document in window coordinates. The document fills
/// the client while no panel is docked.
pub(super) fn document_pane(window: &Window) -> panels::Bounds {
    panels::fit(
        window.viewport_size().width.into(),
        panels::MIN_EDITOR_WIDTH,
        None,
        None,
        panels::Side::Leading,
    )
    .editor
}

/// The same pane as a window rectangle, for comparison with native controls.
pub(super) fn pane_bounds(pane: panels::Bounds, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(
        point(px(pane.start), px(0.)),
        size(px(pane.width()), height),
    )
}

/// Clip a renderer and its fixed controls to the document pane. This parent
/// supplies the pane's offset, so place its children in pane coordinates.
pub(super) fn in_pane(pane: panels::Bounds, renderer: impl IntoElement) -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(pane.start))
        .w(px(pane.width()))
        .h_full()
        .overflow_hidden()
        .child(renderer)
}

pub(super) fn mount(root: Stateful<Div>, renderer: impl IntoElement) -> Stateful<Div> {
    root.relative().overflow_hidden().child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .child(renderer),
    )
}

#[test]
fn captions_change_clearance_without_insetting_the_pane() {
    let mut inset = Insets {
        side: px(16.),
        start: px(16.),
        end: px(74.),
        ..Default::default()
    };
    inset.clear_top(px(32.));
    assert_eq!(inset.start, px(48.));
    assert_eq!(inset.side, px(16.));
    assert_eq!(inset.end, px(74.));
    inset.start = px(116.);
    inset.clear_top(px(32.));
    assert_eq!(inset.start, px(116.));
}

#[test]
fn only_the_pane_parent_carries_the_docked_offset() {
    let fit = |leading| panels::fit(1080., 0., leading, None, panels::Side::Leading).editor;
    for (leading, start, width) in [(None, 0., 1080.), (Some(252.), 252., 828.)] {
        let pane = fit(leading);
        let bounds = pane_bounds(pane, px(720.));
        assert_eq!(bounds.origin, point(px(start), px(0.)));
        assert_eq!(bounds.size, size(px(width), px(720.)));
        let mut parent = in_pane(pane, div());
        let style = parent.style();
        assert_eq!(style.inset.left, Some(px(start).into()));
        assert_eq!(style.size.width, Some(px(width).into()));
    }
}
