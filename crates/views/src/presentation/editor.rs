use super::{Model, PaneView, Presenter};
use crate::source::{Composition, Pane, Selection, Target};
use crate::{EditIntent, SAMPLE, dispatch, en, sample_text};
use pell_actions::command::DocumentText;
use pell_actions::draft::RestoredSession;
use pell_actions::{
    EDITABLE_LIMIT, Edit, EditOutcome, HistoryCommand, Rejection, Session, Snapshot,
};
use std::sync::{Arc, Mutex};

#[cfg(test)]
mod delivery;
mod table_move;
mod table_switch;
pub use table_move::{TableMove, TableMoveReply, TableMoveWork};

pub(super) struct Mark {
    pub handle: Composition,
    // The IME may temporarily target a range unrelated to the user's selection.
    pub original: Selection,
}

pub(super) struct Editor {
    pub(super) session: EditorSession,
    pub(super) pane: PaneState,
    pub(super) status: Mutex<Option<super::status::CachedMetrics>>,
    // Counts bindings within this session, even when the previous pane returns.
    binding: u64,
    pub(super) close: Option<super::CloseRequest>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct EditTarget {
    snapshot: Snapshot,
    binding: u64,
    selection: u64,
}

pub(super) struct EditorSession {
    pub(super) actions: Session,
    origin: Origin,
    pub(super) saved: Option<Arc<super::files::Saved>>,
    modified_cache: Mutex<(Snapshot, bool)>,
    pub(super) write_gate: Arc<super::files::WriteGate>,
    /// A refused save found this. It also limits what a comparison may offer.
    pub(super) disk_conflict: Option<super::files::DiskConflict>,
    pub(super) save_refusal: Option<Box<super::files::SaveRefusal>>,
    /// The last recheck found this. It is only a warning.
    pub(super) disk_notice: Option<super::files::DiskConflict>,
}

pub(super) struct PaneState {
    pub(super) opened: Option<crate::surface::Shown>,
    pub(super) table: Option<Box<crate::surface::table::Table>>,
    pub(super) view: PaneView,
    pub(super) settings: u64,
    pub(super) source: Pane,
    pub(super) composition: Option<Mark>,
    // A queued selection needs the same freshness check as a replacement.
    // Leaving Source retires the handle even if nothing else changed.
    pub(super) active: Option<Arc<Target>>,
    pub(super) message: Option<&'static str>,
    pub(super) refusal_serial: u64,
}

// The prefix is shared by every revision and any saved baseline. It never enters
// pane coordinates, so equality of bodies implies equality of all bytes.
enum Origin {
    Sample,
    Untitled,
    Recovered {
        prefix: &'static str,
        newline: &'static str,
    },
    Copy(Opening),
}

struct Opening {
    prefix: &'static [u8],
    body: String,
    newline: &'static str,
}

impl Presenter {
    pub(crate) fn document_snapshot(&self) -> Option<Snapshot> {
        match &self.0 {
            Model::Editor(e) if e.session.source_only() => Some(e.session.actions.snapshot()),
            _ => None,
        }
    }

    pub(crate) fn document_text(&self) -> Result<DocumentText, Rejection> {
        let Model::Editor(e) = &self.0 else {
            return Err(Rejection::Unavailable);
        };
        Ok(DocumentText {
            snapshot: self.document_snapshot().ok_or(Rejection::Unavailable)?,
            text: e.session.text(),
        })
    }

    pub(crate) fn edit_document(
        &mut self,
        expected: Snapshot,
        edit: Edit<'_>,
    ) -> Result<EditOutcome, Rejection> {
        let Model::Editor(e) = &mut self.0 else {
            return Err(Rejection::Unavailable);
        };
        if e.pane.composition.is_some() {
            return Err(Rejection::Busy);
        }
        let history = match edit {
            Edit::Undo => Some(HistoryCommand::Undo),
            Edit::Redo => Some(HistoryCommand::Redo),
            Edit::Replace { .. } => None,
        };
        let outcome = e.session.actions.apply(expected, edit)?;
        e.settle(&outcome, history);
        Ok(outcome)
    }

