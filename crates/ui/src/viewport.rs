//! The renderer covers the whole window and owns its own scrolling.
//! Siblings added after mounting are stationary, never children of the scroller.
use super::Palette;
use gpui::{
    Bounds, Div, Pixels, Stateful, UniformListScrollHandle, Window, accesskit, canvas, div, fill,
    point, prelude::*, px, rgb, size,
};
pub(super) use pell_design::placement::CLEAR;
use pell_design::{
    appearance::SCROLL_THUMB_OPACITY,
    placement::{self, panels},
};

/// Text dims towards the macOS window buttons, so that it passes behind them
/// without competing. Nothing is painted there, so the window's tint continues.
#[derive(Clone, Copy, Default)]
pub(super) struct ButtonFade(Option<Bounds<Pixels>>);

impl ButtonFade {
    const REACH: f32 = 26.;
    const FAINTEST: f32 = 0.16;
    /// Few enough steps to compare exactly, too fine to see.
    const STEPS: f32 = 32.;

    #[cfg(test)]
    pub fn at(width: Pixels) -> Self {
        Self(super::chrome::Chrome::lights(
            pell_platform::Caption::TrafficLights,
            width,
        ))
    }

    pub fn current(window: &Window) -> Self {
        let width = window.viewport_size().width;
        Self(super::chrome::Chrome::lights(
            pell_platform::caption(window),
            width,
        ))
    }

    /// Whether a row between these edges can come close enough to dim.
    pub fn reaches(self, top: Pixels, bottom: Pixels) -> bool {
        self.0.is_some_and(|lights| {
            bottom > lights.top() - px(Self::REACH) && top < lights.bottom() + px(Self::REACH)
        })
    }

