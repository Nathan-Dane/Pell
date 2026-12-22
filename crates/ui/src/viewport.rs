//! The renderer owns its entire clipped pane and its own scrolling.
//! Siblings added after mounting are stationary, never children of the scroller.
use super::{Palette, surfaces};
use gpui::{
    App, Bounds, ContentMask, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Stateful, UniformListScrollHandle, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
pub(super) use pell_design::placement::CLEAR;
use pell_design::{
    appearance::{SCROLL_THUMB_OPACITY, Stroke},
    placement::{self, panels},
};

/// Pixel-aligned, disjoint masks. GPUI rounds mask edges outward, so a
/// fractional join could paint one scanline twice.
#[derive(Clone, Copy)]
pub(crate) struct PaintArea {
    pub bounds: Bounds<Pixels>,
    pub regions: [Bounds<Pixels>; 2],
}

impl PaintArea {
    pub fn current(window: &Window) -> Self {
        let bounds = window.content_mask().bounds;
        if !cfg!(target_os = "macos")
            || pell_platform::caption(window) != pell_platform::Caption::TrafficLights
        {
            return Self::unclipped(bounds);
        }
        let caption = pell_platform::Caption::TrafficLights;
        let chrome = super::chrome::Chrome::layout(caption, window.viewport_size().width);
        Self::new(bounds, chrome.leading, chrome.depth, window.scale_factor())
    }

    fn unclipped(bounds: Bounds<Pixels>) -> Self {
        Self {
            bounds,
            regions: [bounds, Bounds::default()],
        }
    }

    pub fn new(bounds: Bounds<Pixels>, right: Pixels, bottom: Pixels, scale: f32) -> Self {
        if bounds.is_empty() || right <= bounds.left() || bottom <= bounds.top() {
            return Self::unclipped(bounds);
        }
        let snap = |v: Pixels| px((f32::from(v) * scale).ceil() / scale);
        let x = snap(right).clamp(bounds.left(), bounds.right());
        let y = snap(bottom).clamp(bounds.top(), bounds.bottom());
        let below = Bounds::from_corners(point(bounds.left(), y), bounds.bottom_right());
        let beside = Bounds::from_corners(point(x, bounds.top()), point(bounds.right(), y));
        Self {
            bounds,
            regions: [below, beside],
        }
    }

    fn note_mask(&self) -> Option<ContentMask<Pixels>> {
        (self.regions[0] != self.bounds).then_some(ContentMask {
            bounds: self.regions[0],
        })
    }

    pub fn paint(&self, window: &mut Window, mut draw: impl FnMut(&mut Window)) {
        if self.regions[0] == self.bounds {
            return draw(window);
        }
        for bounds in self.regions {
            if !bounds.is_empty() {
                window.with_content_mask(Some(ContentMask { bounds }), &mut draw);
            }
        }
    }
}

// Only text can repeat its paint pass. Note rows register input handlers
// and must paint once, so their page uses the lower mask alone.
pub(super) struct CaptionContent<E> {
    content: E,
    repeat_text: bool,
}

pub(super) fn listing_text(text: gpui::Text) -> CaptionContent<gpui::Text> {
    CaptionContent {
        content: text,
        repeat_text: true,
    }
}

pub(super) fn clip_note(page: Div) -> CaptionContent<Div> {
    CaptionContent {
        content: page,
        repeat_text: false,
    }
}

impl<E: Element> Element for CaptionContent<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.content.id()
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.content.source_location()
    }
    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        self.content.a11y_role()
    }
    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.content.write_a11y_info(node)
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.content.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // The scroll parent keeps its full hit area. Clip only Note's page
        // children so an invisible task cannot receive a click.
        let mask = if self.repeat_text {
            None
        } else {
            PaintArea::current(window).note_mask()
        };
        window.with_content_mask(mask, |window| {
            self.content
                .prepaint(id, inspector, bounds, layout, window, cx)
        })
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let area = PaintArea::current(window);
        let draw = |window: &mut Window| {
            self.content
                .paint(id, inspector, bounds, layout, prepaint, window, cx)
        };
        if self.repeat_text {
            area.paint(window, draw)
        } else {
            window.with_content_mask(area.note_mask(), draw)
        }
    }
}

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
/// Keeps an edge rule inside the gap around a list.
const LIST_RULE_GAP: Pixels = px(2.);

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
    window.paint_quad(fill(thumb, rgb(quiet).opacity(SCROLL_THUMB_OPACITY)));
}

