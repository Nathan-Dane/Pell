//! Places the note's rows for the shared painter.
use super::{Editor, Layout, Measured, Pixels, Point, Presenter, Range, SourceChange, row_size};
#[cfg(test)]
pub(super) use crate::caret::visual::LONG;
use crate::caret::visual::{Line, Lines, Shape, wide};
use crate::caret::{
    animation::{Frame, View},
    settle::{self, Change, Pointer},
};
use crate::editor::{PaintEvent, Placement};
use gpui::{App, Window};
use pell_design::caret::RowId;

pub(super) type Rows<'a> = Shape<'a, Layout>;

impl<'a> Rows<'a> {
    /// Choose an origin near the viewport.
    pub fn new(layout: &'a Layout, origin: Point<Pixels>) -> Self {
        Self {
            lines: layout,
            origin,
            palette: layout.palette,
        }
    }
}

fn current_capture(presenter: &Presenter, input: &super::SourceCapture) -> bool {
    presenter.source_utf16_offset(input, 0).is_ok()
        && presenter.source_capture().is_some_and(|current| {
            current.viewport() == input.viewport()
                && current.change_from(input) == SourceChange::Unchanged
        })
}

// Only adopted frames carry this latch. The first affordable draw may
// itself be an edit, so wait for a later change before restarting.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Pace {
    Live,
    Over,
    Waiting,
}

impl Pace {
    fn next(self, over: bool, change: SourceChange) -> Self {
        match (over, self, change) {
            (true, _, _) => Self::Over,
            (false, Self::Over, _) | (false, Self::Waiting, SourceChange::Unchanged) => {
                Self::Waiting
            }
            _ => Self::Live,
        }
    }
}

fn over_budget(accessible: bool, bytes: usize, rows: usize, dense: impl FnOnce() -> bool) -> bool {
    // Readback emits every source run, including the final empty run.
    (accessible && (bytes > 65_536 || rows > 1024)) || dense()
}

impl Editor {
    pub(in crate::editor) fn remember_pointer(
        &mut self,
        previous: Option<Pointer>,
        plain_press: bool,
    ) {
        self.event.pointer = None;
        if let Some(old) = &self.measured
            && let Some(at) = self.animation.elapsed()
        {
            self.event
                .remember(&old.input, &old.layout, previous, at, plain_press);
        }
    }
}

impl PaintEvent {
    pub(in crate::editor) fn live_pointer(&self, presenter: &Presenter) -> Option<Pointer> {
        let pointer = self.pointer?;
        // Further Shift movements can supersede the head before adoption.
        // Only a continuous extension retains the same pointer anchor.
        let input = self.capture.as_ref()?;
        if self.placement == Placement::Programmatic
            || input.selection().anchor != pointer.selection.anchor
            || !current_capture(presenter, input)
        {
            return None;
        }
        Some(pointer)
    }

    fn remember(
        &mut self,
        painted: &super::SourceCapture,
        layout: &Layout,
        previous: Option<Pointer>,
        at: std::time::Duration,
        plain_press: bool,
    ) {
        self.pointer = None;
        let Some(input) = &self.capture else { return };
        if self.composing
            || input.is_marked()
            || painted.is_marked()
            || !super::same_rows(input, painted, painted.binding())
        {
            return;
        }
        let selection = input.selection();
        let from = previous.map_or(painted.selection(), |p| p.selection);
        let crossed = if layout.row(from.head.byte) != layout.row(selection.head.byte) {
            Some(at)
        } else {
            previous.and_then(|p| p.crossed)
        };
        let pressed_at = if plain_press {
            input.selected().is_empty().then_some(at)
        } else {
            previous
                .filter(|p| p.selection.anchor == selection.anchor)
                .and_then(|p| p.pressed_at)
        };
        self.pointer = Some(Pointer {
            selection,
            pressed_at,
            at,
            crossed,
        });
    }

    pub(in crate::editor) fn vertical(
        &mut self,
        input: &super::SourceCapture,
        extend: bool,
        previous: Option<Pointer>,
    ) {
        self.keyboard(input, false);
        if extend
            && self
                .capture
                .as_ref()
                .is_some_and(|after| after.change_from(input) == SourceChange::Selection)
        {
            self.pointer = previous;
        }
    }
}

impl Measured {
    pub(in crate::editor) fn sample(
        &mut self,
        editor: &Editor,
        presenter: &Presenter,
        retained_rows: bool,
        window: &mut Window,
        cx: &App,
    ) -> Option<Frame> {
        if !current_capture(presenter, &self.input) {
            return None;
        }
        let layout = &self.layout;
        let clip = layout.bounds.intersect(&window.content_mask().bounds);
        let rows = Rows::new(layout, clip.origin);
        let over = over_budget(
            window.is_a11y_active(),
            layout.rows.bytes,
            layout.rows.len(),
            || {
                rows.visible_in(clip).any(|i| {
                    let row = layout.rows.at(i);
                    row.visual().is_some_and(|v| {
                        v.over_slice_budget(row.line, layout.origin(i).x, clip, window)
                    })
                })
            },
        );
        let (pace, event) = editor
            .measured
            .as_ref()
            .filter(|old| old.input.binding().same_binding(self.input.binding()))
            .map_or((Pace::Live, SourceChange::Unchanged), |old| {
                (old.pace, self.input.change_from(&old.input))
            });
        self.pace = pace.next(over, event);
        let change = if self.pace != Pace::Live {
            Change::Rest
        } else if retained_rows {
            self.change(editor, presenter, &rows)
        } else {
            Change::Snap
        };
        let view = View {
            viewport: window.viewport_size(),
            bounds: layout.bounds,
            clip,
            scroll: layout.offset,
            height: layout.height,
            font: row_size(&self.input),
            scale: self.scale,
        };
        editor
            .animation
            .sample(&rows, view, self.input.selection(), change, window, cx)
    }

    fn change(&self, editor: &Editor, presenter: &Presenter, rows: &Rows<'_>) -> Change {
        let Some(old) = &editor.measured else {
            return Change::Snap;
        };
        let (before, after) = (&old.input, &self.input);
        if snap_motion(
            before,
            after,
            &old.layout,
            &self.layout,
            std::rc::Rc::ptr_eq(&old.text_system, &self.text_system),
        ) {
            return Change::Snap;
        }
        let prior = Rows::new(&old.layout, rows.origin);
        classify(presenter, before, after, &prior, rows, &editor.event)
    }
}

fn snap_motion(
    before: &super::SourceCapture,
    after: &super::SourceCapture,
    prior: &Layout,
    next: &Layout,
    same_text_system: bool,
) -> bool {
    !before.binding().same_binding(after.binding())
        || crate::editor::motion_insets_changed(prior.insets, next.insets)
        || !same_text_system
}

fn classify(
    presenter: &Presenter,
    before: &super::SourceCapture,
    after: &super::SourceCapture,
    prior: &Rows<'_>,
    rows: &Rows<'_>,
    pending: &PaintEvent,
) -> Change {
    let event = pending
        .capture
        .as_ref()
        .is_some_and(|input| presenter.source_utf16_offset(input, 0).is_ok());
    let change = after.change_from(before);
    let pointer = pending.placement == Placement::Pointer;
    if event && pending.composing {
        return Change::Compose;
    }
    if event
        && pending.placement == Placement::Keyboard
        && change != SourceChange::Text
        && !before.is_marked()
        && !after.is_marked()
        && let Some(seed) = pending.pointer
        && seed.selection.anchor == after.selection().anchor
    {
        return Change::Extend(seed);
    }
    if change == SourceChange::Unchanged {
        return if event && pointer {
            Change::Pointer
        } else {
            Change::Same
        };
    }
    if !event {
        return Change::Snap;
    }
    if before.is_marked() || after.is_marked() {
        return Change::Compose;
    }
    if change == SourceChange::Selection {
        return if pointer {
            Change::Pointer
        } else if pending.placement == Placement::Keyboard {
            Change::Navigate
        } else {
            Change::Snap
        };
    }
    let Some(delta) = presenter.source_splice(before, after) else {
        return Change::Snap;
    };
    let selection = before.selected();
    // A selected range may have been accepted and deleted between paints.
    // Only the exact deletion on the still-painted text can bridge that gap.
    if (delta.old.start > selection.end || delta.old.end < selection.start)
        && !pending.deletion.as_ref().is_some_and(|input| {
            super::same_rows(input, before, before.binding())
                && input.selected() == delta.old
                && delta.new.is_empty()
                && delta.new.start == delta.old.start
        })
    {
        return Change::Snap;
    }
    settle::edit(prior, rows, delta.old, delta.new)
}