    /// This projection is specific to the bundled fixture.
    pub fn sample(session: Session) -> Self {
        assert!(
            sample_text(&session).as_deref() == Ok(SAMPLE),
            "expected a fresh sample session"
        );
        let session = session
            .try_bound_fresh(crate::SAMPLE_LIMIT)
            .expect("expected a fresh sample session");
        Self::editor(session, Origin::Sample)
    }

    pub fn untitled() -> Self {
        let session = Session::new(String::new())
            .try_bound_fresh(EDITABLE_LIMIT)
            .expect("empty note fits its editing policy");
        Self::editor(session, Origin::Untitled)
    }

    /// Adopt the recovered Actions session without copying or replaying its edits.
    pub fn restored(restored: RestoredSession) -> Self {
        let (session, prefix) = restored.into_parts();
        let newline = first_newline(&session);
        Self::editor(session, Origin::Recovered { prefix, newline })
    }

    #[cfg(test)]
    fn temporary(prefix: &'static [u8], body: String) -> Self {
        Self::admit_copy(prefix, body.clone(), &body)
            .expect("temporary copy fixture fits its editing policy")
    }

    pub(super) fn admit_copy(prefix: &'static [u8], body: String, displayed: &str) -> Option<Self> {
        let limit = EDITABLE_LIMIT - prefix.len();
        let session = Session::bounded(body, limit).ok()?;
        let body = crate::bounded_text(&session, limit).expect("admitted copy fits its byte limit");
        if body != displayed {
            return None;
        }
        let newline = first_newline(&session);
        Some(Self::editor(
            session,
            Origin::Copy(Opening {
                prefix,
                body,
                newline,
            }),
        ))
    }

    fn editor(session: Session, origin: Origin) -> Self {
        let session = EditorSession {
            modified_cache: Mutex::new((session.snapshot(), false)),
            actions: session,
            origin,
            saved: None,
            write_gate: Arc::default(),
            disk_conflict: None,
            save_refusal: None,
            disk_notice: None,
        };
        let pane = PaneState::new(&session);
        Self(Model::Editor(Box::new(Editor {
            session,
            pane,
            status: Mutex::default(),
            binding: 0,
            close: None,
        })))
    }
}

fn first_newline(session: &Session) -> &'static str {
    let text = session.document().content();
    let end = pell_navigation::lines::end(text, 0).expect("start of document");
    let mut bytes = text
        .chunks(end..text.len_bytes())
        .expect("line end is a scalar boundary")
        .flat_map(str::bytes);
    match (bytes.next(), bytes.next()) {
        (Some(b'\r'), Some(b'\n')) => "\r\n",
        (Some(b'\r'), _) => "\r",
        _ => "\n",
    }
}

/// Warn once this many bytes or fewer remain before the edit limit.
const NEAR_LIMIT: usize = EDITABLE_LIMIT / 16;

impl EditorSession {
    pub(super) fn near_limit(&self) -> bool {
        let len = self.actions.document().content().len_bytes();
        self.source_only() && self.limit().saturating_sub(len) <= NEAR_LIMIT
    }

    pub fn is_untitled(&self) -> bool {
        matches!(self.origin, Origin::Untitled | Origin::Recovered { .. })
    }
    pub fn source_only(&self) -> bool {
        !matches!(self.origin, Origin::Sample)
    }

