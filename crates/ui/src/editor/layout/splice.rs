use super::blocks::Kept;
use super::{
    Arc, LineLayout, Presenter, Rc, Row, RowMetrics, SourceCapture, SourceRow, source_rows,
};

pub(super) fn shift(row: SourceRow, from: usize, to: usize) -> Option<SourceRow> {
    let map = |byte: usize| to.checked_add(byte.checked_sub(from)?);
    Some(SourceRow {
        start: map(row.start)?,
        end: map(row.end)?,
        next: map(row.next)?,
    })
}

impl RowMetrics {
    pub(super) fn splice(
        &self,
        presenter: &Presenter,
        before: &SourceCapture,
        current: &SourceCapture,
        mut shape: impl FnMut(&str) -> Arc<LineLayout>,
    ) -> Option<Rc<Self>> {
        if before.viewport().zoom != current.viewport().zoom {
            return None;
        }
        let delta = presenter.source_splice(before, current)?;
        // A preceding CR can join an inserted LF. Read the break but leave
        // the predecessor's potentially long content in its existing layout.
        let owner = self.owner(delta.old.start);
        let first = owner.saturating_sub(1);
        let last = self.owner(delta.old.end);
        let previous = self.get(first)?;
        // The text before the edit keeps its row's identity. So does the text
        // after it, unless both came from one row that is now split.
        let edited = self.get(owner)?;
        let head = (edited.source.start < delta.old.start).then_some(edited.kept.id);
        let tail = self.get(last)?.kept.id;
        let mut taken = None;
        let start = if owner == 0 { 0 } else { previous.source.end };
        let stop = self.get(last)?.source.next;
        let end = delta
            .new
            .end
            .checked_add(stop.checked_sub(delta.old.end)?)?;
        let lo = presenter.source_utf16_offset(current, start).ok()?;
        let hi = presenter.source_utf16_offset(current, end).ok()?;
        let section = presenter
            .source_window(current, lo..hi, end.checked_sub(start)?)
            .ok()?;
        let has_suffix = last + 1 < self.len();
        let suffix_bytes = self.bytes.checked_sub(stop)?;
        if section.byte_range != (start..end)
            || section.total_bytes != end.checked_add(suffix_bytes)?
            || (owner != 0 && !section.text.starts_with(['\r', '\n']))
            || (has_suffix && !section.text.ends_with(['\r', '\n']))
        {
            return None;
        }

        // The suffix owns the local trailing sentinel, even at EOF.
        let local_count = source_rows(&section.text)
            .count()
            .checked_sub(usize::from(has_suffix))?;
        let rows = source_rows(&section.text).take(local_count).map(|local| {
            let mut source = shift(local, 0, start)?;
            // A change to the preceding break leaves its glyphs intact.
            let intact = local.start == 0
                && source.end == previous.source.end
                && source.end <= delta.old.start;
            let mut kept = if intact {
                source.start = previous.source.start;
                previous.kept.again(source)
            } else {
                let text = &section.text[local.start..local.end];
                let line = shape(text);
                Kept::new(Row { source, line }, text)
            };
            let id = if intact && owner != 0 {
                Some(previous.kept.id)
            } else {
                // The first row has no predecessor. Its glyphs can stay while
                // the row itself is deleted or pushed down.
                let owns = |byte: usize| source.start <= byte && !source.precedes(byte);
                let free = |id: &u64| taken != Some(*id);
                head.filter(|_| source.start == edited.source.start)
                    .or(Some(tail).filter(|id| owns(delta.new.end) && free(id)))
            };
            if let Some(id) = id {
                kept.id = id;
                taken = Some(id);
            }
            Some(kept)
        });
        self.replace(first..last + 1, local_count, rows, section.total_bytes)
            .map(Rc::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;
    use pell_views::presentation::{SourceCommand, SourceInput};

    fn input(p: &Presenter) -> SourceInput {
        p.source_input().expect("active source")
    }

    fn seeded(text: &str) -> Presenter {
        let mut p = Presenter::untitled();
        p.replace_source(&input(&p), text).expect("seed");
        p
    }

    // Distinguish same-size replacements without a platform font system.
    fn shape(text: &str) -> Arc<LineLayout> {
        Arc::new(LineLayout {
            width: px(text.bytes().map(f32::from).sum()),
            ..Default::default()
        })
    }

    fn fresh(input: &SourceInput) -> RowMetrics {
        RowMetrics::new(
            source_rows(&input.text)
                .map(|source| Row {
                    source,
                    line: shape(&input.text[source.start..source.end]),
                })
                .collect(),
        )
    }

    fn compare(p: &Presenter, before: &SourceInput, rows: &RowMetrics) -> Rc<RowMetrics> {
        let current = p.source_capture().expect("live");
        let patched = rows.splice(p, before, &current, shape).expect("patch");
        let expected = fresh(&input(p));
        assert_eq!(patched.len(), expected.len());
        assert_eq!(patched.width, expected.width);
        for i in 0..expected.len() {
            let row = patched.at(i);
            let full = expected.at(i);
            assert_eq!(row.source, full.source);
            assert_eq!(row.line.width, full.line.width);
        }
        patched
    }

    #[test]
    fn joining_crlf_shrinks_the_widest_row_and_retains_both_sides() {
        let mut p = seeded("a\nb\rwidest\nz\n");
        let before = input(&p);
        let rows = fresh(&before);
        p.select_source_utf16(&before, 4..10).expect("widest");
        p.replace_source(&input(&p), "").expect("join");
        let joined = compare(&p, &before, &rows);
        assert!(joined.width < rows.width);
        for (old, new) in [(0, 0), (1, 1), (3, 2), (4, 3)] {
            assert!(Arc::ptr_eq(rows.at(old).line, joined.at(new).line));
        }
        let before = input(&p);
        p.source_command(&before, SourceCommand::Undo)
            .expect("split");
        compare(&p, &before, &joined);
    }

    #[test]
    fn long_predecessor_keeps_its_start_and_glyphs_across_a_crlf_join() {
        let prefix = "🌱".repeat(8192);
        let mut p = seeded(&format!("a\n{prefix}\rx\nz"));
        let before = input(&p);
        let rows = fresh(&before);
        let byte = rows.at(2).source.start;
        let units = before.utf16_range(byte..byte).expect("after CR");
        p.insert_source(&before, Some(units), "\n").expect("join");
        let joined = compare(&p, &before, &rows);
        assert!(Arc::ptr_eq(rows.at(1).line, joined.at(1).line));
        assert_eq!(joined.at(1).source.next, byte + 1);
    }

    #[test]
    fn splitting_inside_crlf_keeps_the_owning_rows_content() {
        for prefix in ["", "a\r\n"] {
            let mut p = seeded(&format!("{prefix}中\r\nz\n"));
            let before = input(&p);
            let at = prefix.len() + 2;
            p.insert_source(&before, Some(at..at), "x").expect("split");
            let split = compare(&p, &before, &fresh(&before));
            let before = input(&p);
            p.source_command(&before, SourceCommand::Undo)
                .expect("join");
            compare(&p, &before, &split);
        }
    }

    #[test]
    fn growing_empty_rows_keeps_the_suffix_and_terminal_row() {
        let mut p = seeded(&"\n".repeat(4095));
        let before = input(&p);
        let rows = fresh(&before);
        p.insert_source(&before, Some(2048..2048), "\n")
            .expect("grow");
        let grown = compare(&p, &before, &rows);
        assert_eq!(grown.len(), 4097);
        assert!(Arc::ptr_eq(rows.at(4095).line, grown.at(4096).line));
    }

    #[test]
    fn final_empty_row_is_kept_once_with_or_without_a_suffix() {
        let mut p = seeded("🌱\r\n");
        let before = input(&p);
        p.insert_source(&before, Some(0..2), "中").expect("shorten");
        let rows = compare(&p, &before, &fresh(&before));
        let before = input(&p);
        p.insert_source(&before, Some(3..3), "x\r").expect("append");
        let rows = compare(&p, &before, &rows);
        let before = input(&p);
        p.replace_source(&before, "\n").expect("complete CRLF");
        compare(&p, &before, &rows);
    }

    #[test]
    fn changed_marks_reshape_even_when_byte_lengths_match() {
        let mut p = seeded("a\nX\nz");
        let before = input(&p);
        p.mark_source(&before, Some(2..3), "中", None)
            .expect("mark");
        let rows = compare(&p, &before, &fresh(&before));
        let before = input(&p);
        p.mark_source(&before, None, "木", None).expect("update");
        let updated = compare(&p, &before, &rows);
        assert!(!Arc::ptr_eq(rows.at(1).line, updated.at(1).line));
        let before = input(&p);
        p.replace_source(&before, "🌱\r").expect("commit");
        compare(&p, &before, &updated);
    }

    #[test]
    fn stale_skipped_and_zoomed_frames_require_fresh_measurement() {
        let mut p = seeded("a");
        let before = input(&p);
        let rows = fresh(&before);
        p.replace_source(&before, "b").expect("first");
        let first = input(&p);
        p.zoom_source(&first, first.viewport.zoom.larger())
            .expect("zoom");
        assert!(rows.splice(&p, &before, &input(&p), shape).is_none());
        p.zoom_source(&first, first.viewport.zoom).expect("restore");
        p.replace_source(&first, "c").expect("second");
        assert!(rows.splice(&p, &before, &first, shape).is_none());
        assert!(rows.splice(&p, &before, &input(&p), shape).is_none());
    }
}