impl Lines for Layout {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn visible(&self) -> Range<usize> {
        self.visible_rect_rows()
    }

    fn owner(&self, byte: usize) -> usize {
        self.row(byte)
    }

    fn line(&self, index: usize) -> Option<Line<'_>> {
        let row = self.rows.get(index)?;
        Some(Line {
            layout: row.line,
            source: row.source,
            // One unwrapped line is one block with a single row.
            id: RowId {
                block: row.kept.id,
                row: 0,
            },
            visual: row.visual(),
        })
    }

    fn left(&self) -> f64 {
        wide(self.bounds.left()) - wide(self.offset.x)
            + wide(self.insets.leading)
            + wide(self.insets.side)
    }

    fn top(&self, index: usize) -> f64 {
        wide(self.bounds.top()) - wide(self.offset.y)
            + wide(self.insets.start)
            + wide(self.height) * index as f64
    }

    fn input(&self, index: usize, column: usize) -> Pixels {
        let row = self.rows.at(index);
        self.rows.glyphs.x_for_index(index, row.line, column)
    }
}

#[cfg(test)]
mod tests {
    use super::super::blocks::Kept;
    use super::super::{
        Arc, Insets, LineLayout, Palette, Rc, Row as Line, RowMetrics, source_rows,
    };
    use super::*;
    use crate::caret::visual::tests::{mono, shape};
    use gpui::{Bounds, point, px, size};
    use pell_design::caret::{Shaped, selection};

    fn layout(text: &str, lines: impl IntoIterator<Item = LineLayout>) -> Layout {
        let rows = source_rows(text).zip(lines).map(|(source, line)| {
            let line = Arc::new(line);
            Kept::new(Line { source, line }, &text[source.start..source.end])
        });
        Layout {
            palette: Palette::for_scheme(crate::ColorScheme::Light),
            rows: Rc::new(RowMetrics::from_kept(rows)),
            bounds: Bounds::new(point(px(13.), px(4.)), size(px(640.), px(480.))),
            insets: Insets::default(),
            offset: Point::default(),
            height: px(24.),
            maximum: Point::default(),
            paint_clearance: px(0.),
            hint: None,
        }
    }

    fn plain(text: &str) -> Layout {
        let lines: Vec<_> = source_rows(text)
            .map(|row| mono(row.end - row.start))
            .collect();
        layout(text, lines)
    }