    pub fn prefix(&self) -> &'static str {
        match &self.origin {
            Origin::Copy(o) if !o.prefix.is_empty() => "\u{feff}",
            Origin::Recovered { prefix, .. } => prefix,
            _ => "",
        }
    }

    pub(super) fn set_saved(&mut self, saved: super::files::Saved) {
        // The temporary copy's baseline is superseded, but its prefix and newline persist.
        if let Origin::Copy(opening) = &mut self.origin {
            opening.body = String::new();
        }
        // A late receipt establishes only the captured revision as clean.
        self.modified_cache = Mutex::new((saved.snapshot, false));
        self.saved = Some(Arc::new(saved));
    }

    /// A recovered document stays modified until its first save establishes a baseline.
    fn modified(&self, pane: &Pane) -> bool {
        let snapshot = self.actions.snapshot();
        if self
            .saved
            .as_ref()
            .is_some_and(|saved| saved.snapshot == snapshot)
        {
            return false;
        }
        let Some(baseline) = self.baseline() else {
            return true;
        };
        // Never wait on another reader. An unavailable cache just costs a comparison.
        let Ok(mut cache) = self.modified_cache.try_lock() else {
            return !self.body_matches(baseline);
        };
        let (cached, modified) = *cache;
        if cached == snapshot {
            return modified;
        }
        let modified = match pane.delta_between(cached, snapshot) {
            // Every delivered delta is effective.
            Some(_) if !modified => true,
            Some(delta) if delta.old.len() == delta.new.len() => {
                // Check the likely mismatch first, then only the untouched flanks.
                let range = &delta.new;
                self.actions.document().content().len_bytes() != baseline.len()
                    || !self.range_matches(range.clone(), baseline)
                    || !self.range_matches(0..range.start, baseline)
                    || !self.range_matches(range.end..baseline.len(), baseline)
            }
            _ => !self.body_matches(baseline),
        };
        *cache = (snapshot, modified);
        modified
    }

    fn baseline(&self) -> Option<&str> {
        if let Some(saved) = &self.saved {
            return Some(saved.body(self.prefix()));
        }
        match &self.origin {
            Origin::Sample => Some(SAMPLE),
            Origin::Untitled => Some(""),
            Origin::Recovered { .. } => None,
            Origin::Copy(o) => Some(&o.body),
        }
    }

    pub(super) fn body_matches(&self, baseline: &str) -> bool {
        let len = self.actions.document().content().len_bytes();
        len == baseline.len() && self.range_matches(0..len, baseline)
    }

    fn range_matches(&self, range: std::ops::Range<usize>, baseline: &str) -> bool {
        if range.is_empty() {
            return true;
        }
        // Current scalar boundaries may fall inside a baseline scalar.
        let mut remaining = &baseline.as_bytes()[range.clone()];
        let content = self.actions.document().content();
        let chunks = content.chunks(range).expect("committed range");
        for chunk in chunks {
            #[cfg(test)]
            modified_tests::COMPARED_BYTES.set(modified_tests::COMPARED_BYTES.get() + chunk.len());
            let Some(rest) = remaining.strip_prefix(chunk.as_bytes()) else {
                return false;
            };
            remaining = rest;
        }
        remaining.is_empty()
    }

    pub fn limit(&self) -> usize {
        self.actions.byte_limit().expect("bounded editor session")
    }

    pub(super) fn limit_message(&self) -> &'static str {
        if self.source_only() {
            en::COPY_LIMIT
        } else {
            en::TOO_LONG
        }
    }

    pub fn newline(&self) -> &'static str {
        match &self.origin {
            Origin::Copy(o) => o.newline,
            Origin::Recovered { newline, .. } => newline,
            _ => "\n",
        }
    }

    pub fn text(&self) -> String {
        crate::bounded_text(&self.actions, self.limit()).expect("edits respect the size limit")
    }
}

impl PaneState {
    pub(super) fn refuse(&mut self, message: &'static str) {
        self.refusal_serial = self.refusal_serial.wrapping_add(1);
        self.message = Some(message);
    }

    fn new(session: &EditorSession) -> Self {
        let mut pane = Self {
            opened: None,
            table: None,
            settings: 0,
            view: if session.source_only() {
                PaneView::SOURCE
            } else {
                PaneView::SampleNote
            },
            source: Pane::new(&session.actions),
            active: None,
            composition: None,
            message: None,
            refusal_serial: 0,
        };
        if pane.view == PaneView::SOURCE {
            pane.refresh_target();
        }
        pane
    }

    pub(super) fn original_selection(&self) -> Selection {
        self.composition
            .as_ref()
            .map_or(self.source.selection(), |mark| mark.original)
    }

