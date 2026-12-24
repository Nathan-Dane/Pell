//! Count rows once per page layout. Prepaint shapes the visible window and
//! grows the horizontal scroll extent as wider rows come into view.
use super::{
    LISTING_SIDE,
    line::{paint_line, shape},
};
use crate::{
    Host, Palette, Screen,
    viewport::{self, ButtonFade},
};
use gpui::{
    Bounds, ContentMask, Div, Entity, LineLayout, Pixels, Role, ScrollHandle, Stateful, Window,
    accesskit::{Node, Rect},
    canvas, point,
    prelude::*,
    px,
};
use pell_design::{BODY_SIZE, SOURCE_LINE_HEIGHT, placement::COMPACT_WIDTH};
use pell_views::presentation::{Inspection, InspectionView};
use pell_views::surface::{ByteRow, ByteRun, SurfaceKey};
use pell_views::window::WindowSessions;
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    ops::Range,
    rc::Rc,
    sync::Arc,
};

const HEIGHT: Pixels = px(SOURCE_LINE_HEIGHT);
const GAP: Pixels = px(16.);
const HEX_SAMPLE: &str = "01 23 45 67 89 AB CD EF 01 23 45 67 89 AB CD EF";

fn hex_columns(pane_width: Pixels, wide_row: Pixels) -> usize {
    let available = pane_width - px(2. * LISTING_SIDE);
    if pane_width > px(COMPACT_WIDTH) && available >= wide_row {
        16
    } else {
        8
    }
}

// A substituted face can be proportional. In that case prefer compact rows
// and still measure the actual strings rather than assuming a cell width.
fn equal_hex_advances(mut widths: impl Iterator<Item = Pixels>) -> bool {
    widths
        .next()
        .is_some_and(|first| first > px(0.) && widths.all(|width| (width - first).abs() < px(0.01)))
}

