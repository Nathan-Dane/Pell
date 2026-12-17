use super::{Model, Presenter};
use crate::source::{Composition, Pane, Selection, Target};
use crate::{EditIntent, SAMPLE, dispatch, en, sample_text};
use pell_actions::{Rejection, Session, Snapshot};
use std::sync::Arc;

pub(super) const LIMIT: usize = 8192;

pub(super) struct Mark {
    pub handle: Composition,
    // The IME may temporarily target a range unrelated to the user's selection.
    pub original: Selection,
}

pub(super) struct Editor {
    origin: Origin,
    pub(super) saved: Option<super::files::Saved>,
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
enum Origin {
    Sample,
    Untitled,
    Copy(Opening),
}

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
        Self::editor(session, Origin::Sample)
    }

    pub fn untitled() -> Self {
        Self::editor(Session::new(String::new()), Origin::Untitled)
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
            Origin::Copy(Opening {
                prefix,
                body,
                newline,
            }),
        )
    }

    fn editor(session: Session, origin: Origin) -> Self {
        let mut editor = Editor {
            origin,
            saved: None,
            pane: Pane::new(&session),
            session,
            close: None,
            active: None,
            composition: None,
            message: None,
        };
        if editor.source_only() {
            editor.refresh_target();
        }
        Self(Model::Editor(Box::new(editor)))
    }
}

impl Editor {
    pub fn is_untitled(&self) -> bool {
        matches!(self.origin, Origin::Untitled)
    }
    pub fn source_only(&self) -> bool {
        !matches!(self.origin, Origin::Sample)
    }

    pub fn prefix(&self) -> &str {
        match &self.origin {
            Origin::Copy(o) if !o.prefix.is_empty() => "\u{feff}",
            _ => "",
        }
    }

    /// Only committed bytes count. Undo can restore the baseline at a new revision.
    pub(super) fn modified(&self) -> bool {
        let content = self.session.document().content();
        let mut remaining = self.baseline();
        if content.len_bytes() != remaining.len() {
            return true;
        }
        let chunks = content
            .chunks(0..content.len_bytes())
            .expect("full document range");
        for chunk in chunks {
            let Some(rest) = remaining.strip_prefix(chunk) else {
                return true;
            };
            remaining = rest;
        }
        !remaining.is_empty()
    }

    fn baseline(&self) -> &str {
        if let Some(saved) = &self.saved {
            return &saved.body;
        }
        match &self.origin {
            Origin::Sample => SAMPLE,
            Origin::Untitled => "",
            Origin::Copy(o) => &o.body,
        }
    }

    pub fn limit(&self) -> usize {
        match &self.origin {
            Origin::Sample => crate::SAMPLE_LIMIT,
            Origin::Untitled => LIMIT,
            Origin::Copy(o) => LIMIT - o.prefix.len(),
        }
    }

    pub fn newline(&self) -> &'static str {
        match &self.origin {
            Origin::Copy(o) => o.newline,
            _ => "\n",
        }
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
        if self.source_only() || source == self.in_source() {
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
        self.message
            .unwrap_or(if self.saved.is_some() || self.is_untitled() {
                en::DRAFT_STATUS
            } else if self.source_only() {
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
