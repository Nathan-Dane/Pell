use super::{
    Arc, LineLayout, Presenter, Rc, Row, RowMetrics, SourceCapture, SourceRow, source_rows,
};

fn shift(row: SourceRow, from: usize, to: usize) -> Option<SourceRow> {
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
        let suffix = &self[last + 1..];
        let suffix_bytes = self.last()?.source.next.checked_sub(stop)?;
        if section.byte_range != (start..end)
            || section.total_bytes != end.checked_add(suffix_bytes)?
            || (owner != 0 && !section.text.starts_with(['\r', '\n']))
            || (!suffix.is_empty() && !section.text.ends_with(['\r', '\n']))
        {
            return None;
        }

        // The suffix owns the local trailing sentinel, even at EOF. Count
        // before allocating so adding one row cannot double a large buffer.
        let local_count = source_rows(&section.text)
            .count()
            .checked_sub(usize::from(!suffix.is_empty()))?;
        let capacity = first.checked_add(local_count)?.checked_add(suffix.len())?;
        let mut rows = Vec::with_capacity(capacity);
        rows.extend_from_slice(&self[..first]);
        for local in source_rows(&section.text).take(local_count) {
            let mut source = shift(local, 0, start)?;
            // A change to the preceding break leaves its glyphs intact.
            let line = if local.start == 0
                && source.end == previous.source.end
                && source.end <= delta.old.start
            {
                source.start = previous.source.start;
                previous.line.clone()
            } else {
                shape(&section.text[local.start..local.end])
            };
            rows.push(Row { source, line });
        }
        for row in suffix {
            rows.push(Row {
                source: shift(row.source, stop, end)?,
                line: row.line.clone(),
            });
        }
        debug_assert_eq!(rows.len(), capacity);
        Some(Rc::new(Self::new(rows.into_boxed_slice())))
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
        for (row, full) in patched.iter().zip(expected.iter()) {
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
            assert!(Arc::ptr_eq(&rows[old].line, &joined[new].line));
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
        let byte = rows[2].source.start;
        let units = before.utf16_range(byte..byte).expect("after CR");
        p.insert_source(&before, Some(units), "\n").expect("join");
        let joined = compare(&p, &before, &rows);
        assert!(Arc::ptr_eq(&rows[1].line, &joined[1].line));
        assert_eq!(joined[1].source.next, byte + 1);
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
        assert!(Arc::ptr_eq(&rows[4095].line, &grown[4096].line));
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
        assert!(!Arc::ptr_eq(&rows[1].line, &updated[1].line));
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
