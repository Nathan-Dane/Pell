//! The renderer owns the entire clipped client and its own scrolling.
//! Siblings added after mounting are stationary, never children of the scroller.
pub(super) const CLEAR: f32 = 16.;
use gpui::{Div, Pixels, Stateful, div, prelude::*, px};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Insets {
    pub side: Pixels,
    pub start: Pixels,
    pub end: Pixels,
    pub above: Pixels,
    pub below: Pixels,
}

impl Insets {
    pub fn clear_top(&mut self, obstruction: Pixels) {
        self.above = self.above.max(obstruction + px(CLEAR));
        self.start = self.start.max(self.above);
    }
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
