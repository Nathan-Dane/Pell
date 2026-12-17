use super::{Model, Presenter};
use crate::source::{Composition, Pane, Selection, Target};
use crate::{EditIntent, SAMPLE, dispatch, en, sample_text};
use pell_actions::{Rejection, Session, Snapshot};
use std::sync::Arc;

pub(super) struct Mark {
    pub handle: Composition,
    // The IME may temporarily target a range unrelated to the user's selection.
    pub original: Selection,
}

pub(super) struct Editor {
    copy: Option<Opening>,
    pub session: Session,
    pub(super) close: Option<super::CloseRequest>,
    pub(super) pane: Pane,
    pub(super) composition: Option<Mark>,
    // A queued selection needs the same freshness check as a replacement.
    // Leaving Source retires the handle even if nothing else changed.
    pub(super) active: Option<Arc<Target>>,
    pub(super) message: Option<&'static str>,
}

// The prefix is shared by the baseline and every revision. It never enters
// pane coordinates, so equality of bodies implies equality of all bytes.
struct Opening {
    prefix: &'static [u8],
    body: String,
    newline: &'static str,
}

impl Presenter {
    /// This projection is specific to the bundled fixture.
    pub fn sample(session: Session) -> Self {
        assert!(
            sample_text(&session).as_deref() == Ok(SAMPLE)
                && !session.document().can_undo()
                && !session.document().can_redo(),
            "expected a fresh sample session"
        );
        Self::editor(session, None)
    }

    pub(super) fn temporary(prefix: &'static [u8], body: String) -> Self {
        let first = super::source_rows(&body).next().expect("at least one row");
        let newline = match &body[first.end..first.next] {
            "\r\n" => "\r\n",
            "\r" => "\r",
            _ => "\n",
        };
        Self::editor(
            Session::new(body.clone()),
            Some(Opening {
                prefix,
                body,
                newline,
            }),
        )
    }

    fn editor(session: Session, copy: Option<Opening>) -> Self {
        let mut editor = Editor {
            copy,
            pane: Pane::new(&session),
            session,
            close: None,
            active: None,
            composition: None,
            message: None,
        };
        if editor.is_copy() {
            editor.refresh_target();
        }
        Self(Model::Editor(Box::new(editor)))
    }
}

impl Editor {
    pub fn is_copy(&self) -> bool {
        self.copy.is_some()
    }

    pub fn baseline(&self) -> &str {
        self.copy.as_ref().map_or(SAMPLE, |opening| &opening.body)
    }

    pub fn limit(&self) -> usize {
        self.copy
            .as_ref()
            .map_or(crate::SAMPLE_LIMIT, |opening| 8192 - opening.prefix.len())
    }

    pub fn newline(&self) -> &'static str {
        self.copy.as_ref().map_or("\n", |opening| opening.newline)
    }

    pub fn text(&self) -> String {
        crate::bounded_text(&self.session, self.limit()).expect("edits respect the size limit")
    }

    pub fn in_source(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn refresh_target(&mut self) {
        self.active = Some(Arc::new(self.pane.target()));
    }

    pub fn switch(&mut self, source: bool) {
        if self.is_copy() || source == self.in_source() {
            return;
        }
        if source {
            self.refresh_target();
        } else if note_available(&self.text()) {
            self.cancel_mark();
            self.active = None;
        }
        self.message = None;
    }

    pub(super) fn cancel_mark(&mut self) {
        if let Some(mark) = self.composition.take() {
            self.pane
                .cancel_composition(&self.session, &mark.handle)
                .expect("editor owns the active mark");
            self.pane
                .select(&self.session, mark.original)
                .expect("the mark belongs to the unchanged snapshot");
        }
    }

    pub fn edit(&mut self, snapshot: Snapshot, edit: EditIntent) -> Result<(), Rejection> {
        let outcome = dispatch(&mut self.session, snapshot, edit)?;
        self.composition = None;
        self.pane
            .observe(&outcome)
            .expect("editor delivers each external edit in order");
        if self.in_source() {
            self.refresh_target();
        } else if !note_available(&self.text()) {
            self.switch(true);
        }
        self.message = None;
        Ok(())
    }

    pub fn status(&self, available: bool) -> &'static str {
        self.message.unwrap_or(if self.is_copy() {
            en::COPY_TITLE
        } else if available {
            en::SAMPLE
        } else {
            en::SOURCE_ONLY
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