    /// History and toggles reach every pane. Direct edits already advanced their writer.
    fn observe(&mut self, outcome: &EditOutcome) -> Result<(), Rejection> {
        self.source
            .observe_from(outcome, self.original_selection())?;
        if let Some(table) = &mut self.table {
            table.edited(outcome.snapshot());
        }
        if outcome.delta().is_some() {
            self.composition = None;
            if self.active.is_some() {
                self.refresh_target();
            }
            self.message = None;
        }
        Ok(())
    }

    pub(super) fn refresh_target(&mut self) {
        self.active = Some(Arc::new(self.source.target()));
    }

    pub(super) fn finish_input(&mut self) {
        if let Some(table) = &mut self.table {
            table.edited(self.source.selection_target().0);
        }
        self.refresh_target();
        self.message = None;
    }
}

impl Editor {
    pub(super) fn modified(&self) -> bool {
        self.session.modified(&self.pane.source)
    }

    // Retiring native input may restore a selection during a valid switch.
    pub(super) fn view_target(&self) -> (Snapshot, u64) {
        (self.session.actions.snapshot(), self.binding)
    }

    pub(super) fn edit_target(&self) -> EditTarget {
        let (snapshot, selection) = self.pane.source.selection_target();
        EditTarget {
            snapshot,
            binding: self.binding,
            selection,
        }
    }

    // Native handler refreshes alone do not change the displayed binding.
    fn retire_binding(&mut self) {
        if let Some(table) = &mut self.pane.table {
            table.cancel();
        }
        self.binding = self
            .binding
            .checked_add(1)
            .expect("pane bindings exhausted");
        self.cancel_mark();
        self.pane.active = None;
    }

    pub fn switch(&mut self, view: PaneView) {
        if self.pane.table.is_some() {
            self.switch_table(view);
            return;
        }
        if self.session.source_only() || view == self.pane.view {
            return;
        }
        if view == PaneView::SampleNote && !note_available(&self.session.text()) {
            return;
        }
        self.retire_binding();
        self.pane.view = view;
        if view == PaneView::SOURCE {
            self.pane.refresh_target();
        }
        self.pane.message = None;
    }

    pub(super) fn cancel_mark(&mut self) {
        if let Some(mark) = self.pane.composition.take() {
            self.pane
                .source
                .cancel_composition(&self.session.actions, &mark.handle)
                .expect("editor owns the active mark");
            self.pane
                .source
                .select(&self.session.actions, mark.original)
                .expect("the mark belongs to the unchanged snapshot");
        }
    }

