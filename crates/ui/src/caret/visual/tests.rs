use super::super::{snapped, within};
use super::*;
use gpui::{Bounds, FontId, GlyphId, ShapedGlyph, ShapedRun, point, px, size};
use pell_design::caret::{Caret, selection};
use pell_views::presentation::source_rows;

// Each run lists the byte and position of its glyphs in paint order.
pub(crate) fn shape(len: usize, width: f32, runs: &[&[(usize, f32)]]) -> LineLayout {
    LineLayout {
        font_size: px(14.),
        ascent: px(13.),
        descent: px(3.),
        width: px(width),
        len,
        runs: runs
            .iter()
            .map(|glyphs| ShapedRun {
                font_id: FontId(0),
                glyphs: glyphs
                    .iter()
                    .map(|&(index, x)| ShapedGlyph {
                        id: GlyphId(0),
                        position: point(px(x), px(0.)),
                        index,
                        is_emoji: false,
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(crate) fn mono(len: usize) -> LineLayout {
    let glyphs: Vec<_> = (0..len).map(|i| (i, 8. * i as f32)).collect();
    shape(len, 8. * len as f32, &[&glyphs])
}

/// Measured lines 24 logical pixels apart, from the window's corner.
struct Sample(Vec<(SourceRow, LineLayout, Option<Rc<Visual>>)>);

impl Sample {
    fn at(&self, index: usize) -> Line<'_> {
        self.line(index).expect("row")
    }
}

impl Lines for Sample {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn visible(&self) -> Range<usize> {
        0..self.0.len()
    }

    fn owner(&self, byte: usize) -> usize {
        self.0.partition_point(|(source, ..)| source.precedes(byte))
    }

    fn line(&self, index: usize) -> Option<Line<'_>> {
        let (source, layout, visual) = self.0.get(index)?;
        Some(Line {
            layout,
            source: *source,
            id: RowId {
                block: 0,
                row: index,
            },
            visual: visual.as_ref(),
        })
    }

    fn left(&self) -> f64 {
        0.
    }

    fn top(&self, index: usize) -> f64 {
        24. * index as f64
    }

    fn input(&self, index: usize, column: usize) -> Pixels {
        self.at(index).layout.x_for_index(column)
    }
}

fn layout(text: &str, lines: impl IntoIterator<Item = LineLayout>) -> Sample {
    let rows = source_rows(text).zip(lines).map(|(source, line)| {
        let visual = Visual::measured(&line, &text[source.start..source.end]);
        (source, line, visual.map(Rc::new))
    });
    Sample(rows.collect())
}

fn plain(text: &str) -> Sample {
    let lines: Vec<_> = source_rows(text)
        .map(|row| mono(row.end - row.start))
        .collect();
    layout(text, lines)
}

fn rows(sample: &Sample) -> Shape<'_, Sample> {
    Shape {
        lines: sample,
        origin: Point::default(),
        palette: Palette::for_scheme(crate::ColorScheme::Light),
    }
}

#[test]
fn mixed_directions_give_disjoint_spans_in_any_paint_order() {
    // GPUI merges neighbouring runs of one font, whatever their direction.
    let merged = [(0, 0.), (1, 8.), (4, 16.), (2, 24.), (6, 32.)];
    let shapes = [
        shape(7, 40., &[&merged]),
        shape(7, 40., &[&merged[4..], &merged[2..4], &merged[..2]]),
    ];
    for line in shapes {
        let layout = layout("ab\u{5d0}\u{5d1}c", [line]);
        let rows = rows(&layout);
        let spans = rows.spans(0, 1..4, 0. ..40.);
        assert_eq!(spans.intervals, [8. ..16., 24. ..32.]);
        assert_eq!((spans.line_start, spans.line_break), (None, None));
        assert_eq!(rows.spans(0, 2..6, 0. ..40.).intervals.len(), 1);
        assert_eq!(selection(&rows, 1, 0..1, 0. ..40., 1..4).len(), 2);

        // Where directions meet, one byte has a place on either side.
        let stop = |byte, side| {
            let stop = rows.stop(0, Position { byte, side }).expect("stop");
            (stop.x, stop.direction)
        };
        assert_eq!(stop(2, Side::Previous), (16., Direction::Ltr));
        assert_eq!(stop(2, Side::Next), (32., Direction::Rtl));
        assert_eq!(stop(6, Side::Previous), (16., Direction::Rtl));
        assert_eq!(stop(6, Side::Next), (32., Direction::Ltr));
        assert_eq!(rows.row(0).direction, Direction::Ltr);
        for x in 0..=40 {
            let near = rows.nearest(0, x as f32).expect("nearest");
            assert!((near.x - x as f32).abs() <= 4.);
            assert_eq!(rows.stop(0, near.position), Some(near));
        }
    }
}

#[test]
fn runs_painted_from_the_right_are_put_in_place() {
    // Each step back is shorter than the font size.
    for (size, runs) in [
        (1, vec![vec![(1, 8.)], vec![(0, 0.)]]),
        (1, vec![vec![(1, 8.), (0, 0.)]]),
        (600, vec![vec![(1, 8.)], vec![(0, 0.)]]),
    ] {
        // The long line continues with ordinary text after the two letters.
        let mut runs: Vec<Vec<(usize, f32)>> = runs;
        let len = 2 * size;
        if size > 1 {
            runs.push((2..len).map(|i| (i, 8. * i as f32)).collect());
        }
        let slices: Vec<_> = runs.iter().map(Vec::as_slice).collect();
        let line = shape(len, 8. * len as f32, &slices);
        let layout = layout(&"x".repeat(len), [line]);
        let rows = rows(&layout);
        assert_eq!(rows.row(0).direction, Direction::Ltr);
        assert_eq!(layout.at(0).indexed().stretches.len(), 1);
        assert_eq!(rows.spans(0, 0..1, 0. ..16.).intervals, [0. ..8.]);
        assert_eq!(rows.spans(0, 1..2, 0. ..16.).intervals, [8. ..16.]);
        for (x, byte) in [(1., 0), (7., 1), (9., 1), (15., 2)] {
            let near = rows.nearest(0, x).expect("nearest");
            assert_eq!(near.position.byte, byte);
        }
    }
}

/// The same glyphs in one run, in a run each, and with those runs reversed.
fn painted(glyphs: &[(usize, f32)]) -> [Vec<Vec<(usize, f32)>>; 3] {
    let single: Vec<_> = glyphs.iter().map(|glyph| vec![*glyph]).collect();
    let reversed = single.iter().rev().cloned().collect();
    [vec![glyphs.to_vec()], single, reversed]
}

#[test]
fn letters_inside_a_line_are_put_in_place_by_their_text() {
    // The steps back are shorter than any part of the font size. In the last
    // line a mark reaches over the letter to its right.
    let lines: [(&str, &[(usize, f32)]); 3] = [
        ("a\u{5d0}\u{5d1}b", &[(0, 0.), (1, 12.), (3, 6.), (5, 18.)]),
        ("a\u{5d0}\u{5d1}b", &[(0, 0.), (3, 6.), (1, 12.), (5, 18.)]),
        (
            "a\u{5d0}\u{5d1}\u{5bc}b",
            &[(0, 0.), (1, 12.), (5, 13.), (3, 6.), (7, 18.)],
        ),
    ];
    for (text, glyphs) in lines {
        for tail in [0, LONG] {
            for mut runs in painted(glyphs) {
                runs.push(
                    (0..tail)
                        .map(|i| (text.len() + i, 24. + 6. * i as f32))
                        .collect(),
                );
                let slices: Vec<_> = runs.iter().map(Vec::as_slice).collect();
                let line = shape(text.len() + tail, 24. + 6. * tail as f32, &slices);
                let layout = layout(&format!("{text}{}", "x".repeat(tail)), [line]);
                let rows = rows(&layout);
                let b = text.len() - 1;
                let spans = |bytes| rows.spans(0, bytes, 0. ..24.).intervals;
                assert_eq!(spans(0..1), [0. ..6.]);
                assert_eq!(spans(1..3), [12. ..18.]);
                assert_eq!(spans(3..b), [6. ..12.]);
                assert_eq!(spans(0..3), [0. ..6., 12. ..18.]);
                assert_eq!(rows.row(0).direction, Direction::Ltr);
                let stop = |byte, side| {
                    let stop = rows.stop(0, Position { byte, side }).expect("stop");
                    (stop.x, stop.direction)
                };
                assert_eq!(stop(1, Side::Next), (18., Direction::Rtl));
                assert_eq!(stop(b, Side::Previous), (6., Direction::Rtl));
                for (x, byte) in [(7., b), (11., 3), (13., 3), (17., 1)] {
                    let near = rows.nearest(0, x).expect("nearest");
                    assert_eq!(near.position.byte, byte, "{text:?} at {x}");
                }
            }
        }
    }
}

#[test]
fn direction_follows_places_and_not_paint_order() {
    for count in [2, 600] {
        let (end, width) = (2 * count, 8. * count as f32);
        let mut glyphs: Vec<_> = (0..count)
            .map(|i| (2 * i, 8. * (count - 1 - i) as f32))
            .collect();
        for _ in 0..2 {
            for runs in painted(&glyphs) {
                let slices: Vec<_> = runs.iter().map(Vec::as_slice).collect();
                let line = shape(end, width, &slices);
                let layout = layout(&format!("{}\n", "\u{5d0}".repeat(count)), [line]);
                let rows = rows(&layout);
                assert_eq!(rows.row(0).direction, Direction::Rtl);
                let spans = rows.spans(0, 0..end + 1, -50. ..9000.);
                assert_eq!(spans.intervals, [0. ..width]);
                assert_eq!(
                    (spans.line_start, spans.line_break),
                    (Some(width), Some(0.))
                );
                let paths = selection(&rows, 1, 0..1, -50. ..9000., 0..end + 1);
                assert_eq!(horizontal(&paths[0]), -8. ..width + 3.);
                assert_eq!(
                    rows.spans(0, 0..2, 0. ..9000.).intervals,
                    [width - 8. ..width]
                );
            }
            glyphs.reverse();
        }
    }
}

#[test]
fn a_mark_that_reaches_over_a_narrow_letter_moves_no_edge() {
    let text = "ii\u{303}i";
    // The mark has its own byte, or shares the byte of its letter.
    for mark in [2, 1] {
        let line = shape(5, 9., &[&[(0, 0.), (1, 3.), (mark, -0.5), (4, 6.)]]);
        let layout = layout(text, [line]);
        let rows = rows(&layout);
        for (bytes, x) in [(0..1, 0.), (1..4, 3.), (2..4, 3.), (4..5, 6.)] {
            assert_eq!(rows.spans(0, bytes, -9. ..9.).intervals, [x..x + 3.]);
        }
    }
}

#[test]
fn one_step_back_in_a_long_line_arranges_only_its_neighbours() {
    const AT: usize = 50_000;
    let plain: Vec<_> = (0..2 * AT).map(|i| (i, 8. * i as f32)).collect();
    let mut swapped = plain.clone();
    swapped.swap(AT - 1, AT);
    // A mark reaches back over its own letter. Later bytes follow it.
    let mut marked = plain.clone();
    for glyph in &mut marked[AT..] {
        glyph.0 += 2;
    }
    marked.insert(AT, (AT, 8. * (AT - 1) as f32 - 1.));
    let mut sorted = marked.clone();
    sorted.swap(AT - 1, AT);
    let half = "x".repeat(AT);
    let accented = format!("{half}\u{301}{half}");
    let cases = [
        (swapped, half.repeat(2), AT),
        (marked, accented.clone(), AT + 2),
        (sorted, accented, AT + 2),
    ];
    for (glyphs, text, next) in cases {
        let line = shape(text.len(), 16. * AT as f32, &[&glyphs]);
        let layout = layout(&text, [line]);
        let row = layout.at(0);
        let visual = row.visual.expect("indexed when measured");
        let letters = visual.letters.as_ref().expect("a group");
        // Every place looks up its end, and only two glyphs cost more.
        assert!(visual.probes.get() <= 4 * AT + 2);
        assert_eq!((letters.places.len(), letters.arranged), (2 * AT, 2));
        assert_eq!(visual.stretches.len(), 1);

        let rows = rows(&layout);
        visual.probes.set(0);
        let edge = 8. * AT as f32;
        let spans = |bytes| rows.spans(0, bytes, edge - 400. ..edge + 400.).intervals;
        assert_eq!(spans(AT - 1..next), [edge - 8. ..edge]);
        assert_eq!(spans(next..next + 1), [edge..edge + 8.]);
        assert!(rows.nearest(0, edge).is_some());
        assert!(visual.probes.get() < 600, "{}", visual.probes.get());
    }
}

#[test]
fn a_character_without_width_never_takes_its_neighbour() {
    type Case<'a> = (&'a str, &'a [(usize, f32)], Direction);
    // Each case lists its letters from left to right.
    let cases: [Case<'static>; 3] = [
        ("a\u{200b}b", &[(0, 0.), (1, 8.), (4, 8.)], Direction::Ltr),
        (
            "\u{5d0}\u{200b}\u{5d1}",
            &[(5, 0.), (2, 8.), (0, 8.)],
            Direction::Rtl,
        ),
        (
            "\u{5d0}\u{200b}\u{200b}\u{5d1}",
            &[(8, 0.), (5, 8.), (2, 8.), (0, 8.)],
            Direction::Rtl,
        ),
    ];
    for (text, glyphs, direction) in cases {
        for turn in 0..glyphs.len() {
            let mut glyphs = glyphs.to_vec();
            glyphs.rotate_left(turn);
            for runs in painted(&glyphs) {
                let slices: Vec<_> = runs.iter().map(Vec::as_slice).collect();
                let layout = layout(text, [shape(text.len(), 16., &slices)]);
                let rows = rows(&layout);
                assert_eq!(rows.row(0).direction, direction);
                for (byte, letter) in text.char_indices() {
                    let expected = match letter {
                        '\u{200b}' => 8. ..10.,
                        'a' | '\u{5d1}' => 0. ..8.,
                        _ => 8. ..16.,
                    };
                    let bytes = byte..byte + letter.len_utf8();
                    assert_eq!(rows.spans(0, bytes, 0. ..16.).intervals, [expected]);
                }
            }
        }
    }
}

#[test]
fn a_mark_belongs_to_its_letter_on_either_side_of_it() {
    type Order<'a> = &'a [(usize, f32)];
    type Case<'a> = (&'a str, [Order<'a>; 2], [Range<f32>; 3]);
    let cases: [Case<'static>; 2] = [
        (
            "ii\u{303}i",
            [
                &[(0, 0.), (2, 2.), (1, 3.), (4, 6.)],
                &[(0, 0.), (1, 3.), (2, 2.), (4, 6.)],
            ],
            [0. ..3., 3. ..6., 6. ..9.],
        ),
        // A mark left or right of its letter in reversed text.
        (
            "\u{5d0}\u{5d1}\u{5bc}\u{5d2}",
            [
                &[(6, 0.), (4, 2.), (2, 3.), (0, 6.)],
                &[(6, 0.), (4, 4.), (2, 3.), (0, 6.)],
            ],
            [6. ..9., 3. ..6., 0. ..3.],
        ),
    ];
    for (text, orders, expected) in cases {
        let mut starts: Vec<_> = graphemes(text).map(|(at, _)| at).collect();
        starts.push(text.len());
        for glyphs in orders {
            let layout = layout(text, [shape(text.len(), 9., &[glyphs])]);
            let rows = rows(&layout);
            for (bytes, expected) in starts.windows(2).zip(&expected) {
                let spans = rows.spans(0, bytes[0]..bytes[1], 0. ..9.);
                assert_eq!(spans.intervals, std::slice::from_ref(expected));
            }
        }
    }
}

#[test]
fn a_vowel_sign_painted_first_begins_its_letter() {
    // The sign follows its consonant in the text and stands to its left.
    let text = "\u{915}\u{915}\u{93f}\u{915}";
    let line = shape(12, 29., &[&[(0, 0.), (6, 8.), (3, 13.), (9, 21.)]]);
    let layout = layout(text, [line]);
    let rows = rows(&layout);
    for (bytes, expected) in [(0..3, 0. ..8.), (3..9, 8. ..21.), (9..12, 21. ..29.)] {
        assert_eq!(rows.spans(0, bytes, 0. ..29.).intervals, [expected]);
    }
    assert_eq!(rows.row(0).direction, Direction::Ltr);
}

#[test]
fn graphemes_are_found_only_where_asked() {
    let text = "ae\u{301}\u{302}bc";
    let marked = std::slice::from_ref(&(1..6));
    assert_eq!(graphemes_at(text, vec![4, 2, 6, 4]), marked);
    assert!(graphemes_at(text, vec![0, 6]).is_empty());
    assert!(graphemes_at(text, vec![3, text.len()]).is_empty());
    assert!(graphemes_at("", vec![0, 4]).is_empty());
}

#[test]
fn offset_marks_keep_the_order_and_direction_of_their_run() {
    // The mark can come from another font than the letters around it.
    let runs: [&[&[(usize, f32)]]; 2] = [
        &[&[(6, 0.), (4, 11.), (2, 8.), (0, 16.)]],
        &[&[(6, 0.)], &[(4, 11.)], &[(2, 8.), (0, 16.)]],
    ];
    for runs in runs {
        let layout = layout("\u{5d0}\u{5d1}\u{5bc}\u{5d2}", [shape(8, 24., runs)]);
        let visual = layout.at(0).indexed();
        assert!(visual.reversed);
        assert_eq!(visual.stretches.len(), 1);
        assert_eq!(rows(&layout).spans(0, 2..6, 0. ..24.).intervals, [8. ..16.]);
    }
}

#[test]
fn repeated_starts_never_search_a_long_line_again() {
    const LEN: usize = 1 << 20;
    let mut starts = Starts::new(LEN);
    for byte in [0, 1, LEN - 1] {
        starts.insert(byte);
    }
    assert_eq!(starts.after(0), 1);
    assert_eq!(starts.after(LEN - 1), LEN);
    starts.reads.set(0);
    assert_eq!(starts.after(1), LEN - 1);
    assert!(starts.reads.get() <= 8);

    // One letter with many marks is looked up once.
    starts.reads.set(0);
    let mut visual = Visual::default();
    visual.read((0..10_000).map(|_| (1, 0.)), &starts);
    assert_eq!(visual.stretches.len(), 1);
    assert!(starts.reads.get() <= 8);

    // The same holds for a whole measured line, in paint order or sorted.
    let marks = vec![(0, 0.); 10_000];
    let last = [(LEN - 1, 8.)];
    let text = "x".repeat(LEN);
    for (runs, sorted) in [
        ([&marks[..], &last[..]], false),
        ([&last[..], &marks[..]], true),
    ] {
        let visual = Visual::measured(&shape(LEN, 16., &runs), &text).expect("long");
        assert_eq!(visual.letters.is_some(), sorted);
        assert_eq!(visual.stretches.len(), 1);
        // Sorting takes in each of these glyphs once.
        let arranged = if sorted { marks.len() + 1 } else { 0 };
        assert!(visual.probes.get() <= arranged + 16);
    }

    // Two starts that alternate cannot walk the gap between them either.
    starts.reads.set(0);
    let mut visual = Visual::default();
    visual.read((0..1000).map(|i| (1 - i % 2, 0.)), &starts);
    assert!(starts.reads.get() <= 8000);
}

#[test]
fn a_partly_selected_cluster_is_covered_whole() {
    let layout = layout("affib", [shape(5, 28., &[&[(0, 0.), (1, 8.), (4, 20.)]])]);
    let rows = rows(&layout);
    for bytes in [1..4, 2..3, 1..2, 3..4] {
        let covered = rows.spans(0, bytes, 0. ..28.).intervals;
        assert_eq!(covered.len(), 1);
        assert_eq!(covered[0], 8. ..20.);
    }
}

#[test]
fn reversed_rows_start_and_break_at_their_own_ends() {
    let edges = |rows: &Shape<'_, Sample>, bytes| {
        let paths = selection(rows, 1, 0..1, -50. ..9000., bytes);
        assert_eq!(paths.len(), 1);
        horizontal(&paths[0])
    };
    // The second line is long enough to be indexed when measured.
    for count in [2, 600] {
        let width = 8. * count as f32;
        let glyphs: Vec<_> = (0..count)
            .map(|i| (2 * (count - 1 - i), 8. * i as f32))
            .collect();
        let line = shape(2 * count, width, &[&glyphs]);
        let layout = layout(&format!("{}\n", "\u{5d0}".repeat(count)), [line]);
        assert_eq!(layout.at(0).visual.is_some(), count == 600);
        let rows = rows(&layout);
        assert_eq!(rows.row(0).direction, Direction::Rtl);
        let end = 2 * count;
        assert_eq!(edges(&rows, 0..end + 1), -8. ..width + 3.);
        assert_eq!(edges(&rows, 0..2), width - 8. ..width + 3.);
        assert_eq!(edges(&rows, end - 2..end), 0. ..8.);
        assert_eq!(edges(&rows, end - 2..end + 1), -8. ..8.);
        let stop = |byte, side| rows.stop(0, Position { byte, side }).map(|stop| stop.x);
        assert_eq!(stop(0, Side::Next), Some(width));
        assert_eq!(stop(0, Side::Previous), None);
        assert_eq!(stop(end, Side::Previous), Some(0.));
    }
    // An offset mark is painted before the letter that it belongs to.
    let line = shape(6, 16., &[&[(4, 0.), (2, 11.), (0, 8.)]]);
    let layout = layout("\u{5d1}\u{5bc}\u{5d0}", [line]);
    assert_eq!(edges(&rows(&layout), 0..4), 8. ..19.);
}

#[test]
fn selected_text_without_width_stays_visible() {
    let layout = layout(
        "a\u{200b}b\na\u{200b}\n\u{200b}",
        [
            shape(5, 16., &[&[(0, 0.), (1, 8.), (4, 8.)]]),
            shape(4, 8., &[&[(0, 0.), (1, 8.)]]),
            shape(3, 0., &[&[(0, 0.)]]),
        ],
    );
    let rows = rows(&layout);
    let edges = |index: usize, bytes| {
        let paths = selection(&rows, 3, index..index + 1, -50. ..90., bytes);
        assert_eq!(paths.len(), 1);
        horizontal(&paths[0])
    };
    assert_eq!(edges(0, 1..4), 8. ..10.);
    assert_eq!(edges(1, 7..10), 8. ..10.);
    // Wider neighbours and margins already show it.
    assert_eq!(edges(0, 0..4), -3. ..8.);
    assert_eq!(edges(1, 7..11), 8. ..16.);
    assert_eq!(edges(2, 11..14), -3. ..0.);
}

#[test]
fn extent_matches_the_edges_design_paints() {
    let layout = plain("abc\n\ndef");
    let rows = rows(&layout);
    for (index, bytes, x) in [
        (0, 0..4, 12.),
        (0, 1..4, 12.),
        (0, 1..2, 12.),
        (1, 4..5, 0.),
        (2, 5..8, 12.),
    ] {
        let paths = selection(&rows, 3, index..index + 1, -50. ..90., bytes.clone());
        let edges = horizontal(&paths[0]);
        let selected = rows.selected(index, &bytes).expect("selected row");
        let extent = selected.extent(x).expect("selected place");
        assert_eq!(
            (extent.start as f32, extent.end as f32),
            (edges.start, edges.end)
        );
    }
}

#[test]
fn rows_that_meet_past_the_cut_stay_joined() {
    let text = format!("{}\n{}", "x".repeat(10), "y".repeat(20));
    let layout = plain(&text);
    let rows = rows(&layout);
    // Bytes 2.. cover 16 to 88 above. The row below ends at 40.
    assert!(rows.joins_outside(0, 1, 2..16, 50.));
    assert!(rows.joins_outside(1, 0, 2..16, 20.));
    // From byte 6 the upper row starts at 48, right of the lower end.
    assert!(!rows.joins_outside(0, 1, 6..16, 50.));
    assert!(!rows.joins_outside(0, 1, 2..16, 200.));

    let bottom = |clip| {
        let paths = selection(&rows, 2, 0..2, clip, 2..16);
        paths[0]
            .iter()
            .filter(|arc| arc.start[1].max(arc.end[1]) <= 24.)
            .map(|arc| arc.start[1].max(arc.end[1]))
            .fold(0., f32::max)
    };
    assert_eq!(bottom(-10. ..200.), 24.);
    assert_eq!(bottom(60. ..70.), 24.);
}

#[test]
fn long_rows_read_few_glyphs_whatever_their_fonts() {
    let len = 100_000;
    let glyphs: Vec<_> = (0..len).map(|i| (i, 8. * i as f32)).collect();
    for size in [len, 2] {
        let runs: Vec<_> = glyphs.chunks(size).collect();
        let layout = layout(&"x".repeat(len), [shape(len, 8. * len as f32, &runs)]);
        let row = layout.at(0);
        let visual = row.visual.expect("indexed when measured");
        assert_eq!(
            (visual.stretches.len(), visual.letters.is_none()),
            (1, true)
        );

        let rows = rows(&layout);
        visual.probes.set(0);
        let paint = |clip| selection(&rows, 1, 0..1, clip, 10..90_000);
        assert_eq!(paint(400_000. ..400_800.).len(), 1);
        assert!(paint(790_000. ..790_800.).is_empty());
        assert!(rows.nearest(0, 400_000.).is_some());
        assert!(visual.probes.get() < 600, "{}", visual.probes.get());
    }
}

#[test]
fn mixed_rows_answer_offscreen_joins_like_a_full_walk() {
    // Two letters each way, over and over: ab, then two reversed letters.
    const GROUPS: usize = 5000;
    let mut glyphs = Vec::new();
    let mut cells = Vec::new();
    for group in 0..GROUPS {
        for (i, (byte, len)) in [(0, 1), (1, 1), (4, 2), (2, 2)].into_iter().enumerate() {
            let start = 6 * group + byte;
            let x = 8. * (4 * group + i) as f32;
            glyphs.push((start, x));
            cells.push((start..start + len, f64::from(x)));
        }
    }
    let (len, width) = (6 * GROUPS, 32. * GROUPS as f32);
    let text = "ab\u{5d0}\u{5d1}".repeat(GROUPS);
    let layout = layout(&text, [shape(len, width, &[&glyphs])]);
    let row = layout.at(0);
    let visual = row.visual.expect("indexed when measured");
    assert_eq!(visual.stretches.len(), 2 * GROUPS);
    let rows = rows(&layout);
    for bytes in [0..15_004, 14_998..len, 0..15_001, 15_002..len] {
        let mut full: Vec<Range<f64>> = Vec::new();
        for (cell, x) in &cells {
            if cell.start < bytes.end && bytes.start < cell.end {
                match full.last_mut() {
                    Some(last) if last.end == *x => last.end += 8.,
                    _ => full.push(*x..x + 8.),
                }
            }
        }
        let selected = rows.selected(0, &bytes).expect("selected row");
        let Text::Part(part) = &selected.text else {
            panic!("part of the row")
        };
        for x in [4., 79_900., 79_980., 80_004., 80_020., 80_044., 159_996.] {
            let expected = full.iter().find(|span| span.start < x && x < span.end);
            visual.probes.set(0);
            assert_eq!(part.extent(x).as_ref(), expected, "{bytes:?} at {x}");
            let range = x - 6. ..x + 6.;
            let touched = full.iter().any(|span| overlap(span, &range));
            assert_eq!(part.touches(&range), touched, "{bytes:?} at {x}");
            let touched = full.iter().any(|span| overlap(span, &(x..x + 60_000.)));
            assert_eq!(part.touches(&(x..x + 60_000.)), touched);
            assert!(visual.probes.get() < 300, "{}", visual.probes.get());
        }
        visual.probes.set(0);
        let clip = 79_600. ..80_400.;
        let visible = part.visible(clip.clone());
        let expected = full.iter().filter(|span| overlap(span, &clip)).count();
        assert_eq!(
            visible.iter().filter(|span| overlap(span, &clip)).count(),
            expected
        );
        assert!(visual.probes.get() < 2000, "{}", visual.probes.get());
    }
}

fn horizontal(path: &[pell_design::caret::Arc]) -> Range<f32> {
    let xs = || path.iter().flat_map(|arc| [arc.start[0], arc.end[0]]);
    xs().fold(f32::MAX, f32::min)..xs().fold(f32::MIN, f32::max)
}

#[test]
fn a_caret_at_the_edge_of_its_mask_stays_whole() {
    let mask = Bounds::new(point(px(10.3), px(0.)), size(px(40.), px(20.)));
    for scale in [1., 1.25, 1.5, 2.] {
        let place = |x: f32| {
            let caret = Caret {
                left: x - 1.,
                top: 1.,
                width: 2.,
                height: 17.5,
            };
            let caret = snapped(caret, Point::default(), scale);
            (caret, within(caret, px(x), mask, scale))
        };
        for x in [10.2999, 10.3, 11., 49.5, 50.3, 50.3001] {
            let (before, after) = place(x);
            assert_eq!(after.size, before.size);
            assert_eq!(after.top(), before.top());
            assert!(after.left() >= mask.left() && after.right() <= mask.right());
            let device = f32::from(after.left()) * scale;
            assert!((device - device.round()).abs() < 0.001);
        }
        // Neither a visible caret nor one that scrolled away moves.
        for x in [0., 9., 30., 52., 80.] {
            let (before, after) = place(x);
            assert_eq!(after, before);
        }
    }
}
