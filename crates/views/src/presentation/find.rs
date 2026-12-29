//! Current-document Find. One scan supplies highlights and all subsequent steps.
use super::{
    Affinity, Anchor, Direction, Model, Presenter, Rejection, Selection, SourceBinding,
    SourceCapture, field,
};
use crate::{
    source::Target,
    surface::{
        ContentKey, SurfaceKey,
        table::{self, GridState, IndexKey, TablePane},
    },
};
use pell_navigation::find;
pub use pell_navigation::find::Case;
use std::{
    ops::{Deref, DerefMut, Range},
    sync::Arc,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Hit {
    Text(Range<usize>),
    /// File record and column, independent of display order.
    Cell(usize, usize),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Hits {
    Text(Vec<Range<usize>>),
    Cells(Vec<(usize, usize)>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Position {
    Text(Range<usize>),
    /// Active display row and column, or no selection.
    Cell(Option<(usize, usize)>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Step {
    pub hit: Hit,
    pub index: usize,
    pub wrapped: bool,
}

#[derive(Clone, Copy)]
enum Key {
    Source(SourceBinding),
    Table(SurfaceKey, IndexKey),
}

impl Key {
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Source(a), Self::Source(b)) => a.same_binding(b) && a.snapshot() == b.snapshot(),
            (Self::Table(a, i), Self::Table(b, j)) => a == b && i == j,
            _ => false,
        }
    }
}

enum Guard {
    Source(Arc<Target>),
    Table(u64),
}

/// Cheap capture at delivery or activation. A changed guard blocks automatic
/// selection while the same key still permits highlights and manual stepping.
pub struct Capture {
    key: Key,
    guard: Guard,
    pub position: Position,
}

impl SourceCapture {
    pub fn find_capture(&self) -> Result<Capture, Rejection> {
        if self.is_marked() {
            return Err(Rejection::Stale);
        }
        Ok(Capture {
            key: Key::Source(self.binding()),
            guard: Guard::Source(self.target.clone()),
            position: Position::Text(self.selected()),
        })
    }
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    pub fn find_capture(&self) -> Capture {
        Capture {
            key: Key::Table(self.surface_key(), self.index_key()),
            guard: Guard::Table(self.selection_generation()),
            position: Position::Cell(self.selection_anchor()),
        }
    }

    pub fn find_request(&self, find: &mut Find, mode: Mode) -> Result<FindRequest, Rejection> {
        find.request(
            mode,
            self.find_capture(),
            Input::Table(self.find_snapshot()),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// A query edit may select once from the episode origin.
    Query,
    /// A new revision, tab or projection only refreshes highlights.
    Passive,
}

/// Keep one episode per window. A ticket identifies only its latest scan.
pub struct Find {
    query: Arc<str>,
    case: Case,
    wrap: bool,
    ticket: Option<Arc<()>>,
    origin: Option<(Key, Position)>,
    automatic: Option<Guard>,
}

impl Find {
    pub fn open(query: &str) -> Result<Self, Rejection> {
        field::validate(query, field::MAX_BYTES)?;
        Ok(Self {
            query: query.into(),
            case: Case::Insensitive,
            wrap: true,
            ticket: Some(Arc::new(())),
            origin: None,
            automatic: None,
        })
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn case(&self) -> Case {
        self.case
    }

    pub fn wraps(&self) -> bool {
        self.wrap
    }

    pub fn is_open(&self) -> bool {
        self.ticket.is_some()
    }

    pub fn set_query(&mut self, query: &str) -> Result<(), Rejection> {
        field::validate(query, field::MAX_BYTES)?;
        self.query = query.into();
        self.retire();
        Ok(())
    }

    pub fn set_case(&mut self, case: Case) {
        self.case = case;
        self.retire();
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.wrap = wrap;
        self.retire();
    }

    fn retire(&mut self) {
        self.automatic = None;
        if self.is_open() {
            self.ticket = Some(Arc::new(()));
        }
    }

    pub fn dismiss(&mut self) {
        self.ticket = None;
        self.interrupt();
    }

    pub fn reopen(&mut self) {
        self.ticket = Some(Arc::new(()));
        self.interrupt();
    }

    /// Call on document presses (including the selected cell), focus return,
    /// tab changes, edits, moves and manual steps. Sample the next origin live.
    pub fn interrupt(&mut self) {
        self.automatic = None;
        self.origin = None;
    }

    fn request(
        &mut self,
        mode: Mode,
        capture: Capture,
        input: Input,
    ) -> Result<FindRequest, Rejection> {
        self.retire();
        let ticket = self.ticket.clone().ok_or(Rejection::Stale)?;
        if mode == Mode::Passive
            || self
                .origin
                .as_ref()
                .is_none_or(|(key, _)| !key.same(capture.key))
        {
            self.origin = Some((capture.key, capture.position));
        }
        if mode == Mode::Query {
            self.automatic = Some(capture.guard);
        }
        Ok(FindRequest {
            ticket,
            key: capture.key,
            query: self.query.clone(),
            case: self.case,
            input,
        })
    }
}

enum Input {
    Text(String),
    Table(table::find::Scan),
}

pub struct FindRequest {
    ticket: Arc<()>,
    key: Key,
    query: Arc<str>,
    case: Case,
    input: Input,
}

impl Presenter {
    pub fn find_request(&self, find: &mut Find, mode: Mode) -> Result<FindRequest, Rejection> {
        let Model::Editor(editor) = &self.0 else {
            return Err(Rejection::Stale);
        };
        let capture = self
            .source_capture()
            .ok_or(Rejection::Stale)?
            .find_capture()?;
        let text = crate::bounded_text(&editor.session.actions, pell_actions::EDITABLE_LIMIT)?;
        find.request(mode, capture, Input::Text(text))
    }
}

impl FindRequest {
    /// Move to a worker. Cancellation discards every partial result.
    pub fn run(self, mut cancelled: impl FnMut() -> bool) -> Result<Option<FindReply>, Rejection> {
        match self.scan(&mut cancelled) {
            Ok(reply) => Ok((!cancelled()).then_some(reply)),
            Err(find::Error::Cancelled) => Ok(None),
            Err(find::Error::Range(error)) => Err(error),
        }
    }

    fn scan(self, mut cancelled: impl FnMut() -> bool) -> Result<FindReply, find::Error> {
        let mut needle = find::Needle::new(&self.query, self.case, &mut cancelled)?;
        let (hits, coordinates, hidden_rows) = match self.input {
            Input::Text(text) => {
                let ranges = needle.ranges(&text, cancelled)?;
                (Hits::Text(ranges), Coordinates::Text(text), 0)
            }
            Input::Table(table) => {
                let matches = table.run(&mut needle, cancelled)?;
                (
                    Hits::Cells(matches.cells),
                    Coordinates::Rows(matches.rows),
                    matches.hidden,
                )
            }
        };
        Ok(FindReply {
            ticket: self.ticket,
            key: self.key,
            hits,
            coordinates,
            hidden_rows,
        })
    }
}

// Keep the bounded copy for scalar boundary checks, or one display row per
// matching cell for binary search without retaining the grid or its index.
enum Coordinates {
    Text(String),
    Rows(Vec<usize>),
}

pub struct FindReply {
    ticket: Arc<()>,
    key: Key,
    hits: Hits,
    coordinates: Coordinates,
    hidden_rows: usize,
}

impl FindReply {
    pub fn content(&self) -> ContentKey {
        match self.key {
            Key::Source(binding) => ContentKey::Session(binding.snapshot()),
            Key::Table(surface, _) => surface.content,
        }
    }

    pub fn hits(&self) -> &Hits {
        &self.hits
    }

    pub fn hidden_rows(&self) -> usize {
        self.hidden_rows
    }

    pub fn matches(&self, find: &Find, live: &Capture) -> bool {
        find.ticket
            .as_ref()
            .is_some_and(|ticket| Arc::ptr_eq(ticket, &self.ticket))
            && self.key.same(live.key)
    }

    /// Consume automatic selection once. An older delivery cannot spend a
    /// newer request's guard. Query extensions keep the original start.
    /// Capture immediately before selection and apply the step synchronously.
    pub fn automatic(&self, find: &mut Find, live: &Capture) -> Result<Option<Step>, Rejection> {
        if !self.matches(find, live) {
            return Err(Rejection::Stale);
        }
        let unchanged = match (find.automatic.take(), &live.guard) {
            (Some(Guard::Source(a)), Guard::Source(b)) => Arc::ptr_eq(&a, b),
            (Some(Guard::Table(a)), Guard::Table(b)) => a == *b,
            (None, _) => return Ok(None),
            _ => false,
        };
        if !unchanged {
            find.interrupt();
            return Ok(None);
        }
        let (_, origin) = find.origin.as_ref().ok_or(Rejection::Stale)?;
        self.lookup(origin, Direction::Next, find.wrap, true)
    }

    /// A user step takes precedence over automatic selection. The next
    /// query will sample the selection left by the checked jump.
    pub fn manual(
        &self,
        find: &mut Find,
        live: &Capture,
        direction: Direction,
    ) -> Result<Option<Step>, Rejection> {
        if !self.matches(find, live) {
            return Err(Rejection::Stale);
        }
        find.interrupt();
        self.step(&live.position, direction, find.wrap)
    }

    /// Pure lookup in the captured order, without a pane or episode.
    pub fn step(
        &self,
        from: &Position,
        direction: Direction,
        wrap: bool,
    ) -> Result<Option<Step>, Rejection> {
        self.lookup(from, direction, wrap, false)
    }

    pub fn current(&self, from: &Position) -> Result<Option<usize>, Rejection> {
        let Some(step) = self.lookup(from, Direction::Next, false, true)? else {
            return Ok(None);
        };
        let selected = match (from, step.hit, &self.coordinates) {
            (Position::Text(selection), Hit::Text(range), _) => *selection == range,
            (Position::Cell(Some((row, column))), Hit::Cell(_, col), Coordinates::Rows(rows)) => {
                rows[step.index] == *row && col == *column
            }
            _ => false,
        };
        Ok(selected.then_some(step.index))
    }

    fn lookup(
        &self,
        from: &Position,
        direction: Direction,
        wrap: bool,
        origin: bool,
    ) -> Result<Option<Step>, Rejection> {
        let next = direction == Direction::Next;
        let (len, boundary) = match (&self.hits, &self.coordinates, from) {
            (Hits::Text(ranges), Coordinates::Text(text), Position::Text(selection)) => {
                if text.get(selection.clone()).is_none() {
                    return Err(Rejection::InvalidRange);
                }
                let at = if next && !origin {
                    selection.end
                } else {
                    selection.start
                };
                (
                    ranges.len(),
                    ranges.partition_point(|r| if next { r.start < at } else { r.end <= at }),
                )
            }
            (Hits::Cells(cells), Coordinates::Rows(rows), Position::Cell(active)) => {
                let boundary = match active {
                    None if next => 0,
                    None => cells.len(),
                    Some((row, col)) => {
                        let start = rows.partition_point(|r| r < row);
                        let end = rows.partition_point(|r| r <= row);
                        start
                            + cells[start..end]
                                .partition_point(|(_, c)| c < col || (next && !origin && c == col))
                    }
                };
                (cells.len(), boundary)
            }
            _ => return Err(Rejection::InvalidRange),
        };
        let candidate = if next {
            (boundary < len).then_some(boundary)
        } else {
            boundary.checked_sub(1)
        };
        let index = match candidate {
            Some(index) => index,
            None if wrap && len > 0 => {
                if next {
                    0
                } else {
                    len - 1
                }
            }
            None => return Ok(None),
        };
        let hit = match &self.hits {
            Hits::Text(ranges) => Hit::Text(ranges[index].clone()),
            Hits::Cells(cells) => Hit::Cell(cells[index].0, cells[index].1),
        };
        Ok(Some(Step {
            hit,
            index,
            wrapped: candidate.is_none(),
        }))
    }

    pub fn jump_source(
        &self,
        find: &Find,
        presenter: &mut Presenter,
        hit: &Hit,
    ) -> Result<(), Rejection> {
        let source = presenter.source_capture().ok_or(Rejection::Stale)?;
        if !self.matches(find, &source.find_capture()?) {
            return Err(Rejection::Stale);
        }
        presenter.reveal_find(&source, hit)
    }

    pub fn jump_table<S: DerefMut<Target = TablePane>>(
        &self,
        find: &Find,
        grid: &mut GridState<'_, S>,
        hit: &Hit,
    ) -> Result<(), Rejection> {
        if !self.matches(find, &grid.find_capture()) {
            return Err(Rejection::Stale);
        }
        grid.reveal_find(hit)
    }
}

impl Presenter {
    pub(crate) fn reveal_find(
        &mut self,
        source: &SourceCapture,
        hit: &Hit,
    ) -> Result<(), Rejection> {
        if source.is_marked() {
            return Err(Rejection::Stale);
        }
        let Hit::Text(range) = hit else {
            return Err(Rejection::InvalidRange);
        };
        if range.is_empty() {
            return Err(Rejection::InvalidRange);
        }
        let editor = self.checked_editor(source)?;
        let anchor = |byte| Anchor {
            byte,
            affinity: Affinity::After,
        };
        editor.pane.source.select(
            &editor.session.actions,
            Selection {
                anchor: anchor(range.start),
                head: anchor(range.end),
            },
        )?;
        editor.pane.refresh_target();
        Ok(())
    }
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    pub(crate) fn reveal_find(&mut self, hit: &Hit) -> Result<(), Rejection> {
        let Hit::Cell(record, column) = *hit else {
            return Err(Rejection::InvalidRange);
        };
        if self.display_row(record).is_none()
            || self
                .index()
                .field_range(record, column)
                .map_err(|_| Rejection::InvalidRange)?
                .is_none()
        {
            return Err(Rejection::InvalidRange);
        }
        self.set_selected(Some((record, column)));
        self.reveal_selected();
        Ok(())
    }
}