    pub(super) fn check_edit(&self, target: EditTarget, edit: EditIntent) -> Result<(), Rejection> {
        if self.pane.composition.is_some() || target != self.edit_target() {
            return Err(Rejection::Stale);
        }
        match edit {
            EditIntent::History(command)
                if !command.is_available(&self.session.actions, target.snapshot)? =>
            {
                Err(Rejection::EmptyHistory)
            }
            EditIntent::Toggle(_) if self.pane.view != PaneView::SampleNote => {
                Err(Rejection::Stale)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn report_edit_failure(&mut self, error: Rejection) {
        if let Some(message) = self.edit_failure_message(error) {
            self.pane.refuse(message);
        }
    }

    pub(super) fn edit_failure_message(&self, error: Rejection) -> Option<&'static str> {
        Some(match error {
            Rejection::Busy => en::EDIT_BUSY,
            Rejection::Unavailable => en::EDIT_UNAVAILABLE,
            Rejection::TooLarge => self.session.limit_message(),
            Rejection::RawControl => en::UNSUPPORTED_CONTROL,
            _ => return None,
        })
    }

    pub fn edit(&mut self, target: EditTarget, edit: EditIntent) -> Result<EditOutcome, Rejection> {
        self.check_edit(target, edit)?;
        let outcome = dispatch(&mut self.session.actions, target.snapshot, edit)?;
        let history = match edit {
            EditIntent::History(command) => Some(command),
            EditIntent::Toggle(_) => None,
        };
        self.settle(&outcome, history);
        Ok(outcome)
    }

    fn settle(&mut self, outcome: &EditOutcome, history: Option<HistoryCommand>) {
        if let Some(command) = history
            && let Some(table) = &mut self.pane.table
            && outcome.delta().is_some()
        {
            table.history(outcome.snapshot(), command);
        }
        self.pane
            .observe(outcome)
            .expect("editor delivers each external edit in order");
        if self.pane.view == PaneView::SampleNote && !note_available(&self.session.text()) {
            self.switch(PaneView::SOURCE);
        }
    }

    /// An ordinary note has nothing to report until it approaches the limit.
    pub fn status(&self, available: bool) -> Option<&'static str> {
        let near = self.session.near_limit();
        self.pane.message.or_else(|| {
            if self
                .pane
                .table
                .as_ref()
                .is_some_and(|table| table.order_cleared())
            {
                Some(en::ORDER_CLEARED)
            } else if self.session.saved.is_some() || self.session.is_untitled() {
                near.then_some(en::NEAR_LIMIT)
            } else if near {
                Some(en::COPY_NEAR_LIMIT)
            } else if self.session.source_only() {
                Some(en::COPY_TITLE)
            } else if available {
                Some(en::SAMPLE)
            } else {
                Some(en::SOURCE_ONLY)
            }
        })
    }
}

// Keep every fixture byte, including line endings, except task markers.
pub(super) fn note_available(mut text: &str) -> bool {
    for line in SAMPLE.split_inclusive('\n') {
        if let Some(rest) = text.strip_prefix(line) {
            text = rest;
        } else if let Some(rest) = line
            .strip_prefix("- [ ] ")
            .and_then(|label| text.strip_prefix("- [x] ")?.strip_prefix(label))
        {
            text = rest;
        } else {
            return false;
        }
    }
    text.is_empty()
}

#[cfg(test)]
mod modified_tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        pub(super) static COMPARED_BYTES: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn adjacent_overwrites_compare_only_changed_bytes_even_inside_a_baseline_scalar() {
        let start = 8192;
        let mut p = Presenter::temporary(b"", format!("{}é", "x".repeat(start)));
        COMPARED_BYTES.set(0);
        for (range, value, compared) in [
            (start..start + 1, "ab", 0),
            (start..start + 1, "c", 1),
            (start + 1..start + 2, "d", 1),
        ] {
            p.insert_source(&p.source_capture().expect("source"), Some(range), value)
                .expect("overwrite");
            assert!(p.file_identity().expect("identity").modified);
            assert_eq!(COMPARED_BYTES.replace(0), compared);
        }
    }

    #[test]
    fn restoring_a_large_overwrite_compares_each_byte_once() {
        let body = format!("a{}z", "x".repeat(8192));
        let mut p = Presenter::temporary(b"", body.clone());
        for (byte, modified) in [("y", true), ("x", false)] {
            p.insert_source(
                &p.source_capture().expect("source"),
                Some(1..body.len() - 1),
                &byte.repeat(8192),
            )
            .expect("overwrite");
            COMPARED_BYTES.set(0);
            assert_eq!(p.file_identity().expect("identity").modified, modified);
            assert_eq!(
                COMPARED_BYTES.replace(0),
                if modified { 0 } else { body.len() }
            );
        }
    }

    #[test]
    fn skipped_revisions_and_busy_cache_use_exact_bytes() {
        let mut p = Presenter::temporary(b"", "a".into());
        let replace = |p: &mut Presenter, value| {
            p.insert_source(&p.source_capture().expect("source"), Some(0..1), value)
                .expect("overwrite");
        };
        replace(&mut p, "b");
        replace(&mut p, "a");
        COMPARED_BYTES.set(0);
        assert!(!p.file_identity().expect("identity").modified);
        assert_eq!(COMPARED_BYTES.replace(0), 1);

        for (value, modified) in [("b", true), ("a", false)] {
            replace(&mut p, value);
            let Model::Editor(editor) = &p.0 else {
                panic!("expected editor");
            };
            let _busy = editor.session.modified_cache.lock().expect("cache");
            assert_eq!(editor.modified(), modified);
            assert_eq!(COMPARED_BYTES.replace(0), 1);
        }
    }
}

#[cfg(test)]
mod table_tests;