/// Where a list's thumb travels, just outside the rows.
pub(super) fn list_track(list: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(list.right(), list.top()),
        size(SCROLL_THUMB_WIDTH, list.size.height),
    )
}

/// Whether rows continue above and below what a list shows.
fn hidden_rows(overflow: Pixels, scrolled: Pixels) -> [bool; 2] {
    let hidden = |distance: Pixels| distance >= px(1.);
    [hidden(scrolled.min(overflow)), hidden(overflow - scrolled)]
}

/// The position of a list, painted in the surface's inset so it never covers a
/// row or its focus ring. With a rule, a line also marks each edge where rows
/// continue. It takes no layout space or input, so scrolling is unaffected.
pub(super) fn list_cue(
    p: Palette,
    scroll: &UniformListScrollHandle,
    rule: Option<Stroke>,
) -> impl IntoElement + use<> {
    let scroll = scroll.0.borrow().base_handle.clone();
    canvas(
        |_, _, _| (),
        move |list, (), window, _| {
            let (overflow, scrolled) = (scroll.max_offset().y, -scroll.offset().y);
            let track = list_track(list);
            if let Some(thumb) = scroll_thumb(track, list.size.height, overflow, scrolled) {
                paint_scroll_thumb(thumb, p.quiet, window);
            }
            let Some(rule) = rule else {
                return;
            };
            let width = px(rule.width);
            let edges = [
                list.top() - LIST_RULE_GAP - width,
                list.bottom() + LIST_RULE_GAP,
            ];
            for (y, hidden) in edges.into_iter().zip(hidden_rows(overflow, scrolled)) {
                if hidden {
                    let line = Bounds::new(point(list.left(), y), size(list.size.width, width));
                    window.paint_quad(fill(line, surfaces::color(rule.color)));
                }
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
fn list_edges_mark_only_the_directions_with_more_rows() {
    let page = px(300.);
    assert_eq!(hidden_rows(px(0.), px(0.)), [false, false]);
    assert_eq!(hidden_rows(page, px(0.)), [false, true]);
    assert_eq!(hidden_rows(page, px(12.5)), [true, true]);
    assert_eq!(hidden_rows(page, page), [true, false]);
    // Rounding at either end is not another row.
    assert_eq!(hidden_rows(page, px(0.4)), [false, true]);
    assert_eq!(hidden_rows(page, page - px(0.4)), [true, false]);
}

#[test]
fn list_cues_fit_inside_every_surface_that_holds_a_list() {
    use pell_design::appearance::{SurfaceRole, Theme};
    for role in [SurfaceRole::Space, SurfaceRole::Menu] {
        let inset = px(Theme::default().surface(role).geometry.inset);
        // The thumb starts at the rows' edge and keeps its usual margin.
        assert_eq!(inset, SCROLL_THUMB_WIDTH + SCROLL_THUMB_INSET, "{role:?}");
        assert!(LIST_RULE_GAP + px(1.) < inset);
    }
}

#[test]
fn traffic_lights_exclude_ink_once_without_hiding_the_adjacent_header() {
    let pane = Bounds::new(point(px(0.), px(0.)), size(px(740.), px(510.)));
    for scale in [1., 1.25, 2.] {
        let area = PaintArea::new(pane, px(88.25), px(47.75), scale);
        let [below, beside] = area.regions;
        assert_eq!(
            area.note_mask().expect("task hit and paint clip").bounds,
            below
        );
        assert_eq!(below.top(), beside.bottom());
        assert_eq!((f32::from(below.top()) * scale).fract(), 0.);
        assert!(!below.intersects(&beside));
        assert_eq!(below.bottom_right(), pane.bottom_right());
        assert_eq!(beside.right(), pane.right());
        let visible = |x, y| {
            area.regions
                .iter()
                .any(|clip| clip.contains(&point(px(x), px(y))))
        };
        assert!(!visible(33., 24.));
        assert!(visible(120., 24.));
        assert!(visible(33., 49.));
    }
}

#[test]
fn fullscreen_and_offset_panes_keep_the_whole_paint_area() {
    for (x, right, depth) in [(0., 0., 0.), (0., 0., 32.), (252., 88., 48.)] {
        let pane = Bounds::new(point(px(x), px(0.)), size(px(430.), px(390.)));
        let area = PaintArea::new(pane, px(right), px(depth), 2.);
        assert_eq!(area.regions[0], pane);
        assert!(area.regions[1].is_empty());
        assert!(area.note_mask().is_none());
    }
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