// Quote text, including newlines, so a literal label cannot forge a raw row.
// Adjacent raw spans share a label even across a reader's span boundary.
fn format_runs(runs: &[ByteRun<'_>], text: &str, raw: Option<&str>) -> String {
    let mut body = String::new();
    let mut in_raw = false;
    for run in runs {
        if !body.is_empty() {
            body.push(' ');
        }
        match run {
            ByteRun::Text(value) => {
                write!(body, "{text} {value:?}").expect("string");
                in_raw = false;
            }
            ByteRun::Raw(bytes) => {
                if !in_raw && let Some(raw) = raw {
                    write!(body, "{raw} ").expect("string");
                }
                for (i, byte) in bytes.iter().enumerate() {
                    if i != 0 {
                        body.push(' ');
                    }
                    write!(body, "{byte:02X}").expect("string");
                }
                in_raw = true;
            }
        }
    }
    body
}

struct Row {
    offset: u64,
    body: String,
    number: Arc<LineLayout>,
    line: Arc<LineLayout>,
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    surface: SurfaceKey,
    pane: Pixels,
    scale: f32,
}

#[derive(Clone, Copy)]
struct Layout {
    key: LayoutKey,
    columns: usize,
    count: usize,
    gutter: Pixels,
    width: Pixels,
}

// Only geometry follows a parked tab. No borrowed runs, page copies or
// shaped text survive the frame.
#[derive(Default)]
pub(crate) struct ByteMetrics(Cell<Option<Layout>>);

impl ByteMetrics {
    pub(crate) fn clear(&self) {
        self.0.set(None);
    }

    fn layout(
        &self,
        session: &Inspection,
        key: LayoutKey,
        measure: impl Fn(&str) -> Arc<LineLayout>,
    ) -> Option<Layout> {
        if session.surface_key(key.surface.open)? != key.surface {
            return None;
        }
        let previous = self.0.get();
        if let Some(layout) = previous
            && layout.key == key
        {
            return Some(layout);
        }
        // Views validates the 8 KiB bound and owns scalar-safe row breaks.
        // Count the borrowed rows without formatting or shaping their contents.
        let count = |columns| {
            let rows = session.byte_rows(key.surface.open, key.surface, columns, 0..usize::MAX)?;
            Some((rows.len(), rows.last()?.offset))
        };
        // The last offset has the most digits, but a proportional fallback
        // can make an earlier offset wider. Sample the digits once per layout.
        let sample = measure(HEX_SAMPLE);
        let advance = |i| sample.x_for_index(i + 1) - sample.x_for_index(i);
        let widest = HEX_SAMPLE
            .bytes()
            .enumerate()
            .filter(|(_, b)| b.is_ascii_digit())
            .map(|(i, _)| advance(i))
            .max()
            .expect("decimal digits in hex sample");
        let offset_gutter = |last: u64| widest * last.to_string().len() as f32 + GAP;
        let advances = HEX_SAMPLE
            .bytes()
            .enumerate()
            .filter(|(_, b)| *b != b' ')
            .map(|(i, _)| advance(i));
        let mut columns = 8;
        let mut dimensions = None;
        if key.pane > px(COMPACT_WIDTH) && equal_hex_advances(advances) {
            let (len, last) = count(16)?;
            let gutter = offset_gutter(last);
            columns = hex_columns(key.pane, sample.width + gutter);
            if columns == 16 {
                dimensions = Some((len, gutter));
            }
        }
        let (count, gutter) = match dimensions {
            Some(pair) => pair,
            None => {
                let (len, last) = count(8)?;
                (len, offset_gutter(last))
            }
        };
        // Resizing within the same column layout keeps all known reach.
        let width = previous
            .filter(|old| {
                old.key.surface == key.surface
                    && old.key.scale == key.scale
                    && old.columns == columns
            })
            .map_or(gutter, |old| old.width);
        let layout = Layout {
            key,
            columns,
            count,
            gutter,
            width,
        };
        self.0.set(Some(layout));
        Some(layout)
    }

    fn grow(&self, key: LayoutKey, width: Pixels) -> bool {
        let Some(mut layout) = self.0.get() else {
            return false;
        };
        if layout.key != key || width <= layout.width {
            return false;
        }
        layout.width = width;
        self.0.set(Some(layout));
        true
    }

    pub(super) fn page(
        &self,
        session: &Inspection,
        surface: SurfaceKey,
        view: &InspectionView<'_>,
        mixed: bool,
        pane: Pixels,
        window: &Window,
    ) -> Option<Page> {
        let key = LayoutKey {
            surface,
            pane,
            scale: window.scale_factor(),
        };
        let layout = self.layout(session, key, |text| shape(text, px(BODY_SIZE), 0, window))?;
        Some(Page {
            ticket: session.page_id(),
            text: view.text_label,
            raw: mixed.then_some(view.raw_label),
            layout,
            prepared: Rc::default(),
        })
    }
}

pub(crate) struct Page {
    ticket: u64,
    text: &'static str,
    raw: Option<&'static str>,
    layout: Layout,
    prepared: Rc<RefCell<Option<Prepared>>>,
}

struct Prepared {
    grew: bool,
    frame: Frame,
    visible: Range<usize>,
    start: usize,
    rows: Vec<Row>,
}

impl Prepared {
    fn row(&self, index: usize) -> &Row {
        &self.rows[index - self.start]
    }
}

fn request(visible: Range<usize>, count: usize) -> Range<usize> {
    if visible.is_empty() {
        return visible;
    }
    visible.start.saturating_sub(1)..(visible.end + 1).min(count)
}

impl Page {
    fn prepare(
        &self,
        sessions: &WindowSessions,
        metrics: &ByteMetrics,
        mut frame: Frame,
        scale: f32,
        measure: impl Fn(&str) -> Arc<LineLayout>,
    ) -> Option<Prepared> {
        let Layout {
            key,
            columns,
            count,
            gutter,
            width,
        } = self.layout;
        let Screen::Inspection(session) = sessions.active()? else {
            return None;
        };
        let open = sessions.active_id()?;
        if metrics.0.get()?.key != key || key.scale != scale {
            return None;
        }
        let visible = frame.visible(count);
        let range = request(visible.clone(), count);
        let start = range.start;
        let rows = session.byte_rows(open, key.surface, columns, range)?;
        let mut widest = width;
        let rows = rows
            .into_iter()
            .map(|ByteRow { offset, runs }| {
                let body = format_runs(&runs, self.text, self.raw);
                let line = measure(&body);
                widest = widest.max(gutter + line.width);
                Row {
                    offset,
                    number: measure(&offset.to_string()),
                    line,
                    body,
                }
            })
            .collect();
        let grew = metrics.grow(key, widest);
        if grew {
            frame.canvas.size.width = frame.canvas.size.width.max(widest);
        }
        Some(Prepared {
            frame,
            visible,
            start,
            rows,
            grew,
        })
    }

    pub(super) fn canvas(
        self,
        p: Palette,
        scroll: &ScrollHandle,
        host: Entity<Host>,
    ) -> impl IntoElement + use<> {
        let scroll = scroll.clone();
        let Layout {
            count,
            width,
            gutter,
            ..
        } = self.layout;
        let prepared = self.prepared.clone();
        canvas(
            move |bounds, window, cx| {
                // Use GPUI's snapped translation and the unscrolled gutter.
                let layout = scroll.bounds_for_item(1).expect("tracked byte canvas");
                let frame = Frame::new(layout, bounds, window.content_mask().bounds);
                let host = host.read(cx);
                let page = self.prepare(
                    &host.sessions,
                    &host.tabs.byte_metrics,
                    frame,
                    window.scale_factor(),
                    |text| shape(text, px(BODY_SIZE), p.ink, window),
                );
                // Paint the wider row now. Only the scroll limit needs
                // another layout, and only on a strict increase.
                if page.as_ref().is_some_and(|page| page.grew) {
                    window.request_animation_frame();
                }
                *self.prepared.borrow_mut() = page;
            },
            move |_, (), window, cx| {
                let prepared = prepared.borrow();
                let Some(page) = prepared.as_ref() else {
                    return;
                };
                let frame = page.frame;
                let fade = ButtonFade::current(window);
                let edge = frame.left + gutter;
                for i in page.visible.clone() {
                    let number = &page.row(i).number;
                    let origin = point(edge - GAP - number.width, frame.top(i));
                    paint_line(number, origin, HEIGHT, p.quiet, fade, window, cx)
                        .expect("paint offset");
                }
                let clip = frame.clip;
                let mask = ContentMask {
                    bounds: Bounds::from_corners(
                        point(edge.min(clip.right()), clip.top()),
                        clip.bottom_right(),
                    ),
                };
                window.with_content_mask(Some(mask), |window| {
                    for i in page.visible.clone() {
                        let origin = point(frame.canvas.left() + gutter, frame.top(i));
                        paint_line(&page.row(i).line, origin, HEIGHT, p.ink, fade, window, cx)
                            .expect("paint byte row");
                    }
                });
            },
        )
        .flex_none()
        .w(width)
        .h(HEIGHT * count as f32)
    }

    pub(super) fn document(
        &self,
        listing: Stateful<Div>,
        leading: Pixels,
        scale: f32,
    ) -> Stateful<Div> {
        let ticket = self.ticket;
        let prepared = self.prepared.clone();
        listing
            .role(Role::Document)
            .a11y_synthetic_children(move |builder| {
                viewport::report_beside_dock(builder.parent_node(), leading, scale);
                let prepared = prepared.borrow();
                let Some(page) = prepared.as_ref() else {
                    return;
                };
                for i in page.visible.clone() {
                    let bounds = page.frame.row_bounds(i);
                    let row = page.row(i);
                    let id = builder.synthetic_node_id((ticket, row.offset));
                    builder.push_child(id, accessible_row(row.offset, &row.body, bounds, scale));
                }
            })
    }
}

// A single prepaint snapshot serves both the parent accessibility callback
// and the canvas paint pass. Only the offset column stays fixed horizontally.
#[derive(Clone, Copy)]
struct Frame {
    canvas: Bounds<Pixels>,
    left: Pixels,
    clip: Bounds<Pixels>,
}

impl Frame {
    fn new(layout: Bounds<Pixels>, canvas: Bounds<Pixels>, clip: Bounds<Pixels>) -> Self {
        Self {
            canvas,
            left: layout.left(),
            clip,
        }
    }

    fn visible(self, count: usize) -> std::ops::Range<usize> {
        viewport::visible_rows(self.clip, self.canvas.top(), HEIGHT, count)
    }

    fn top(self, i: usize) -> Pixels {
        self.canvas.top() + HEIGHT * i as f32
    }

    fn row_bounds(self, i: usize) -> Bounds<Pixels> {
        let y = self.top(i);
        Bounds::from_corners(point(self.left, y), point(self.canvas.right(), y + HEIGHT))
            .intersect(&self.clip)
    }
}

fn accessible_row(offset: u64, body: &str, frame: Bounds<Pixels>, scale: f32) -> Node {
    // AccessKit concatenates adjacent runs verbatim.
    let value = format!("{offset} {body}\n");
    let mut node = Node::new(Role::TextRun);
    node.set_character_lengths(
        value
            .chars()
            .map(|c| c.len_utf8() as u8)
            .collect::<Vec<_>>(),
    );
    node.set_value(value);
    let physical = |v: Pixels| f64::from(f32::from(v) * scale);
    node.set_bounds(Rect::new(
        physical(frame.left()),
        physical(frame.top()),
        physical(frame.right()),
        physical(frame.bottom()),
    ));
    node
}

#[test]
fn hex_columns_account_for_dock_clearance_and_gutter() {
    assert_eq!(hex_columns(px(430.), px(376.)), 8);
    assert_eq!(hex_columns(px(630.), px(423.)), 8);
    assert_eq!(hex_columns(px(643.), px(611.)), 8);
    assert_eq!(hex_columns(px(654.75), px(611.)), 8);
    assert_eq!(hex_columns(px(655.), px(611.)), 16);
    assert_eq!(hex_columns(px(740.), px(423.)), 16);
    // A docked panel leaves 488 px of a 740 px window.
    assert_eq!(hex_columns(px(488.), px(423.)), 8);
}

#[test]
fn hex_alignment_requires_equal_mono_advances() {
    let advances = |narrow| {
        HEX_SAMPLE
            .bytes()
            .filter(|b| *b != b' ')
            .map(move |b| if narrow && b == b'1' { px(5.) } else { px(8.5) })
    };
    assert!(equal_hex_advances(advances(false)));
    assert!(!equal_hex_advances(advances(true)));
    assert!(!equal_hex_advances([px(0.); 16].into_iter()));
}

#[test]
fn literal_escapes_and_labels_cannot_create_raw_rows() {
    let runs = [
        ByteRun::Text("\\xFF\nRaw FF"),
        ByteRun::Raw(&[255]),
        ByteRun::Text("80 81"),
        ByteRun::Raw(&[0]),
    ];
    assert_eq!(
        format_runs(&runs, "Text", Some("Raw")),
        "Text \"\\\\xFF\\nRaw FF\" Raw FF Text \"80 81\" Raw 00"
    );
}

#[test]
fn compact_hex_rows_include_the_tail_and_share_the_block_heading() {
    use pell_views::{
        operations::OpenId,
        presentation::{SourcePage, SourceSpan},
    };
    let mut session = Inspection::new(|_| {
        Ok(SourcePage {
            offset: 8192,
            spans: vec![
                SourceSpan::Raw((0x80..0x85).collect()),
                SourceSpan::Raw((0x85..=0x8e).collect()),
                SourceSpan::Text("🌱".into()),
            ],
            editable: None,
            more: false,
        })
    });
    let response = session.take_read().expect("read").execute();
    assert!(session.deliver(response));
    let open = OpenId::new();
    let key = session.surface_key(open).expect("page");
    let rows = |columns| {
        session
            .byte_rows(open, key, columns, 0..3)
            .expect("rows")
            .into_iter()
            .map(|row| (row.offset, format_runs(&row.runs, "Text", None)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(8),
        [
            (8192, "80 81 82 83 84 85 86 87".into()),
            (8200, "88 89 8A 8B 8C 8D 8E".into()),
            (8207, "Text \"🌱\"".into())
        ]
    );
    assert_eq!(
        rows(16),
        [
            (8192, "80 81 82 83 84 85 86 87 88 89 8A 8B 8C 8D 8E".into()),
            (8207, "Text \"🌱\"".into())
        ]
    );
}

#[test]
fn one_accessible_run_per_visible_row_with_clipped_physical_bounds() {
    let bounds = |left, right, bottom| {
        Bounds::from_corners(point(px(left), px(0.)), point(px(right), px(bottom)))
    };
    let mut canvas = bounds(146., 800., 240.);
    canvas.origin.y = px(-30.);
    let frame = Frame {
        canvas,
        left: px(146.),
        clip: bounds(0., 400., 48.),
    };
    let nodes: Vec<_> = frame
        .visible(10)
        .map(|i| {
            accessible_row(
                8192 + 8 * i as u64,
                "Text \"🌱\" Raw FF",
                frame.row_bounds(i),
                2.,
            )
        })
        .collect();
    let joined: String = nodes
        .iter()
        .map(|node| node.value().expect("text run"))
        .collect();
    assert_eq!(
        joined,
        "8200 Text \"🌱\" Raw FF\n8208 Text \"🌱\" Raw FF\n8216 Text \"🌱\" Raw FF\n"
    );
    assert_eq!(nodes.len(), 3);
    for (node, (offset, top, bottom)) in
        nodes
            .iter()
            .zip([(8200, 0., 36.), (8208, 36., 84.), (8216, 84., 96.)])
    {
        assert_eq!(node.role(), Role::TextRun);
        let value = format!("{offset} Text \"🌱\" Raw FF\n");
        assert_eq!(node.value(), Some(value.as_str()));
        assert_eq!(node.character_lengths().last(), Some(&1));
        assert_eq!(
            node.character_lengths()
                .iter()
                .map(|&n| usize::from(n))
                .sum::<usize>(),
            value.len()
        );
        assert_eq!(node.bounds(), Some(Rect::new(292., top, 800., bottom)));
    }
}

#[test]
fn snapped_canvas_keeps_the_gutter_fixed_and_excludes_rows_touching_the_edge() {
    // GPUI prepaint positions for a scroll of (-12.7, -48.2) at 125% and 150%.
    // The first row ends at the top and the fourth begins at the bottom.
    for (scale, dx) in [(1.25, -16.), (1.5, -19.)] {
        let layout = Bounds::from_corners(point(px(40.), px(24.)), point(px(240.), px(264.)));
        let mut canvas = layout;
        canvas.origin += point(px(dx / scale), px(-48.));
        let clip = Bounds::from_corners(point(px(0.), px(0.)), point(px(300.), px(48.)));
        let frame = Frame::new(layout, canvas, clip);
        assert_eq!(frame.visible(10), 1..3);
        assert_eq!(frame.top(1), px(0.));
        assert_eq!(frame.left, px(40.));
        assert_eq!(frame.canvas.left(), px(40. + dx / scale));
        let node = accessible_row(8, "FF", frame.row_bounds(1), scale);
        let bounds = node.bounds().expect("visible row");
        assert_eq!(bounds.x0, f64::from(40. * scale));
        assert!((bounds.x1 - f64::from(240. * scale + dx)).abs() < 0.001);
        assert_eq!((bounds.y0, bounds.y1), (0., f64::from(24. * scale)));
    }
}

#[cfg(test)]
mod metrics_tests;
