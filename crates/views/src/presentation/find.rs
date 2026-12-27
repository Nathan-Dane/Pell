//! Current-document Find: one query episode, its worker requests and checked jumps.
//!
//! Requests use the literal engine in `pell_navigation::find`. An episode
//! starts case insensitive with wraparound, and the host can opt out of
//! either.
use super::{
    Affinity, Anchor, Direction, Model, Presenter, Rejection, Selection, SourceBinding,
    SourceCapture,
};
use crate::source::Target;
use pell_actions::SavedText;
use pell_navigation::find;
pub use pell_navigation::find::Case;
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[cfg(test)]
mod tests;

/// The Find bar's query episode. The host keeps one beside its presenter and
/// reports every query edit, option change, dismissal and reopening. Each
/// retires outstanding replies, even when the query or option later returns to
/// an earlier value.
pub struct Find {
    query: Arc<str>,
    case: Case,
    wrap: bool,
    // None while dismissed. Tickets are unique in the process, so a reply
    // never matches another Find or a later episode of this one.
    ticket: Option<u64>,
    // Next and Previous keep the ticket. Only the latest request in the
    // episode may jump, so a late reply cannot override a newer intent.
    request: u64,
}

fn next_ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Find {
    pub fn open(query: &str) -> Self {
        Self {
            query: query.into(),
            case: Case::Insensitive,
            wrap: true,
            ticket: Some(next_ticket()),
            request: 0,
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn case(&self) -> Case {
        self.case
    }

    /// Whether Next and Previous continue from the other end of the text.
    pub fn wraps(&self) -> bool {
        self.wrap
    }

    pub fn is_open(&self) -> bool {
        self.ticket.is_some()
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.into();
        self.retire();
    }

    pub fn set_case(&mut self, case: Case) {
        self.case = case;
        self.retire();
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.wrap = wrap;
        self.retire();
    }

    /// Start a new ticket without reopening a dismissed episode.
    fn retire(&mut self) {
        if self.ticket.is_some() {
            self.ticket = Some(next_ticket());
        }
    }

    pub fn dismiss(&mut self) {
        self.ticket = None;
    }

    pub fn reopen(&mut self) {
        self.ticket = Some(next_ticket());
    }
}

/// Committed source reader for one search. Move to the worker and drop
/// promptly on cancellation so its document resource reservation becomes
/// available again.
pub struct FindRequest {
    binding: SourceBinding,
    ticket: u64,
    request: u64,
    // The pane replaces its target on every selection change, mark and jump,
    // so this identity retires the request even if the caret returns.
    target: Arc<Target>,
    query: Arc<str>,
    case: Case,
    from: usize,
    direction: Direction,
    wrap: bool,
    text: SavedText,
}

impl Presenter {
    /// Search from the live selection without projecting text. Busy means the
    /// application cannot currently retain another snapshot. Preedit has no
    /// committed coordinates, so a composition refuses the request.
    ///
    /// Every attempt in an open episode, including a refused one, retires
    /// earlier requests. Repeat navigation issues a new request. The request
    /// keeps the episode's query, case and wrap options.
    pub fn find_request(
        &self,
        find: &mut Find,
        direction: Direction,
    ) -> Result<FindRequest, Rejection> {
        let ticket = find.ticket.ok_or(Rejection::Stale)?;
        find.request = find.request.wrapping_add(1);
        let Model::Editor(editor) = &self.0 else {
            return Err(Rejection::Stale);
        };
        let source = self.source_capture().ok_or(Rejection::Stale)?;
        if source.is_marked() {
            return Err(Rejection::Stale);
        }
        let selected = source.selected();
        Ok(FindRequest {
            binding: source.binding(),
            ticket,
            request: find.request,
            target: source.target.clone(),
            query: find.query.clone(),
            case: find.case,
            from: match direction {
                Direction::Next => selected.end,
                Direction::Previous => selected.start,
            },
            direction,
            wrap: find.wrap,
            text: editor.session.actions.capture()?,
        })
    }
}

impl FindRequest {
    /// Search off the input path. Cancellation returns None and never
    /// publishes a partial result. The retained text is released before the
    /// reply exists, on every path.
    pub fn run(self, cancelled: impl FnMut() -> bool) -> Result<Option<FindReply>, Rejection> {
        let Self {
            binding,
            ticket,
            request,
            target,
            query,
            case,
            from,
            direction,
            wrap,
            text,
        } = self;
        let content = text.content();
        let result = match direction {
            Direction::Next => find::next(content, &query, case, from, wrap, cancelled),
            Direction::Previous => find::previous(content, &query, case, from, wrap, cancelled),
        };
        drop(text);
        match result {
            Ok(hit) => Ok(Some(FindReply {
                binding,
                ticket,
                request,
                target,
                hit,
            })),
            Err(find::Error::Cancelled) => Ok(None),
            Err(find::Error::Range(rejection)) => Err(rejection),
        }
    }
}

/// A result belongs to one request, source binding, revision and source
/// target, including when nothing matched.
pub struct FindReply {
    binding: SourceBinding,
    ticket: u64,
    request: u64,
    target: Arc<Target>,
    hit: Option<find::Found>,
}

impl FindReply {
    /// Compare with the Find state and a fresh source capture before
    /// publishing a late result. Any later selection change, mark or jump,
    /// including this reply's own, retires it permanently, even if the
    /// selection returns to where the search started.
    pub fn matches(&self, find: &Find, source: &SourceCapture) -> bool {
        find.ticket == Some(self.ticket)
            && find.request == self.request
            && Arc::ptr_eq(&self.target, &source.target)
            && !source.is_marked()
            && self.binding.same_binding(source.binding())
            && self.binding.snapshot() == source.binding().snapshot()
    }

    /// Committed UTF-8 bytes of the match, if any.
    pub fn hit(&self) -> Option<Range<usize>> {
        self.hit.as_ref().map(|hit| hit.range.clone())
    }

    /// The search crossed the end or start of the text to find the match.
    pub fn wrapped(&self) -> bool {
        self.hit.as_ref().is_some_and(|hit| hit.wrapped)
    }

    /// Select the match. Capture input at activation and check again here,
    /// because the document, Find state or composition can change after
    /// delivery. The pane validates scalar boundaries. Selection alone
    /// changes neither bytes nor history.
    pub fn jump(
        &self,
        find: &Find,
        presenter: &mut Presenter,
        source: &SourceCapture,
    ) -> Result<(), Rejection> {
        if !self.matches(find, source) {
            return Err(Rejection::Stale);
        }
        let hit = self.hit.as_ref().ok_or(Rejection::InvalidRange)?;
        if hit.range.is_empty() {
            return Err(Rejection::InvalidRange);
        }
        // A live target shows any composition as a mark, and its snapshot
        // names the revision the search read, so `matches` covers both.
        let editor = presenter.checked_editor(source)?;
        let session = &editor.session.actions;
        let anchor = |byte| Anchor {
            byte,
            affinity: Affinity::After,
        };
        editor.pane.source.select(
            session,
            Selection {
                anchor: anchor(hit.range.start),
                head: anchor(hit.range.end),
            },
        )?;
        // Retire queued input and every earlier reply, even when the match was
        // already selected, without clearing an outstanding refusal.
        editor.pane.refresh_target();
        Ok(())
    }
}