    /// The opacity of a glyph centered here.
    pub fn opacity(self, at: gpui::Point<Pixels>) -> f32 {
        let Some(lights) = self.0 else { return 1. };
        let outside = |v: Pixels, low: Pixels, high: Pixels| f32::from(v - v.clamp(low, high));
        let away = outside(at.x, lights.left(), lights.right()).hypot(outside(
            at.y,
            lights.top(),
            lights.bottom(),
        ));
        let t = (away / Self::REACH).min(1.);
        let eased = t * t * (3. - 2. * t);
        let opacity = Self::FAINTEST + (1. - Self::FAINTEST) * eased;
        (opacity * Self::STEPS).round() / Self::STEPS
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Insets {
    /// Width at the left that a dock covers. Text scrolls beneath it, but rests
    /// and reveals to the right of it.
    pub leading: Pixels,
    pub side: Pixels,
    pub start: Pixels,
    pub end: Pixels,
    pub above: Pixels,
    pub below: Pixels,
}

impl From<placement::Insets> for Insets {
    fn from(value: placement::Insets) -> Self {
        Self {
            leading: px(0.),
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
        *self = Self {
            leading: self.leading,
            ..logical.into()
        };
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

pub(super) fn content_thumb(
    bounds: Bounds<Pixels>,
    above: Pixels,
    below: Pixels,
    overflow: Pixels,
    scrolled: Pixels,
) -> Option<Bounds<Pixels>> {
    let right = bounds.right() - SCROLL_THUMB_INSET;
    let track = Bounds::from_corners(
        point(right - SCROLL_THUMB_WIDTH, bounds.top() + above),
        point(right, bounds.bottom() - below),
    );
    scroll_thumb(track, bounds.size.height, overflow, scrolled)
}

pub(super) fn visible_rows(
    bounds: Bounds<Pixels>,
    first_top: Pixels,
    height: Pixels,
    rows: usize,
) -> std::ops::Range<usize> {
    let first = ((bounds.top() - first_top) / height).floor() as usize;
    let end = ((bounds.bottom() - first_top) / height).ceil() as usize;
    first.min(rows)..end.min(rows)
}

/// Position only. It takes no pointer input, focus or accessible node.
pub(super) fn paint_scroll_thumb(thumb: Bounds<Pixels>, quiet: u32, window: &mut Window) {
    window.paint_quad(fill(thumb, rgb(quiet).opacity(SCROLL_THUMB_OPACITY)));
}

/// Where a list's thumb travels, just outside the rows.
pub(super) fn list_track(list: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(list.right(), list.top()),
        size(SCROLL_THUMB_WIDTH, list.size.height),
    )
}

/// The position of a list, painted in the surface's inset so it never covers a
/// row or its focus ring. It takes no layout space or input, so scrolling is
/// unaffected.
pub(super) fn list_cue(p: Palette, scroll: &UniformListScrollHandle) -> impl IntoElement + use<> {
    let scroll = scroll.0.borrow().base_handle.clone();
    canvas(
        |_, _, _| (),
        move |list, (), window, _| {
            let (overflow, scrolled) = (scroll.max_offset().y, -scroll.offset().y);
            let track = list_track(list);
            if let Some(thumb) = scroll_thumb(track, list.size.height, overflow, scrolled) {
                paint_scroll_thumb(thumb, p.quiet, window);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// The document pane as a window rectangle, for comparison with native controls.
pub(super) fn pane_bounds(pane: panels::Bounds, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(
        point(px(pane.start), px(0.)),
        size(px(pane.width()), height),
    )
}

/// Clip fixed controls to the document pane. This parent supplies the pane's
/// offset, so place its children in pane coordinates.
pub(super) fn in_pane(pane: panels::Bounds) -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(pane.start))
        .w(px(pane.width()))
        .h_full()
        .overflow_hidden()
}

/// Mount a renderer across the whole window, also behind a dock. It clears the
/// dock with [`Insets::leading`]. Text can show in the margin around the dock,
/// where a press must not reach it. Scrolling still does.
pub(super) fn beneath_dock(pane: panels::Bounds, renderer: impl IntoElement) -> Div {
    div()
        .size_full()
        .child(renderer)
        .when(pane.start > 0., |stack| {
            stack.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(pane.start))
                    .h_full()
                    .block_mouse_except_scroll(),
            )
        })
}

/// Start an accessible frame at the right edge of a dock. The element itself
/// spans the window, so that its text and input reach beneath the dock, but
/// assistive technology must not find it over Files. Call this while adding
/// synthetic children, when GPUI has set the frame. `leading` is logical.
pub(super) fn report_beside_dock(node: &mut accesskit::Node, leading: Pixels, scale: f32) {
    if leading > px(0.)
        && let Some(mut frame) = node.bounds()
    {
        let edge = f64::from(f32::from(leading) * scale);
        frame.x0 = frame.x0.max(edge.min(frame.x1));
        node.set_bounds(frame);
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
fn list_cues_fit_inside_every_surface_that_holds_a_list() {
    use pell_design::appearance::{SurfaceRole, Theme};
    assert_eq!(SCROLL_THUMB_INSET, px(2.));
    let right = px(260.);
    for (role, expected_inset, margin) in [
        (SurfaceRole::Space, 5., 2.),
        (SurfaceRole::SpaceSheet, 5., 2.),
        (SurfaceRole::Menu, 4., 1.),
    ] {
        let inset = px(Theme::default().surface(role).geometry.inset);
        assert_eq!(inset, px(expected_inset), "{role:?}");
        let rows = Bounds::from_corners(point(inset, px(40.)), point(right - inset, px(240.)));
        let track = list_track(rows);
        assert_eq!(track.origin, point(rows.right(), rows.top()), "{role:?}");
        assert_eq!(track.size, size(px(3.), rows.size.height), "{role:?}");
        assert_eq!(right - track.right(), px(margin), "{role:?}");
    }
}

#[test]
fn accessible_frames_start_beside_a_dock() {
    use accesskit::{Node, Rect, Role};
    let report = |x0, x1, leading, scale| {
        let mut node = Node::new(Role::Group);
        node.set_bounds(Rect::new(x0, 10., x1, 900.));
        report_beside_dock(&mut node, px(leading), scale);
        let frame = node.bounds().expect("frame");
        assert_eq!((frame.y0, frame.y1), (10., 900.));
        (frame.x0, frame.x1)
    };
    // The editor and listing span the window. Files covers its left part.
    assert_eq!(report(0., 1480., 274., 1.), (274., 1480.));
    assert_eq!(report(0., 2960., 274., 2.), (548., 2960.));
    // Without a dock nothing changes, even for text scrolled off the window.
    assert_eq!(report(0., 1480., 0., 1.), (0., 1480.));
    assert_eq!(report(-900., 2804., 0., 1.), (-900., 2804.));
    // Listing text at rest, scrolled beneath the dock and scrolled past it.
    assert_eq!(report(296., 4000., 274., 1.), (296., 4000.));
    assert_eq!(report(-900., 2804., 274., 1.), (274., 2804.));
    assert_eq!(report(-900., 120., 274., 1.), (120., 120.));
    let mut unplaced = Node::new(Role::Group);
    report_beside_dock(&mut unplaced, px(274.), 1.);
    assert_eq!(unplaced.bounds(), None);
}

#[test]
fn text_dims_smoothly_towards_the_window_buttons_and_nowhere_else() {
    use pell_platform::Caption;
    let lights = super::chrome::Chrome::lights(Caption::TrafficLights, px(740.));
    let fade = ButtonFade(lights);
    let bounds = lights.expect("buttons");
    assert_eq!(fade.opacity(bounds.center()), 0.15625);
    // Every direction eases to full strength, so no edge shows.
    for (x, y) in [(1., 0.), (0., 1.), (0.7, 0.7)] {
        let mut last = fade.opacity(bounds.bottom_right());
        for step in 1..60 {
            let away = point(px(x * step as f32), px(y * step as f32));
            let next = fade.opacity(bounds.bottom_right() + away);
            assert!(next >= last && next - last <= 0.0625, "{x} {y} {step}");
            last = next;
        }
        assert_eq!(last, 1.);
    }
    assert!(fade.reaches(px(-10.), px(14.)));
    assert!(!fade.reaches(px(72.), px(96.)));
    for caption in [
        Caption::System,
        Caption::Overlay {
            right: px(138.),
            height: px(32.),
        },
    ] {
        let none = ButtonFade(super::chrome::Chrome::lights(caption, px(740.)));
        assert_eq!(none.opacity(bounds.center()), 1.);
        assert!(!none.reaches(px(0.), px(48.)));
    }
}

#[test]
fn captions_change_clearance_without_insetting_the_pane() {
    let mut inset = Insets {
        leading: px(274.),
        side: px(16.),
        start: px(16.),
        end: px(74.),
        ..Default::default()
    };
    inset.clear_top(px(32.));
    assert_eq!(inset.leading, px(274.));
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
        let mut parent = in_pane(pane);
        let style = parent.style();
        assert_eq!(style.inset.left, Some(px(start).into()));
        assert_eq!(style.size.width, Some(px(width).into()));
    }
}
