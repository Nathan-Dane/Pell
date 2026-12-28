use super::{Direction, Div, Hit, Layout, Palette, contrast, rect};
use gpui::{
    LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, canvas, div, point, prelude::*, px,
    rgb,
};
use std::ops::Range;

pub(super) fn hovered(hit: Option<Hit>, header: bool, col: usize) -> bool {
    match hit {
        Some(Hit::Number(i)) => !header && i == col,
        Some(Hit::Cell { row: 0, column }) => header && column == col,
        _ => false,
    }
}

fn target(right: f32, zoom: f32) -> Range<f32> {
    right - 26. * zoom..right - 6. * zoom
}

pub(crate) fn sort_target(l: &Layout<'_>, x: f32, y: f32) -> Option<usize> {
    if !l.heading().contains(&y) {
        return None;
    }
    match l.hit(x, y)? {
        Hit::Number(i) if x < l.column(i)?.end - 5. * l.zoom() => Some(i),
        Hit::Cell { column, .. } if target(l.column(column)?.end, l.zoom()).contains(&x) => {
            Some(column)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Arrow {
    pub direction: Option<Direction>,
    pub(super) stale: bool,
}

impl Arrow {
    pub(super) fn new(direction: Option<Direction>, near: bool, stale: bool) -> Option<Self> {
        (direction.is_some() || near).then_some(Self {
            direction,
            stale: stale && direction.is_some(),
        })
    }

    pub(super) fn replaces_label(self, width: f32, zoom: f32) -> bool {
        width < 56. * zoom
    }

    pub(super) fn label(self, label: &str, direction: Direction) -> String {
        use pell_views::presentation::table_tools;
        if self.stale {
            table_tools::structure::sort_hint(label, Some(direction))
        } else {
            table_tools::sorted(label, direction)
        }
    }

    // Break the stem as well as muting the ink. A solid heading may
    // require the same bright ink for both states.
    fn stem(self) -> [(f32, f32); 2] {
        if self.stale {
            [(10.2, 8.6), (5.6, 1.8)]
        } else {
            [(10.2, 6.), (6., 1.8)]
        }
    }

    fn ink(self, p: Palette) -> (u32, f32) {
        let sorted = self.direction.is_some() && !self.stale;
        let opacity = if sorted || contrast(p) {
            1.
        } else if self.stale {
            0.5
        } else {
            0.55
        };
        (if sorted { p.accent } else { p.quiet }, opacity)
    }

    pub(super) fn paint(
        self,
        width: f32,
        height: f32,
        zoom: f32,
        p: Palette,
        header_ink: Option<u32>,
    ) -> Div {
        let (ink, opacity) = header_ink.map_or_else(|| self.ink(p), |color| (color, 1.));
        let down = self.direction == Some(Direction::Descending);
        let group = "table-sort-arrow";
        rect(target(width, zoom), 0.0..height)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .group(group)
            .child(
                div()
                    .size(px(18. * zoom))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6. * zoom))
                    .opacity(opacity)
                    .group_hover(group, |s| {
                        s.bg(if header_ink.is_some() {
                            rgb(ink).opacity(0.12)
                        } else {
                            rgb(p.hover)
                        })
                        .opacity(1.)
                    })
                    .when(
                        contrast(p) && self.direction.is_some() && !self.stale,
                        |d| d.border_1().border_color(rgb(ink)),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let unit = 10. * zoom / 12.;
                                let at = |x: f32, y: f32| {
                                    bounds.origin
                                        + point(
                                            px(x * unit),
                                            px(if down { 12. - y } else { y } * unit),
                                        )
                                };
                                let mut path = PathBuilder::default().with_style(
                                    PathStyle::Stroke(StrokeOptions {
                                        line_width: 1.5 * unit,
                                        line_cap: LineCap::Round,
                                        line_join: LineJoin::Round,
                                        ..Default::default()
                                    }),
                                );
                                for (start, end) in self.stem() {
                                    path.move_to(at(6., start));
                                    path.line_to(at(6., end));
                                }
                                path.move_to(at(2.6, 5.2));
                                path.line_to(at(6., 1.8));
                                path.line_to(at(9.4, 5.2));
                                window
                                    .paint_path(path.build().expect("fixed sort arrow"), rgb(ink));
                            },
                        )
                        .size(px(10. * zoom)),
                    ),
            )
    }
}

#[test]
fn preview_is_conditional_and_stale_arrows_retain_direction() {
    let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
    assert!(Arrow::new(None, false, false).is_none());
    assert_eq!(
        Arrow::new(None, true, true).expect("visible arrow").ink(p),
        (p.quiet, 0.55)
    );
    let body = Some(Hit::Cell { row: 0, column: 1 });
    assert!(!hovered(body, false, 1));
    assert!(hovered(body, true, 1));
    assert!(hovered(Some(Hit::Number(1)), false, 1));
    let down = Some(Direction::Descending);
    let stale = Arrow::new(down, false, true).expect("visible arrow");
    assert!(stale.replaces_label(83., 1.5));
    assert!(!stale.replaces_label(84., 1.5));
    assert_eq!(stale.direction, down);
    let current = Arrow::new(down, false, false).expect("sorted");
    assert_ne!(current.stem(), stale.stem());
    assert_eq!(
        stale.label("Amount", Direction::Descending),
        "Sort Amount descending"
    );
    assert_ne!(
        stale.label("Amount", Direction::Descending),
        current.label("Amount", Direction::Descending)
    );
    assert_eq!(stale.ink(p), (p.quiet, 0.5));
    assert_eq!(
        Arrow::new(down, false, false)
            .expect("visible arrow")
            .ink(p),
        (p.accent, 1.)
    );
}
