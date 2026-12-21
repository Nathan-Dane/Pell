//! GPUI prunes unused layouts by strong count. Keep one displaced line alive
//! for Undo, leaving every lookup and font decision to the window text system.
use super::{Arc, LineLayout, Measured, Rc, RowMetrics, SourceCapture};
use gpui::{ShapedGlyph, ShapedRun};

const MIN_BYTES: usize = 64 * 1024;
const MAX_BYTES: usize = 128 * 1024;
const MAX_RUNS: usize = 32_768;
const MAX_ESTIMATE: usize = 4 * 1024 * 1024;

pub(in crate::editor) fn update(
    displaced: &mut Option<Arc<LineLayout>>,
    previous: Option<&Measured>,
    current: Option<&Measured>,
) {
    let pair = previous.zip(current).filter(|(old, new)| {
        old.scale == new.scale
            && Rc::ptr_eq(&old.text_system, &new.text_system)
            && compatible(&old.input, &new.input)
    });
    let lines =
        pair.and_then(|(old, new)| Some((single(&old.layout.rows)?, single(&new.layout.rows)?)));
    rotate(displaced, lines);
}

fn compatible(old: &SourceCapture, new: &SourceCapture) -> bool {
    !old.is_marked()
        && !new.is_marked()
        && old.binding().same_binding(new.binding())
        && old.viewport().zoom == new.viewport().zoom
}

fn single(rows: &RowMetrics) -> Option<&Arc<LineLayout>> {
    (rows.len() == 1 && (MIN_BYTES..=MAX_BYTES).contains(&rows.bytes)).then(|| rows.at(0).line)
}

fn rotate(
    displaced: &mut Option<Arc<LineLayout>>,
    lines: Option<(&Arc<LineLayout>, &Arc<LineLayout>)>,
) {
    *displaced = match lines {
        // A stable redraw cannot change immutable run costs.
        Some((old, new)) if Arc::ptr_eq(old, new) => return,
        Some((old, new)) if fits(old) && fits(new) => Some(old.clone()),
        _ => None,
    };
}

// Admission estimate only. Charge GPUI's text key, run capacity and visible
// glyph lengths. Glyph allocation capacity is private. Fixed allowances for
// metadata and allocation overhead cannot bound actual process memory.
fn fits(line: &LineLayout) -> bool {
    if line.runs.len() > MAX_RUNS {
        return false;
    }
    let glyphs = line
        .runs
        .iter()
        .try_fold(0usize, |total, run| total.checked_add(run.glyphs.len()));
    glyphs
        .and_then(|count| estimate(line.len, line.runs.capacity(), line.runs.len(), count))
        .is_some_and(|bytes| bytes <= MAX_ESTIMATE)
}

fn estimate(text: usize, capacity: usize, runs: usize, glyphs: usize) -> Option<usize> {
    256usize
        .checked_add(text)?
        .checked_add(capacity.checked_mul(size_of::<ShapedRun>())?)?
        .checked_add(glyphs.checked_mul(size_of::<ShapedGlyph>())?)?
        .checked_add(runs.checked_mul(32)?)
}

#[cfg(test)]
mod tests {
    use super::super::{Presenter, Row, SourceRow};
    use super::*;

    fn line(len: usize) -> Arc<LineLayout> {
        Arc::new(LineLayout {
            len,
            ..Default::default()
        })
    }

    #[test]
    fn only_one_long_row_including_both_byte_limits() {
        let row = |len| Row {
            source: SourceRow {
                start: 0,
                end: len,
                next: len,
            },
            line: line(len),
        };
        for (len, eligible) in [
            (MIN_BYTES - 1, false),
            (MIN_BYTES, true),
            (MAX_BYTES, true),
            (MAX_BYTES + 1, false),
        ] {
            let rows = RowMetrics::new(Box::new([row(len)]));
            assert_eq!(single(&rows).is_some(), eligible);
        }
        let mut first = row(MIN_BYTES);
        first.source.next += 1;
        let rows = RowMetrics::new(Box::new([first, row(0)]));
        assert!(single(&rows).is_none());
    }

    #[test]
    fn binding_zoom_and_marks_must_match_an_unmarked_source() {
        let mut p = Presenter::source_fixture();
        let capture = |p: &Presenter| p.source_capture().expect("source");
        let before = capture(&p);
        assert!(!compatible(&before, &capture(&Presenter::source_fixture())));
        p.insert_source(&before, None, "x").expect("edit");
        let edited = capture(&p);
        assert!(compatible(&before, &edited));
        p.mark_source(&edited, None, "文", None).expect("mark");
        let marked = capture(&p);
        assert!(!compatible(&edited, &marked));
        assert!(!compatible(&marked, &edited));
        p.cancel_source(&marked).expect("cancel");
        p.zoom_source(&capture(&p), edited.viewport().zoom.larger())
            .expect("zoom");
        assert!(!compatible(&edited, &capture(&p)));
    }

    #[test]
    fn redraw_preserves_one_displaced_owner_until_eviction_or_reset() {
        let a = line(MIN_BYTES);
        let b = line(MIN_BYTES);
        let c = line(MIN_BYTES);
        let weak = Arc::downgrade(&a);
        let mut slot = None;
        rotate(&mut slot, Some((&a, &b)));
        drop(a);
        rotate(&mut slot, Some((&b, &b)));
        assert_eq!(weak.strong_count(), 1);
        assert_eq!(Arc::strong_count(&b), 1);
        rotate(&mut slot, Some((&b, &c)));
        assert!(weak.upgrade().is_none());
        assert_eq!(Arc::strong_count(&b), 2);
        update(&mut slot, None, None);
        assert_eq!(Arc::strong_count(&b), 1);
        assert!(slot.is_none());
    }

    #[test]
    fn excess_runs_on_either_side_clear_the_slot() {
        let run = ShapedRun {
            font_id: gpui::FontId(0),
            glyphs: Default::default(),
        };
        let mut heavy = LineLayout {
            len: MIN_BYTES,
            runs: vec![run; MAX_RUNS + 1],
            ..Default::default()
        };
        let last = heavy.runs.pop().expect("extra run");
        assert!(fits(&heavy));
        heavy.runs.push(last);
        let heavy = Arc::new(heavy);
        let light = line(MIN_BYTES);
        for pair in [(&heavy, &light), (&light, &heavy)] {
            let mut slot = Some(line(MIN_BYTES));
            rotate(&mut slot, Some(pair));
            assert!(slot.is_none());
        }
    }

    #[test]
    fn estimate_charges_spare_runs_and_rejects_overflow() {
        let base = 256 + MIN_BYTES + 2 * size_of::<ShapedRun>() + 32;
        assert_eq!(
            estimate(MIN_BYTES, 2, 1, 3),
            Some(base + 3 * size_of::<ShapedGlyph>())
        );
        assert_eq!(estimate(usize::MAX, 0, 0, 0), None);
        assert_eq!(estimate(0, usize::MAX, 0, 0), None);
        assert_eq!(estimate(0, 0, usize::MAX, 0), None);
        assert_eq!(estimate(0, 0, 0, usize::MAX), None);
        let mut layout = LineLayout {
            len: MAX_ESTIMATE - 256,
            ..Default::default()
        };
        assert!(fits(&layout));
        layout.len += 1;
        assert!(!fits(&layout));
    }
}
