//! A bounded inspection page. Measure the widest row for horizontal scroll,
//! then paint and expose only the rows intersecting the viewport.
use super::{
    LISTING_SIDE,
    line::{paint_line, shape},
};
use crate::{
    Palette,
    viewport::{self, ButtonFade},
};
use gpui::{
    Bounds, ContentMask, Div, LineLayout, Pixels, Role, ScrollHandle, Stateful, Window,
    accesskit::{Node, Rect},
    canvas, point,
    prelude::*,
    px,
};
use pell_design::{BODY_SIZE, SOURCE_LINE_HEIGHT, placement::COMPACT_WIDTH};
use pell_views::presentation::{Inspection, InspectionView};
use pell_views::surface::{ByteRow, ByteRun, SurfaceKey};
use std::{fmt::Write, rc::Rc, sync::Arc};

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

pub(crate) struct Page {
    ticket: u64,
    rows: Rc<[Row]>,
    gutter: Pixels,
    width: Pixels,
}

impl Page {
    pub(super) fn measure(
        session: &Inspection,
        key: SurfaceKey,
        view: &InspectionView<'_>,
        mixed: bool,
        width: Pixels,
        p: Palette,
        window: &Window,
    ) -> Option<Self> {
        let measure = |text: &str| shape(text, px(BODY_SIZE), p.ink, window);
        let sample = measure(HEX_SAMPLE);
        let advances = HEX_SAMPLE
            .bytes()
            .enumerate()
            .filter(|(_, b)| *b != b' ')
            .map(|(i, _)| sample.x_for_index(i + 1) - sample.x_for_index(i));
        // The reader validates the complete 8 KiB page before returning a row.
        let read = |columns| session.byte_rows(key.open, key, columns, 0..usize::MAX);
        let mut rows = read(16)?;
        let last = rows.last()?.offset;
        let wide = sample.width + GAP + measure(&last.to_string()).width;
        if hex_columns(width, wide) == 8 || !equal_hex_advances(advances) {
            rows = read(8)?;
        }
        let rows: Rc<[Row]> = rows
            .into_iter()
            .map(|ByteRow { offset, runs }| {
                let body = format_runs(&runs, view.text_label, mixed.then_some(view.raw_label));
                Row {
                    offset,
                    number: measure(&offset.to_string()),
                    line: measure(&body),
                    body,
                }
            })
            .collect();
        let gutter = rows.iter().map(|row| row.number.width).max()? + GAP;
        let width = gutter + rows.iter().map(|row| row.line.width).max()?;
        Some(Self {
            ticket: session.page_id(),
            rows,
            gutter,
            width,
        })
    }

    pub(super) fn canvas(self, p: Palette, scroll: &ScrollHandle) -> impl IntoElement + use<> {
        let scroll = scroll.clone();
        let height = HEIGHT * self.rows.len() as f32;
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let clip = window.content_mask().bounds;
                let visible = viewport::visible_rows(clip, bounds.top(), HEIGHT, self.rows.len());
                let fade = ButtonFade::current(window);
                let edge = bounds.left() - scroll.offset().x + self.gutter;
                let top = |i: usize| bounds.top() + HEIGHT * i as f32;
                for i in visible.clone() {
                    let number = &self.rows[i].number;
                    let origin = point(edge - GAP - number.width, top(i));
                    paint_line(number, origin, HEIGHT, p.quiet, fade, window, cx)
                        .expect("paint offset");
                }
                // Only the body moves horizontally. Keep ink out of the gutter.
                let mask = ContentMask {
                    bounds: Bounds::from_corners(
                        point(edge.min(clip.right()), clip.top()),
                        clip.bottom_right(),
                    ),
                };
                window.with_content_mask(Some(mask), |window| {
                    for i in visible {
                        let origin = point(bounds.left() + self.gutter, top(i));
                        paint_line(&self.rows[i].line, origin, HEIGHT, p.ink, fade, window, cx)
                            .expect("paint byte row");
                    }
                });
            },
        )
        .flex_none()
        .w(self.width)
        .h(height)
    }

    pub(super) fn document(
        &self,
        listing: Stateful<Div>,
        scroll: &ScrollHandle,
        leading: Pixels,
        scale: f32,
    ) -> Stateful<Div> {
        let ticket = self.ticket;
        let rows = self.rows.clone();
        let scroll = scroll.clone();
        listing
            .role(Role::Document)
            .a11y_synthetic_children(move |builder| {
                viewport::report_beside_dock(builder.parent_node(), leading, scale);
                // The heading precedes the canvas. ScrollHandle reports unscrolled bounds.
                let Some(canvas) = scroll.bounds_for_item(1) else {
                    return;
                };
                let clip = scroll.bounds();
                let top = canvas.top() + scroll.offset().y;
                for (i, frame) in row_frames(clip, canvas, top, rows.len()) {
                    let row = &rows[i];
                    let id = builder.synthetic_node_id((ticket, row.offset));
                    builder.push_child(id, accessible_row(row.offset, &row.body, frame, scale));
                }
            })
    }
}

fn row_frames(
    clip: Bounds<Pixels>,
    canvas: Bounds<Pixels>,
    top: Pixels,
    count: usize,
) -> impl Iterator<Item = (usize, Bounds<Pixels>)> {
    viewport::visible_rows(clip, top, HEIGHT, count).map(move |i| {
        let y = top + HEIGHT * i as f32;
        let frame =
            Bounds::from_corners(point(canvas.left(), y), point(canvas.right(), y + HEIGHT))
                .intersect(&clip);
        (i, frame)
    })
}

fn accessible_row(offset: u64, body: &str, frame: Bounds<Pixels>, scale: f32) -> Node {
    let value = format!("{offset} {body}");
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
            (
                8192,
                "80 81 82 83 84 85 86 87 88 89 8A 8B 8C 8D 8E".into()
            ),
            (8207, "Text \"🌱\"".into())
        ]
    );
}

#[test]
fn one_accessible_run_per_visible_row_with_clipped_physical_bounds() {
    let bounds = |left, right, bottom| {
        Bounds::from_corners(point(px(left), px(0.)), point(px(right), px(bottom)))
    };
    let nodes: Vec<_> = row_frames(
        bounds(0., 400., 48.),
        bounds(146., 800., 240.),
        px(-30.),
        10,
    )
    .map(|(i, frame)| accessible_row(8192 + 8 * i as u64, "Text \"🌱\" Raw FF", frame, 2.))
    .collect();
    assert_eq!(nodes.len(), 3);
    for (node, (offset, top, bottom)) in
        nodes
            .iter()
            .zip([(8200, 0., 36.), (8208, 36., 84.), (8216, 84., 96.)])
    {
        assert_eq!(node.role(), Role::TextRun);
        let value = format!("{offset} Text \"🌱\" Raw FF");
        assert_eq!(node.value(), Some(value.as_str()));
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