    fn rows(layout: &Layout) -> Rows<'_> {
        Rows::new(layout, layout.bounds.origin)
    }

    #[test]
    fn measured_clearance_keeps_selection_but_preserves_reset_guards() {
        let mut note = Note::new(LINE, 3, false);
        note.layout.insets.below = px(64.);
        note.accept(Input::DragTo(10));
        let before = &note.painted;
        let after = note.capture();
        let other = Note::new(LINE, 3, false).capture();
        let mut selected = plain(LINE);
        selected.insets = Insets {
            below: px(79.),
            ..note.layout.insets
        };
        assert!(!snap_motion(before, &after, &note.layout, &selected, true));
        assert!(!snap_motion(&after, before, &selected, &note.layout, true));
        assert!(snap_motion(before, &after, &note.layout, &selected, false));
        assert!(snap_motion(before, &other, &note.layout, &selected, true));
        selected.insets.start += px(1.);
        assert!(snap_motion(before, &after, &note.layout, &selected, true));
    }

    #[test]
    fn bottom_clearance_reveal_scroll_places_selection_immediately() {
        let mut note = Note::new(&[LINE; 6].join("\n"), 2 * STRIDE + 15, false);
        // The fourth row exactly clears 64 px at the original offset.
        note.layout.bounds.size.height = px(160.);
        note.layout.insets.below = px(64.);
        note.layout.insets.end = px(132.);
        note.layout.maximum = super::super::scroll_limit(
            note.layout.content_bounds(),
            note.layout.insets,
            note.layout.rows.width,
            note.layout.count(),
            note.layout.height,
        );
        note.start();
        note.accept_at(250, down());
        let after = note.capture();
        let head = after.selection().head.byte;
        assert_eq!(head, 3 * STRIDE + 15);
        let old = &note.layout;
        let mut next = Layout {
            rows: old.rows.clone(),
            bounds: old.bounds,
            maximum: old.maximum,
            insets: Insets {
                below: px(79.),
                ..old.insets
            },
            ..plain("")
        };
        let reveal = |layout: &Layout| {
            super::super::scroll_position(
                layout.offset,
                layout.maximum,
                layout.content_bounds(),
                layout.insets,
                Some(layout.reveal_position(head)),
                layout.height,
            )
        };
        assert_eq!(reveal(old), Point::default());
        next.offset = reveal(&next);
        assert_eq!(next.offset, point(px(0.), px(15.)));
        assert!(!crate::editor::cancel_motion(true, old.insets, next.insets));
        assert!(!snap_motion(&note.painted, &after, old, &next, true));
        let shape = rows(&next);
        let change = classify(
            &note.presenter,
            &note.painted,
            &after,
            &rows(old),
            &shape,
            &note.pending,
        );
        assert!(matches!(change, Change::Navigate));
        let frame = note.clock.draw(
            &shape,
            View {
                viewport: next.bounds.size,
                bounds: next.bounds,
                clip: next.bounds,
                height: next.height,
                font: row_size(&after),
                scale: 2.,
                scroll: next.offset,
            },
            after.selection(),
            change,
            note.preferences,
            250,
        );
        let goal = selection(
            &shape,
            next.count(),
            next.visible(),
            0. ..640.,
            after.selected(),
        );
        assert!(!goal.is_empty());
        assert_eq!(frame.drawn.selection, goal);
        assert!(frame.shifts().is_none() && frame.drawn.ghost.is_none());
    }

    #[test]
    fn only_emitted_readback_or_a_dense_visible_slice_exceeds_budget() {
        for (bytes, count, heavy) in [
            (65_535, 1023, false),
            (65_536, 1024, false),
            (65_537, 1, true),
            (1024, 1025, true),
            (65_537, 1025, true),
        ] {
            assert_eq!(over_budget(true, bytes, count, || false), heavy);
            assert!(!over_budget(false, bytes, count, || false));
            for active in [true, false] {
                assert!(over_budget(active, bytes, count, || true));
            }
        }
        let doc = plain(&"\r\n".repeat(1024));
        assert_eq!((doc.rows.bytes, doc.rows.len()), (2048, 1025));
        assert!(over_budget(
            true,
            doc.rows.bytes,
            doc.rows.len(),
            || panic!("already over")
        ));
    }

    #[test]
    fn crossings_rebase_once_then_ignore_view_only_draws() {
        use SourceChange::{Selection, Text, Unchanged};
        for event in [Text, Selection] {
            let mut pace = Pace::Live;
            for _ in 0..3 {
                pace = pace.next(true, Unchanged);
                assert_eq!(pace, Pace::Over);
                pace = pace.next(true, event);
                assert_eq!(pace, Pace::Over);
                pace = pace.next(false, event);
                assert_eq!(pace, Pace::Waiting);
                for _ in 0..3 {
                    pace = pace.next(false, Unchanged);
                    assert_eq!(pace, Pace::Waiting);
                }
            }
            assert_eq!(pace.next(false, event), Pace::Live);
        }
    }

    #[test]
    fn retired_and_zoomed_captures_cannot_drive_motion() {
        let mut presenter = Presenter::untitled();
        let initial = presenter.source_capture().expect("initial");
        assert!(current_capture(&presenter, &initial));
        presenter.replace_source(&initial, "new").expect("edit");
        assert!(!current_capture(&presenter, &initial));
        let next = presenter.source_capture().expect("edited");
        assert!(current_capture(&presenter, &next));
        presenter
            .zoom_source(&next, next.viewport().zoom.larger())
            .expect("zoom");
        assert!(!current_capture(&presenter, &next));
        let fresh = presenter.source_capture().expect("zoomed");
        assert!(current_capture(&presenter, &fresh));
    }

    #[test]
    fn reflow_uses_graphemes_and_rejects_rtl_or_partial_clusters() {
        let old = plain("a");
        let combined = layout(
            "ae\u{301}z",
            [shape(5, 24., &[&[(0, 0.), (1, 8.), (1, 9.), (4, 16.)]])],
        );
        let change = |bytes| settle::edit(&rows(&old), &rows(&combined), 1..1, bytes);
        let Change::Edit(edit, _) = change(1..5) else {
            panic!("edit")
        };
        assert_eq!(edit.inserted, 2);
        let flow = edit.reflow.expect("two whole graphemes");
        assert_eq!((flow.before, flow.after), ([8., 0.], [24., 0.]));
        let Change::Edit(edit, _) = change(1..2) else {
            panic!("edit")
        };
        assert!(edit.reflow.is_none());
        let rtl = layout("א", [shape(2, 8., &[&[(0, 0.)]])]);
        let Change::Edit(edit, _) = settle::edit(&rows(&old), &rows(&rtl), 0..1, 0..2) else {
            panic!("edit")
        };
        assert!(edit.reflow.is_none());
    }

    #[test]
    fn large_removal_requires_visible_safe_cut_rows_and_bounded_output() {
        let short = plain("az");
        let text = "a\nb\nc\nd\ne\nf\ngz";
        let mut long = plain(text);
        let flow = |old: &Layout, new: &Layout, removed, inserted| {
            let Change::Edit(edit, _) = settle::edit(&rows(old), &rows(new), removed, inserted)
            else {
                panic!("expected an edit")
            };
            edit.reflow
        };
        let range = 1..text.len() - 1;
        assert!(flow(&long, &short, range.clone(), 1..1).is_some());
        assert!(flow(&short, &long, 1..1, range.clone()).is_none());
        long.bounds.size.height = px(120.);
        assert!(flow(&long, &short, range, 1..1).is_none());
        for text in ["א\nb\nc\nd\ne\nf\ngz", "a\nb\nc\nd\ne\nf\nאz"] {
            let old = layout(text, source_rows(text).map(|row| mono(row.end - row.start)));
            let cut = text.find('\n').expect("first break");
            assert!(flow(&old, &short, cut..text.len() - 1, 1..1).is_none());
        }
    }

    #[test]
    fn breaks_and_empty_rows_follow_source_bytes() {
        let layout = plain("ab\r\n\r\ncd\n");
        let rows = rows(&layout);
        let read = |bytes: Range<usize>| {
            [0, 1, 2, 3].map(|i| {
                let spans = rows.spans(i, bytes.clone(), 0. ..100.);
                (spans.line_start, spans.intervals.len(), spans.line_break)
            })
        };
        let none = (None, 0, None);
        let empty = (Some(0.), 0, Some(0.));
        let full = (Some(0.), 1, Some(16.));
        // The row after the final newline has no selected bytes.
        assert_eq!(read(0..9), [full, empty, full, none]);
        assert_eq!(read(4..6), [none, empty, none, none]);
        assert_eq!(read(2..4), [(None, 0, Some(16.)), none, none, none]);
        assert_eq!(read(2..3), read(2..4));
        assert_eq!(read(3..4), read(2..4));
        assert_eq!(read(1..2), [(None, 1, None), none, none, none]);
        assert_eq!(read(4..4), [none; 4]);
    }

    #[test]
    fn caret_stays_centered_on_the_place_input_uses() {
        let mut layout = plain("ab\r\n\r\ncd\n");
        layout.offset = point(px(3.5), px(7.25));
        let rows = rows(&layout);
        for byte in 0..=9 {
            let index = layout.row(byte);
            let stop = rows.input(index, byte);
            let caret = rows.row(index).caret(stop);
            let input = layout.caret(byte) - layout.bounds.origin;
            assert_eq!(px(caret.left + 1.), input.left());
            assert_eq!(px(caret.top + caret.height / 2.), input.center().y);
            assert_eq!((caret.width, caret.height), (2., 17.5));
            assert_eq!(rows.stop(index, stop.position), Some(stop));
            assert_eq!(rows.stop((index + 1) % 4, stop.position), None);
        }
        assert_eq!(rows.nearest(2, 5.).map(|stop| stop.position.byte), Some(7));

        // Reversed text has truer stops, but the caret must not leave input.
        let line = shape(4, 16., &[&[(2, 0.), (0, 8.)]]);
        let reversed = self::layout("\u{5d0}\u{5d1}", [line]);
        let rows = self::rows(&reversed);
        for byte in [0, 2, 4] {
            let input = reversed.caret(byte) - reversed.bounds.origin;
            assert_eq!(px(rows.input(0, byte).x), input.left());
        }
    }

    #[test]
    fn distant_places_keep_their_fraction_and_shared_edges() {
        let line = shape(2, 8_000_020., &[&[(0, 0.), (1, 8_000_010.)]]);
        let mut layout = layout("ab", [line]);
        layout.insets.side = px(0.25);
        layout.offset = point(px(8_000_000.5), px(12_000_000.));
        assert_eq!(rows(&layout).input(0, 1).x, 9.75);
        let rows = rows(&layout);
        assert_eq!((rows.top(500_000), rows.top(500_001)), (0., 24.));
        layout.height = px(26.4);
        let rows = Rows::new(&layout, layout.bounds.origin);
        let step = rows.top(454_546) - rows.top(454_545);
        assert!((step - 26.4).abs() < 0.001);
    }

    #[test]
    fn panes_and_equal_lines_keep_their_own_index_and_identity() {
        let text = [&*"x".repeat(2000), &*"x".repeat(2000), "y"].join("\n");
        let panes = [plain(&text), plain(&text)];
        let held = || {
            panes
                .each_ref()
                .map(|pane| [0, 1].map(|row| Rc::as_ptr(pane.rows.at(row).visual().expect("long"))))
        };
        let before = held();
        for _ in 0..3 {
            for (pane, bytes) in panes.iter().zip([10..3000, 1500..2500]) {
                assert_eq!(selection(&rows(pane), 3, 0..3, 0. ..600., bytes).len(), 1);
            }
        }
        assert_eq!(held(), before);
        let mut ids: Vec<_> = panes
            .iter()
            .flat_map(|pane| (0..3).map(|row| rows(pane).row(row).id.block))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 6);
    }

    use crate::caret::animation::TestClock;
    use crate::editor::{at, dispatch_key_command, drag::Drag};
    use pell_design::caret::motion::{Preferences, Shift};
    use pell_views::presentation::{Direction, Selection, SourceCapture, SourceCommand};

    // No GPUI event loop here. Drive the same presenter and measured rows
    // with fixed advances. Model the event boundary from accepted captures,
    // never from the requested command's expected edit range.
    struct Note {
        presenter: Presenter,
        layout: Layout,
        clock: TestClock,
        preferences: Preferences,
        drag: Option<Drag>,
        painted: SourceCapture,
        pending: PaintEvent,
    }

    enum Input {
        Key(SourceCommand),
        Vertical { up: bool, extend: bool },
        Press(usize),
        ShiftPress(usize),
        DragTo(usize),
        Release(usize),
        ReleaseAt(usize),
    }

    impl Note {
        fn new(text: &str, start: usize, reduced_motion: bool) -> Self {
            let mut presenter = Presenter::untitled();
            let empty = presenter.source_capture().expect("active note");
            presenter.replace_source(&empty, text).expect("seed note");
            let seeded = presenter.source_capture().expect("seeded");
            presenter
                .select_source(
                    &seeded,
                    Selection {
                        anchor: at(start),
                        head: at(start),
                    },
                )
                .expect("place caret");
            let mut layout = plain(text);
            layout.insets.side = px(16.);
            Self {
                painted: presenter.source_capture().expect("prior paint"),
                pending: PaintEvent::default(),
                presenter,
                layout,
                clock: TestClock::default(),
                preferences: Preferences {
                    reduced_motion,
                    ..Default::default()
                },
                drag: None,
            }
        }

        fn capture(&self) -> SourceCapture {
            self.presenter.source_capture().expect("live source")
        }

        fn sample(&mut self, ms: u64, change: Change) -> Frame {
            let input = self.capture();
            assert!(current_capture(&self.presenter, &input));
            let layout = &self.layout;
            let head = input.selection().head.byte;
            let view = View {
                viewport: layout.bounds.size,
                bounds: layout.bounds,
                clip: layout.bounds,
                height: layout.height,
                font: row_size(&input),
                scale: 2.,
                scroll: super::super::scroll_position(
                    layout.offset,
                    layout.maximum,
                    layout.content_bounds(),
                    layout.insets,
                    Some(layout.reveal_position(head)),
                    layout.height,
                ),
            };
            assert_eq!(view.scroll, Point::default(), "fixture must not scroll");
            let frame = self.clock.draw(
                &rows(layout),
                view,
                input.selection(),
                change,
                self.preferences,
                ms,
            );
            assert_eq!(self.capture().selection(), input.selection());
            frame
        }

        fn start(&mut self) {
            let initial = self.sample(0, Change::Same);
            let stop = initial.goal.expect("visible prior head");
            assert_eq!(initial.drawn.caret.expect("collapsed").caret, stop);
        }

        fn event(&mut self, ms: u64, input: Input) -> Frame {
            self.accept_at(ms, input);
            self.paint_event(ms)
        }

        fn accept(&mut self, input: Input) {
            self.accept_at(250, input);
        }

        fn accept_at(&mut self, ms: u64, input: Input) {
            let before = self.capture();
            let selection = before.selection();
            let delete = matches!(input, Input::Key(SourceCommand::Delete(_)));
            let release = matches!(input, Input::Release(_));
            let press = matches!(input, Input::Press(_) | Input::ShiftPress(_));
            let shift = matches!(
                input,
                Input::ShiftPress(_) | Input::Vertical { extend: true, .. }
            );
            let vertical = matches!(input, Input::Vertical { .. });
            let previous = self.pending.live_pointer(&self.presenter);
            let p = &mut self.presenter;
            match input {
                Input::Key(command) => {
                    self.drag = None;
                    dispatch_key_command(p, &before, command);
                }
                Input::Vertical { up, extend } => {
                    self.drag = None;
                    let (byte, _, _) = self.layout.vertical(selection.head.byte, up, false, None);
                    crate::editor::place_selection(p, &before, byte, extend);
                }
                Input::Press(byte) | Input::ShiftPress(byte) => {
                    let pos = self.layout.caret(byte).origin + point(px(0.), px(12.));
                    let hit = self.layout.hit(pos).expect("press");
                    assert_eq!(hit, byte);
                    crate::editor::place_selection(p, &before, hit, shift);
                }
                Input::ReleaseAt(byte) => {
                    self.accept_at(ms, Input::DragTo(byte));
                    self.accept_at(ms, Input::Release(byte));
                    return;
                }
                Input::DragTo(byte) | Input::Release(byte) => {
                    if self.drag.is_none() {
                        self.drag = Drag::new(before.clone());
                    }
                    let pointer = self.layout.caret(byte).origin + point(px(0.), px(12.));
                    let head = at(self.layout.drag_hit(pointer));
                    assert_eq!(head.byte, byte);
                    p.select_source(
                        &before,
                        Selection {
                            anchor: selection.anchor,
                            head,
                        },
                    )
                    .expect("drag");
                }
            }
            let after = p.source_capture().expect("event capture");
            if release {
                assert_eq!(after.change_from(&before), SourceChange::Unchanged);
                assert_eq!(after.selection(), before.selection());
            } else {
                assert_ne!(after.change_from(&before), SourceChange::Unchanged);
            }
            if press {
                self.pending.observe(&before, &after);
                self.drag = self.pending.press(Some(after.clone()));
                assert!(self.drag.is_some());
            } else if let Some(drag) = &mut self.drag {
                drag.accepted(after.clone(), &mut self.pending);
                if release {
                    self.drag = None;
                }
            } else {
                self.pending.observe(&before, &after);
                if vertical {
                    self.pending.vertical(&before, shift, previous);
                } else {
                    self.pending.keyboard(&before, delete);
                }
            }
            if self.pending.placement == Placement::Pointer {
                self.pending.remember(
                    &self.painted,
                    &self.layout,
                    previous,
                    std::time::Duration::from_millis(ms),
                    press && !shift,
                );
            }
            assert!(current_capture(p, &after));
            assert!(
                p.source_utf16_offset(&before, 0).is_err(),
                "previous event retired"
            );
        }

        fn paint_event(&mut self, ms: u64) -> Frame {
            let after = self.capture();
            let before = std::mem::replace(&mut self.painted, after.clone());
            let observed = after.change_from(&before);
            let p = &self.presenter;
            let retained = if super::super::same_rows(&after, &before, before.binding()) {
                self.layout.rows.clone()
            } else {
                self.layout
                    .rows
                    .splice(p, &before, &after, |text| Arc::new(mono(text.len())))
                    .expect("lost retained rows: live paint would snap")
            };
            let next = Layout {
                rows: retained,
                insets: self.layout.insets,
                ..plain("")
            };
            let old = std::mem::replace(&mut self.layout, next);
            let head = after.selection().head.byte;
            let index = self.layout.row(head);
            let origin = self.layout.origin(index);
            let caret = self.layout.caret(head);
            assert_eq!(caret.origin, self.layout.reveal_position(head));
            assert_eq!(
                self.layout.hit(point(caret.left(), origin.y + px(12.))),
                Some(head)
            );
            eprintln!(
                "t={ms} capture={observed:?} held_drag={} retained={} before={:?} after={:?}",
                self.drag.is_some(),
                Rc::ptr_eq(&old.rows, &self.layout.rows),
                before.selection(),
                after.selection()
            );
            if observed == SourceChange::Selection {
                assert!(Rc::ptr_eq(&old.rows, &self.layout.rows));
            } else if observed == SourceChange::Text {
                let delta = p.source_splice(&before, &after).expect("one source splice");
                let selected = self.pending.deletion.as_ref().unwrap_or(&before).selected();
                assert!(
                    delta.old.start <= selected.end && delta.old.end >= selected.start,
                    "splice {:?} misses prior selection {selected:?}",
                    delta.old
                );
                eprintln!(
                    "t={ms} selected {:?} splice {:?} -> {:?} head {head}",
                    before.selected(),
                    delta.old,
                    delta.new
                );
            }
            let change = classify(
                p,
                &before,
                &after,
                &rows(&old),
                &rows(&self.layout),
                &self.pending,
            );
            self.pending.retire();
            self.sample(ms, change)
        }

        fn pending_change(&self) -> Change {
            let current = self.capture();
            let mut next = plain(&self.presenter.source_input().expect("projection").text);
            next.insets = self.layout.insets;
            classify(
                &self.presenter,
                &self.painted,
                &current,
                &rows(&self.layout),
                &rows(&next),
                &self.pending,
            )
        }

        fn widths(&self, frame: &Frame) -> Vec<f32> {
            TestClock::widths(
                &rows(&self.layout),
                self.layout.bounds,
                &frame.drawn.selection,
            )
        }

        // Short measured lines only. A shift counts only where a real final
        // glyph exists and the row passes the live text paint guards.
        fn shift(&self, frame: &Frame, row: usize, column: usize) -> Option<Shift> {
            let shifts = frame.shifts()?;
            let line = self.layout.line(row)?;
            assert!(line.layout.len < LONG);
            if !self.layout.paint_rows(px(0.)).contains(&row)
                || !shifts.affects(row)
                || !line.safe()
            {
                return None;
            }
            line.layout
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter())
                .find(|glyph| glyph.index == column)?;
            shifts.at(row, line.source.start + column)
        }
    }

    const LINE: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
    fn vertical_note(start: usize, reduced: bool) -> Note {
        let mut note = Note::new(&[LINE; 6].join("\n"), start, reduced);
        note.start();
        note
    }

    #[test]
    fn held_drag_cannot_authorize_a_superseded_target() {
        let mut note = vertical_note(3, false);
        note.accept(Input::DragTo(10));
        assert!(matches!(note.pending_change(), Change::Pointer));
        let input = note.capture();
        note.presenter
            .select_source(&input, input.selection())
            .expect("replace target");
        assert!(!current_capture(&note.presenter, &input));
        assert!(matches!(note.pending_change(), Change::Snap));
    }

    #[test]
    fn retirement_discards_unpainted_pointer() {
        let mut note = vertical_note(3, false);
        note.accept(Input::ReleaseAt(10));
        assert!(matches!(note.pending_change(), Change::Pointer));
        note.pending.retire();
        assert!(matches!(note.pending_change(), Change::Snap));
    }

    #[test]
    fn keyboard_supersedes_released_pointer() {
        let mut note = vertical_note(3, false);
        note.accept(Input::ReleaseAt(10));
        note.accept(Input::Key(SourceCommand::Move(Direction::Next, true)));
        assert_eq!(note.capture().selected(), 3..11);
        assert!(matches!(note.pending_change(), Change::Navigate));
    }

    #[test]
    fn unpainted_mark_and_commit_stay_composition() {
        let mut note = vertical_note(3, false);
        let input = note.capture();
        note.presenter
            .mark_source(&input, None, "xy", None)
            .expect("preedit");
        let marked = note.capture();
        note.pending.observe(&input, &marked);
        assert!(matches!(note.pending_change(), Change::Compose));
        note.presenter
            .insert_source(&marked, None, "xy")
            .expect("commit");
        let after = note.capture();
        note.pending.observe(&marked, &after);
        assert!(!after.is_marked());
        assert!(matches!(note.pending_change(), Change::Compose));
    }

    #[test]
    fn accepted_splice_away_from_prior_selection_snaps() {
        let mut note = vertical_note(3, false);
        let before = note.capture();
        note.presenter
            .insert_source(&before, Some(12..15), "xy")
            .expect("remote range");
        let after = note.capture();
        note.pending.observe(&before, &after);
        assert_eq!(
            note.presenter
                .source_splice(&before, &after)
                .expect("single splice")
                .old,
            12..15
        );
        assert!(matches!(note.pending_change(), Change::Snap));
    }

    fn observe_growth(note: &mut Note, input: Input, ms: u64, expected_head: usize, moving: bool) {
        let before = note.capture().selection();
        let prior = rows(&note.layout);
        let index = note.layout.row(before.head.byte);
        let prior_row = prior.row(index);
        let x = prior.input(index, before.head.byte).x;
        eprintln!("prior {:?} top={} x={x}", prior_row.id, prior_row.top);
        let initial = note.event(ms, input);
        let current = note.capture();
        assert_eq!(current.selection().head.byte, expected_head);
        assert_eq!(current.selection().anchor, before.anchor);
        assert!(initial.drawn.caret.is_none());
        let next = note.sample(ms + 16, Change::Same);
        note.sample(ms + 80, Change::Same);
        let end = note.sample(ms + 144, Change::Same);
        let shape = rows(&note.layout);
        let goal = selection(
            &shape,
            note.layout.count(),
            note.layout.visible(),
            0. ..640.,
            current.selected(),
        );
        assert_eq!(end.drawn.selection, goal);
        let (a, b, c) = (note.widths(&initial), note.widths(&next), note.widths(&end));
        eprintln!(
            "outlines {:?} -> {:?} -> {:?}",
            initial.drawn.selection, next.drawn.selection, goal
        );
        for i in note.layout.visible() {
            eprintln!(
                "row {i} {:?} widths {} {} {}",
                shape.row(i).id,
                a[i],
                b[i],
                c[i]
            );
            if c[i] > 0. && moving {
                assert!(
                    (a[i] / c[i] - 0.551).abs() < 0.002,
                    "row {i}: {a:?} / {c:?}"
                );
                assert!(
                    (b[i] / c[i] - 0.845).abs() < 0.002,
                    "row {i}: {b:?} / {c:?}"
                );
            } else {
                assert_eq!((a[i], b[i]), (c[i], c[i]));
            }
        }
        assert!(c.iter().any(|width| *width > 0.));
    }

    fn vertical(first: usize, column: usize, up: bool) {
        let stride = LINE.len() + 1;
        let start = (first + usize::from(up)) * stride + column;
        let end = (first + usize::from(!up)) * stride + column;
        let mut note = vertical_note(start, false);
        observe_growth(
            &mut note,
            Input::Vertical { up, extend: true },
            250,
            end,
            true,
        );
    }

    #[test]
    fn shift_down_from_document_first_row() {
        vertical(0, 15, false);
    }
    #[test]
    fn shift_up_onto_document_first_row() {
        vertical(0, 15, true);
    }
    #[test]
    fn shift_down_from_interior_row() {
        vertical(2, 15, false);
    }
    #[test]
    fn shift_up_onto_interior_row() {
        vertical(2, 15, true);
    }
    #[test]
    fn shift_down_from_line_start() {
        vertical(0, 0, false);
    }
    #[test]
    fn shift_up_from_line_start() {
        vertical(2, 0, true);
    }

    fn after_down() -> Note {
        let mut note = vertical_note(15, false);
        note.event(
            200,
            Input::Vertical {
                up: false,
                extend: false,
            },
        );
        note.sample(264, Change::Same);
        note.sample(328, Change::Same);
        // Finish trailing-end travel before measuring the first growth step.
        let prior = note.sample(348, Change::Same);
        assert_eq!(
            prior.drawn.caret.expect("prior caret").caret,
            prior.goal.expect("prior goal")
        );
        note
    }

    fn paced_extension(delay: u64, pointer: bool, moving: bool) {
        let mut note = after_down();
        let end = 2 * (LINE.len() + 1) + 15;
        let input = if pointer {
            Input::DragTo(end)
        } else {
            Input::Vertical {
                up: false,
                extend: true,
            }
        };
        observe_growth(&mut note, input, 200 + delay, end, moving);
    }

    #[test]
    fn shift_down_at_149_ms_is_rapid() {
        paced_extension(149, false, false);
    }
    #[test]
    fn shift_down_at_150_ms_grows() {
        paced_extension(150, false, true);
    }
    #[test]
    fn drag_at_149_ms_still_grows() {
        paced_extension(149, true, true);
    }
    #[test]
    fn released_drag_at_149_ms_keeps_the_final_pointer_target() {
        let mut note = after_down();
        let end = 2 * (LINE.len() + 1) + 15;
        observe_growth(&mut note, Input::ReleaseAt(end), 349, end, true);
        assert!(note.drag.is_none());
    }

    #[test]
    fn shift_up_to_first_row_after_prior_down_grows() {
        let mut note = after_down();
        observe_growth(
            &mut note,
            Input::Vertical {
                up: true,
                extend: true,
            },
            400,
            15,
            true,
        );
    }

    #[test]
    fn reduced_vertical_selection_is_immediate() {
        let mut note = vertical_note(15, true);
        observe_growth(
            &mut note,
            Input::Vertical {
                up: false,
                extend: true,
            },
            250,
            LINE.len() + 16,
            false,
        );
    }

    fn extension_frames() -> [Frame; 5] {
        let stride = LINE.len() + 1;
        let mut note = vertical_note(15, false);
        let down = || Input::Vertical {
            up: false,
            extend: true,
        };
        observe_growth(&mut note, down(), 250, stride + 15, true);
        let prior = note.sample(450, Change::Same);
        let first = note.event(500, down());
        assert_eq!(note.capture().selected(), 15..2 * stride + 15);
        let middle = note.sample(516, Change::Same);
        let late = note.sample(580, Change::Same);
        let last = note.sample(644, Change::Same);
        let shape = rows(&note.layout);
        assert_eq!(
            last.drawn.selection,
            selection(
                &shape,
                note.layout.count(),
                note.layout.visible(),
                0. ..640.,
                note.capture().selected()
            )
        );
        [prior, first, middle, late, last]
    }

    // Read the straight sides at mid-row, without undoing rounded corners
    // whose tangent changes when adjacent rows first overlap.
    fn crossings(frame: &Frame, y: f32) -> Vec<f32> {
        let mut xs = Vec::new();
        for turns in &frame.drawn.selection {
            for (i, arc) in turns.iter().enumerate() {
                let [x, a] = arc.end;
                let [u, b] = turns[(i + 1) % turns.len()].start;
                if x == u && a.min(b) <= y && y < a.max(b) {
                    xs.push(x);
                }
            }
        }
        xs.sort_by(f32::total_cmp);
        xs
    }

    const STRIDE: usize = LINE.len() + 1;

    fn extend_after_click(note: &mut Note, ms: u64, first: usize, up: bool, grows: bool) -> Frame {
        let start = (first + usize::from(up)) * STRIDE + 15;
        let end = (first + usize::from(!up)) * STRIDE + 15;
        assert_eq!(note.capture().selected(), start..start);
        let initial = note.event(ms, Input::Vertical { up, extend: true });
        let input = note.capture();
        assert_eq!(
            input.selection(),
            Selection {
                anchor: at(start),
                head: at(end)
            }
        );
        let mid = note.sample(ms + 8, Change::Same);
        note.sample(ms + 72, Change::Same);
        let done = note.sample(ms + 136, Change::Same);
        let goal = selection(
            &rows(&note.layout),
            note.layout.count(),
            note.layout.visible(),
            0. ..640.,
            input.selected(),
        );
        assert_eq!(done.drawn.selection, goal);
        for (index, left, right) in [(first, 136., 312.), (first + 1, 13., 136.)] {
            let y = index as f32 * 24. + 12.;
            let a = crossings(&initial, y);
            let b = crossings(&mid, y);
            assert_eq!(crossings(&done, y), [left, right]);
            assert_eq!((a.len(), b.len()), (2, 2));
            if !grows {
                assert_eq!(a, [left, right]);
                assert_eq!(b, [left, right]);
            } else if up {
                assert_eq!([a[1], b[1]], [right, right]);
                assert!(left < b[0] && b[0] < a[0] && a[0] < right);
            } else {
                assert_eq!([a[0], b[0]], [left, left]);
                assert!(left < a[1] && a[1] < b[1] && b[1] < right);
            }
        }
        initial
    }

    fn compare_click(prior: usize, first: usize, up: bool) {
        let click = (first + usize::from(up)) * STRIDE + 15;
        let mut delayed = vertical_note(prior, false);
        delayed.accept_at(210, Input::Press(click));
        let mut painted = vertical_note(prior, false);
        painted.event(210, Input::Press(click));
        for ms in [274, 338, 402, 466] {
            painted.sample(ms, Change::Same);
        }
        let a = extend_after_click(&mut delayed, 500, first, up, true);
        let b = extend_after_click(&mut painted, 500, first, up, true);
        assert_eq!(a.drawn.selection, b.drawn.selection);
    }

    #[test]
    fn click_before_shift_down_replaces_first_row_column() {
        compare_click(25, 0, false);
    }
    #[test]
    fn click_before_shift_up_replaces_interior_column() {
        compare_click(3 * STRIDE + 25, 2, true);
    }
    #[test]
    fn click_above_painted_head_then_shift_down() {
        compare_click(4 * STRIDE + 25, 1, false);
    }
    #[test]
    fn click_below_painted_head_then_shift_up() {
        compare_click(25, 2, true);
    }
    #[test]
    fn click_then_shift_up_returns_to_painted_first_row() {
        compare_click(15, 0, true);
    }
    #[test]
    fn click_then_shift_down_returns_to_painted_row() {
        compare_click(2 * STRIDE + 15, 1, false);
    }

    fn paced_click(row: usize, ms: u64, grows: bool) {
        let mut note = vertical_note(25, false);
        note.event(
            200,
            Input::Vertical {
                up: false,
                extend: false,
            },
        );
        note.accept_at(210, Input::Press(row * STRIDE + 15));
        extend_after_click(&mut note, ms, row, false, grows);
    }

    #[test]
    fn same_row_click_preserves_keyboard_pace() {
        paced_click(1, 349, false);
        paced_click(1, 350, true);
    }
    #[test]
    fn crossing_click_replaces_keyboard_pace() {
        for ms in [349, 350, 359] {
            paced_click(2, ms, false);
        }
        paced_click(2, 360, true);
    }
    #[test]
    fn crossing_click_then_shift_back_to_painted_row_uses_click_time() {
        for ms in [349, 350, 359, 360] {
            let mut note = vertical_note(15, false);
            note.event(
                200,
                Input::Vertical {
                    up: false,
                    extend: false,
                },
            );
            note.accept_at(210, Input::Press(2 * STRIDE + 15));
            extend_after_click(&mut note, ms, 1, true, ms == 360);
        }
    }

    #[test]
    fn scrolled_click_extension_places_and_keeps_keyboard_pace() {
        let mut note = vertical_note(25, false);
        let layout = &note.layout;
        let view = View {
            viewport: layout.bounds.size,
            bounds: layout.bounds,
            clip: layout.bounds,
            height: layout.height,
            font: row_size(&note.painted),
            scale: 2.,
            scroll: point(px(0.), px(4.)),
        };
        note.clock.draw(
            &rows(layout),
            view,
            note.painted.selection(),
            Change::Same,
            note.preferences,
            100,
        );
        note.accept_at(210, Input::Press(15));
        extend_after_click(&mut note, 500, 0, false, false);
        let next = note.event(
            640,
            Input::Vertical {
                up: false,
                extend: true,
            },
        );
        assert_eq!(crossings(&next, 60.), [13., 136.]);
    }

    #[test]
    fn retired_click_cannot_seed_a_fresh_vertical_move() {
        let mut note = vertical_note(25, false);
        note.accept_at(210, Input::Press(15));
        let old = note.capture();
        note.presenter
            .select_source(&old, old.selection())
            .expect("replace click target");
        assert!(note.pending.live_pointer(&note.presenter).is_none());
        note.accept_at(
            500,
            Input::Vertical {
                up: false,
                extend: true,
            },
        );
        assert!(matches!(note.pending_change(), Change::Navigate));
    }

    #[test]
    fn multiple_clicks_retain_last_crossing_on_return() {
        for ms in [369, 370] {
            let mut note = vertical_note(25, false);
            note.accept_at(210, Input::Press(STRIDE + 15));
            note.accept_at(220, Input::Press(10));
            note.accept_at(240, Input::Press(15));
            extend_after_click(&mut note, ms, 0, false, ms == 370);
        }
    }

    #[test]
    fn click_clears_previous_range_and_ages_its_fade() {
        for ms in [269, 270] {
            let mut note = vertical_note(25, false);
            note.event(20, Input::DragTo(30));
            note.sample(90, Change::Same);
            note.sample(160, Change::Same);
            note.accept_at(200, Input::Press(15));
            let initial = extend_after_click(&mut note, ms, 0, false, true);
            assert_eq!(initial.drawn.ghost.is_some(), ms == 269);
        }
    }

    #[test]
    fn shift_click_before_vertical_keeps_original_anchor() {
        let mut note = vertical_note(5, false);
        note.accept_at(210, Input::ShiftPress(15));
        let initial = note.event(
            500,
            Input::Vertical {
                up: false,
                extend: true,
            },
        );
        assert_eq!(note.capture().selected(), 5..STRIDE + 15);
        let first = crossings(&initial, 12.);
        assert_eq!(first[0], 56.);
        assert!(first[1] < 312.);
    }

    fn down() -> Input {
        Input::Vertical {
            up: false,
            extend: true,
        }
    }

    fn extend_from_press(mut note: Note, pointer: Input, ms: u64, repeat: bool) -> Frame {
        note.accept_at(200, Input::Press(5));
        note.accept_at(230, pointer);
        assert_eq!(note.capture().selected(), 5..15);
        if repeat {
            note.accept_at(ms - 10, down());
            assert_eq!(note.capture().selected(), 5..STRIDE + 15);
        }
        let first = note.event(ms, down());
        let last = if repeat { 2 } else { 1 };
        let selected = 5..last * STRIDE + 15;
        assert_eq!(note.capture().selected(), selected);
        assert!(note.pending.pointer.is_none());
        let next = note.sample(ms + 8, Change::Same);
        note.sample(ms + 72, Change::Same);
        let done = note.sample(ms + 136, Change::Same);
        for row in 0..=last {
            let y = row as f32 * 24. + 12.;
            let left = if row == 0 { 56. } else { 13. };
            let right = if row == last { 136. } else { 312. };
            let a = crossings(&first, y);
            let b = crossings(&next, y);
            assert_eq!((a.len(), b.len()), (2, 2));
            assert_eq!([a[0], b[0]], [left, left]);
            assert!(left < a[1] && a[1] < b[1] && b[1] < right);
            assert_eq!(crossings(&done, y), [left, right]);
        }
        assert_eq!(
            done.drawn.selection,
            selection(
                &rows(&note.layout),
                note.layout.count(),
                note.layout.visible(),
                0. ..640.,
                selected
            )
        );
        first
    }

    #[test]
    fn plain_press_drag_release_then_shift_down_starts_at_press() {
        extend_from_press(vertical_note(25, false), Input::ReleaseAt(15), 300, false);
    }

    #[test]
    fn plain_press_shift_click_then_shift_down_starts_at_press() {
        extend_from_press(vertical_note(25, false), Input::ShiftPress(15), 300, false);
    }

    #[test]
    fn repeated_shift_down_keeps_unpainted_drag_anchor() {
        extend_from_press(vertical_note(25, false), Input::ReleaseAt(15), 300, true);
    }

    #[test]
    fn repeated_shift_down_keeps_unpainted_shift_click_anchor() {
        extend_from_press(vertical_note(25, false), Input::ShiftPress(15), 300, true);
    }

    fn painted_range() -> Note {
        let mut note = vertical_note(25, false);
        note.event(20, Input::DragTo(30));
        note.sample(90, Change::Same);
        let settled = note.sample(160, Change::Same);
        assert_eq!(crossings(&settled, 12.), [216., 256.]);
        note.drag = None;
        note
    }

    #[test]
    fn drag_then_extension_fades_old_range_from_plain_press() {
        let first = extend_from_press(painted_range(), Input::ReleaseAt(15), 269, true);
        let ghost = first.drawn.ghost.expect("prior range fades for 70 ms");
        assert!(ghost.opacity > 0. && ghost.opacity < 0.04);
    }

    #[test]
    fn shift_click_does_not_restart_expired_press_fade() {
        let first = extend_from_press(painted_range(), Input::ShiftPress(15), 270, false);
        assert!(first.drawn.ghost.is_none());
    }

    #[test]
    fn repeated_shift_down_rejects_replaced_keyboard_capture() {
        let mut note = vertical_note(25, false);
        note.accept_at(200, Input::Press(5));
        note.accept_at(230, Input::ReleaseAt(15));
        note.accept_at(250, down());
        assert!(matches!(note.pending_change(), Change::Extend(_)));
        let old = note.capture();
        note.presenter
            .select_source(&old, old.selection())
            .expect("supersede first key");
        note.accept_at(260, down());
        assert!(matches!(note.pending_change(), Change::Navigate));
    }

    #[test]
    fn repeated_shift_down_keeps_latest_drag_crossing_time() {
        for ms in [379, 380] {
            let mut note = vertical_note(25, false);
            note.accept_at(200, Input::Press(5));
            note.accept_at(230, Input::DragTo(STRIDE + 10));
            note.accept_at(250, Input::ReleaseAt(STRIDE + 15));
            note.accept_at(360, down());
            let first = note.event(ms, down());
            assert_eq!(note.capture().selected(), 5..3 * STRIDE + 15);
            let top = crossings(&first, 12.);
            assert_eq!(top[0], 56.);
            if ms == 379 {
                assert_eq!(top[1], 312.);
            } else {
                assert!(56. < top[1] && top[1] < 312.);
            }
        }
    }

    #[test]
    fn reduced_click_then_shift_places_immediately() {
        let mut note = vertical_note(25, true);
        note.accept_at(210, Input::Press(15));
        extend_after_click(&mut note, 500, 0, false, false);
    }

    #[test]
    fn subsequent_shift_down_keeps_first_row_and_extends_the_next() {
        for frame in extension_frames() {
            assert_eq!(crossings(&frame, 12.), [136., 312.]);
        }
    }

    fn assert_extension(y: f32, prior: &[f32], end: f32) {
        let [old, first, mid, late, last] = extension_frames().map(|frame| crossings(&frame, y));
        assert_eq!(old, prior);
        let mut right = prior.last().copied().unwrap_or(13.);
        for xs in [first, mid, late] {
            assert_eq!(xs.len(), 2);
            assert_eq!(xs[0], 13.);
            assert!(right < xs[1] && xs[1] < end, "{right} -> {xs:?} -> {end}");
            right = xs[1];
        }
        assert_eq!(last, [13., end]);
    }

    #[test]
    fn subsequent_shift_down_extends_middle_row() {
        assert_extension(36., &[13., 136.], 312.);
    }

    #[test]
    fn subsequent_shift_down_grows_new_row() {
        assert_extension(60., &[], 136.);
    }

    #[test]
    fn diagnostic_disjoint_bidi_spans_place_together() {
        let mut note = Note::new("abאבc", 1, false);
        note.layout = layout(
            "abאבc",
            [shape(
                7,
                40.,
                &[&[(0, 0.), (1, 8.), (4, 16.), (2, 24.), (6, 32.)]],
            )],
        );
        note.layout.insets.side = px(16.);
        note.start();
        let initial = note.event(250, Input::DragTo(4));
        assert_eq!(note.capture().selected(), 1..4);
        let mid = note.sample(266, Change::Same);
        let end = note.sample(330, Change::Same);
        assert_eq!(initial.drawn.selection.len(), 2);
        assert_eq!(initial.drawn.selection, mid.drawn.selection);
        assert_eq!(mid.drawn.selection, end.drawn.selection);
    }

    fn selected_note(count: usize, end_column: usize, reverse: bool, reduced: bool) -> Note {
        let text = vec![LINE; count + 7].join("\n");
        let end = (count - 1) * (LINE.len() + 1) + end_column;
        let (anchor, head) = if reverse { (end, 3) } else { (3, end) };
        let mut note = Note::new(&text, anchor, reduced);
        note.start();
        let selection = note.event(250, Input::DragTo(head));
        assert_eq!(note.capture().selected(), 3..end);
        assert!(!selection.drawn.selection.is_empty());
        note.drag = None; // Release after the drag frame, before Backspace.
        note
    }

    fn remove(note: &mut Note, early: bool) -> (u64, Frame) {
        let before = note.presenter.source_input().expect("selected note");
        let mut expected = before.text.clone();
        expected.replace_range(before.selected(), "");
        let ms = if early {
            266
        } else {
            note.sample(314, Change::Same);
            note.sample(378, Change::Same);
            500
        };
        let frame = note.event(ms, Input::Key(SourceCommand::Delete(Direction::Previous)));
        let after = note.presenter.source_input().expect("deleted immediately");
        assert_eq!(after.text, expected);
        assert_eq!(after.selected(), 3..3);
        assert!(frame.drawn.selection.is_empty());
        (ms, frame)
    }

    fn visible_tail(count: usize, reverse: bool, early: bool) {
        let mut note = selected_note(count, 10, reverse, false);
        let (ms, initial) = remove(&mut note, early);
        let middle = note.sample(ms + 32, Change::Same);
        let end = note.sample(ms + 140, Change::Same);
        assert!(end.shifts().is_none() && end.drawn.ghost.is_none());
        assert!(note.shift(&initial, 0, 2).is_none());
        for i in 0..7 {
            let column = if i == 0 { 3 } else { 0 };
            let first = note.shift(&initial, i, column);
            let mid = note.shift(&middle, i, column);
            eprintln!(
                "{count} old rows, final row {i}: {first:?} -> {mid:?} -> {:?}",
                note.shift(&end, i, column)
            );
            if i == 0 {
                let first = first.expect("visible joined tail should settle");
                let mid = mid.expect("joined tail still settling");
                assert!(first.x > mid.x && mid.x > 0. && mid.opacity > first.opacity);
            } else if count > 1 && i < 6 {
                let first = first.expect("following row").y;
                let mid = mid.expect("following row in flight").y;
                assert!(first > mid && mid > 0.);
            } else {
                assert!(first.is_none() && mid.is_none());
            }
        }
        let ghost = initial.drawn.ghost.as_ref().expect("selection withdraws");
        assert!(middle.drawn.ghost.as_ref().expect("withdrawal").opacity < ghost.opacity);
    }

    fn delete_before_selection_paint(end: usize) {
        let note = vertical_note(3, false);
        delete_unpainted(note, 3, end);
    }

    fn delete_unpainted(mut note: Note, anchor: usize, head: usize) {
        if note.capture().selection().head.byte != anchor {
            note.accept(Input::Press(anchor));
        }
        note.accept(Input::ReleaseAt(head));
        let end = anchor.max(head);
        assert_eq!(note.capture().selected(), 3..end);
        let (ms, initial) = remove(&mut note, true);
        let mid = note.sample(ms + 32, Change::Same);
        let last = note.sample(ms + 140, Change::Same);
        assert!(
            initial.drawn.ghost.is_none(),
            "no painted range to withdraw"
        );
        let a = note.shift(&initial, 0, 3).expect("tail starts");
        let b = note.shift(&mid, 0, 3).expect("tail in flight");
        assert!(a.x > b.x && b.x > 0. && a.opacity < b.opacity);
        assert!(last.shifts().is_none());
    }

    #[test]
    fn disjoint_forward_press_drag_backspace() {
        delete_unpainted(vertical_note(20, false), 3, 10);
    }

    #[test]
    fn disjoint_reverse_press_drag_backspace() {
        delete_unpainted(vertical_note(20, false), 10, 3);
    }

    #[test]
    fn disjoint_multiline_press_drag_backspace() {
        delete_unpainted(
            vertical_note(3 * (LINE.len() + 1), false),
            LINE.len() + 11,
            3,
        );
    }

    #[test]
    fn disjoint_deletion_evidence_retires_with_target() {
        let mut note = vertical_note(20, false);
        note.accept(Input::Press(10));
        note.accept(Input::ReleaseAt(3));
        note.accept(Input::Key(SourceCommand::Delete(Direction::Previous)));
        assert!(matches!(note.pending_change(), Change::Edit(..)));
        let after = note.capture();
        note.presenter
            .select_source(&after, after.selection())
            .expect("supersede");
        assert!(matches!(note.pending_change(), Change::Snap));
        note.pending.retire();
        assert!(note.pending.deletion.is_none());
    }

    #[test]
    fn backspace_before_single_row_selection_paint() {
        delete_before_selection_paint(10);
    }

    #[test]
    fn backspace_before_multiline_selection_paint() {
        delete_before_selection_paint(LINE.len() + 11);
    }

    #[test]
    fn one_selected_grapheme_withdraws_without_settle() {
        let mut note = selected_note(1, 4, false, false);
        let (_, initial) = remove(&mut note, false);
        assert!(initial.drawn.ghost.is_some());
        assert!(initial.shifts().is_none());
    }

    #[test]
    fn two_selected_graphemes_settle_after_same_position_release() {
        let mut note = vertical_note(3, false);
        note.event(250, Input::DragTo(5));
        note.accept(Input::Release(5));
        assert!(matches!(note.pending_change(), Change::Pointer));
        let (ms, initial) = remove(&mut note, true);
        let mid = note.sample(ms + 32, Change::Same);
        let a = note.shift(&initial, 0, 3).expect("two removed");
        let b = note.shift(&mid, 0, 3).expect("tail in flight");
        assert!(a.x > b.x && b.x > 0.);
        assert!(note.sample(ms + 140, Change::Same).shifts().is_none());
    }

    #[test]
    fn rapid_multiline_backspace_keeps_settle_without_travel() {
        let mut note = selected_note(2, 10, false, false);
        let (ms, initial) = remove(&mut note, true);
        let mid = note.sample(ms + 32, Change::Same);
        let a = note.shift(&initial, 0, 3).expect("joined tail");
        let b = note.shift(&mid, 0, 3).expect("tail in flight");
        assert!(a.x > b.x && b.x > 0.);
        assert!(initial.drawn.ghost.is_none());
        assert!(note.sample(ms + 140, Change::Same).shifts().is_none());
    }

    #[test]
    fn backspace_single_row_visible_tail() {
        visible_tail(1, false, false);
    }
    #[test]
    fn backspace_reversed_single_row_visible_tail() {
        visible_tail(1, true, false);
    }
    #[test]
    fn backspace_during_selection_growth() {
        visible_tail(1, false, true);
    }
    #[test]
    fn backspace_two_visible_rows() {
        visible_tail(2, false, false);
    }
    #[test]
    fn backspace_reversed_multiline_visible_tail() {
        visible_tail(2, true, false);
    }
    #[test]
    fn backspace_six_visible_rows() {
        visible_tail(6, false, false);
    }
    #[test]
    fn backspace_seven_visible_rows_still_moves_only_six_final_rows() {
        visible_tail(7, false, false);
    }

    #[test]
    fn backspace_to_line_end_has_no_tail_glyph_or_vertical_reflow() {
        let mut note = selected_note(1, LINE.len(), false, false);
        let (ms, initial) = remove(&mut note, false);
        let mid = note.sample(ms + 32, Change::Same);
        let end = note.sample(ms + 140, Change::Same);
        for frame in [&initial, &mid] {
            assert!(frame.drawn.ghost.is_some());
            assert!(
                frame.shifts().is_some(),
                "eligible edit even without tail ink"
            );
            for i in note.layout.visible() {
                let row = note.layout.rows.at(i);
                assert!((0..row.line.len).all(|column| note.shift(frame, i, column).is_none()));
            }
        }
        assert!(end.drawn.ghost.is_none() && end.shifts().is_none());
    }

    #[test]
    fn reduced_backspace_keeps_only_final_geometry() {
        let mut note = selected_note(2, 10, false, true);
        let (ms, initial) = remove(&mut note, false);
        for frame in [
            initial,
            note.sample(ms + 32, Change::Same),
            note.sample(ms + 140, Change::Same),
        ] {
            assert!(frame.shifts().is_none() && frame.drawn.ghost.is_none());
            assert_eq!(
                frame.drawn.caret.expect("caret").caret,
                frame.goal.expect("final stop")
            );
        }
    }

    fn history(count: usize, undo_only: bool) {
        let mut note = selected_note(count, 10, false, false);
        let original = note.presenter.source_input().expect("original").text;
        let (ms, deletion) = remove(&mut note, false);
        let deleted = note.presenter.source_input().expect("deleted").text;
        let deleting = note.sample(ms + 32, Change::Same);
        note.sample(ms + 140, Change::Same);
        let undo = note.event(800, Input::Key(SourceCommand::Undo));
        assert_eq!(
            note.presenter.source_input().expect("restored").text,
            original
        );
        let undo_mid = note.sample(832, Change::Same);
        if undo_only {
            let inserted = note.shift(&undo, 0, 3).expect("undo insertion");
            let inserting = note.shift(&undo_mid, 0, 3).expect("undo in flight");
            assert!(
                inserted.x < inserting.x
                    && inserting.x < 0.
                    && inserted.opacity < inserting.opacity
            );
            assert!(note.sample(940, Change::Same).shifts().is_none());
            return;
        }
        note.sample(940, Change::Same);
        let redo = note.event(1100, Input::Key(SourceCommand::Redo));
        assert_eq!(
            note.presenter.source_input().expect("deleted again").text,
            deleted
        );
        let redoing = note.sample(1132, Change::Same);
        for (backspace, replay) in [(&deletion, &redo), (&deleting, &redoing)] {
            assert!(backspace.drawn.ghost.is_some() && replay.drawn.ghost.is_none());
            assert!(note.shift(replay, 0, 3).is_some());
            for i in 0..7 {
                let column = if i == 0 { 3 } else { 0 };
                assert_eq!(
                    note.shift(backspace, i, column),
                    note.shift(replay, i, column)
                );
            }
        }
        assert!(note.sample(1240, Change::Same).shifts().is_none());
    }

    #[test]
    fn single_row_undo_inserts() {
        history(1, true);
    }
    #[test]
    fn multiline_undo_inserts() {
        history(2, true);
    }
    #[test]
    fn single_row_redo_matches_backspace_tail() {
        history(1, false);
    }
    #[test]
    fn multiline_redo_matches_backspace_tail() {
        history(2, false);
    }
}
