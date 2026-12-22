//! The renderer owns the entire clipped client and its own scrolling.
//! Siblings added after mounting are stationary, never children of the scroller.
use gpui::{Bounds, Div, Pixels, Stateful, Window, div, fill, point, prelude::*, px, rgb, size};
use pell_design::placement;
pub(super) use pell_design::placement::CLEAR;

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
