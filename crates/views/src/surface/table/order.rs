use super::{
    Cell, GridState, IndexKey, SurfaceKey, TableError, TableIndex, TablePane, TableState,
    index::Offsets,
};
use std::{
    cmp::Ordering,
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Ascending,
    Descending,
}

#[derive(Clone, Default, Debug, Eq, PartialEq)]
pub struct Order {
    pub sort: Option<(usize, Direction)>,
    /// Column and literal substring. An empty substring clears the filter.
    pub filter: Option<(usize, String)>,
}

impl Order {
    pub(super) fn fits(&self, columns: usize) -> bool {
        self.sort.is_none_or(|(c, _)| c < columns)
            && self.filter.as_ref().is_none_or(|(c, _)| *c < columns)
    }
}

pub(super) struct Pending {
    token: Arc<()>,
    order: Arc<Order>,
}

/// A pane has at most one running projection and one replaceable request.
/// Closing the slot under the same lock as submission avoids losing a request
/// as the worker exits. No projection work runs under the lock.
pub struct OrderRunner(Arc<Mutex<Slot>>);

pub(super) struct Slot {
    next: Option<OrderWork>,
    closed: bool,
}

impl OrderRunner {
    pub fn run(self) -> Result<OrderReply, TableError> {
        let mut result = Err(TableError::Stale);
        loop {
            let work = {
                let mut slot = self.0.lock().expect("order slot");
                let Some(work) = slot.next.take() else {
                    slot.closed = true;
                    return result;
                };
                work
            };
            result = work.run(|| false);
        }
    }
}

/// Own the bounded input so the pane can continue accepting input during work.
pub struct OrderWork {
    token: Weak<()>,
    surface: SurfaceKey,
    key: IndexKey,
    bytes: Arc<[u8]>,
    offsets: Arc<Offsets>,
    order: Arc<Order>,
}

pub struct OrderReply {
    token: Weak<()>,
    pub(crate) surface: SurfaceKey,
    key: IndexKey,
    projection: Option<Projection>,
}

pub(super) struct Projection {
    pub(super) order: Arc<Order>,
    pub(super) records: Arc<Vec<usize>>,
    pub(super) rows: Vec<Option<usize>>,
    pub(super) stale: Stale,
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    /// Start a replacement, retiring any previous request. Keep the current
    /// frame usable until the worker returns.
    pub fn start_order(&mut self, mut order: Order) -> Result<OrderWork, TableError> {
        if self.index.state() != TableState::Complete {
            return Err(TableError::Incomplete);
        }
        order.filter = order.filter.filter(|(_, text)| !text.is_empty());
        if !order.fits(self.index.columns()) {
            return Err(TableError::InvalidColumn);
        }
        if order
            .filter
            .as_ref()
            .is_some_and(|(_, text)| text.len() > pell_actions::EDITABLE_LIMIT)
        {
            return Err(TableError::TooLarge);
        }
        let token = Arc::new(());
        let order = Arc::new(order);
        let work = OrderWork {
            token: Arc::downgrade(&token),
            surface: self.surface,
            key: self.index.key,
            bytes: Arc::clone(&self.index.bytes),
            offsets: self.index.offsets.clone(),
            order: order.clone(),
        };
        self.state.pending = Some(Pending { token, order });
        Ok(work)
    }

    /// Spawn only the returned runner. A live runner takes the latest replacement.
    pub fn queue_order(&mut self, work: OrderWork) -> Option<OrderRunner> {
        if !self.current_order(work.surface, work.key, &work.token) {
            return None;
        }
        if let Some(runner) = self.state.runner.upgrade() {
            let mut slot = runner.lock().expect("order slot");
            if !slot.closed {
                slot.next = Some(work);
                return None;
            }
        }
        let runner = Arc::new(Mutex::new(Slot {
            next: Some(work),
            closed: false,
        }));
        self.state.runner = Arc::downgrade(&runner);
        Some(OrderRunner(runner))
    }

    fn current_order(&self, surface: SurfaceKey, key: IndexKey, token: &Weak<()>) -> bool {
        surface == self.surface
            && key == self.index.key
            && self
                .state
                .pending
                .as_ref()
                .is_some_and(|pending| token.ptr_eq(&Arc::downgrade(&pending.token)))
    }

    pub fn accept_order(&mut self, reply: OrderReply) -> Result<(), TableError> {
        if !self.current_order(reply.surface, reply.key, &reply.token) {
            return Err(TableError::Stale);
        }
        self.invalidate_frame();
        self.state.order_cleared = false;
        let sorted = reply
            .projection
            .as_ref()
            .is_some_and(|p| p.order.sort.is_some());
        self.state.projection = reply.projection;
        if sorted {
            self.state.cursor.position.record = 0;
            self.state.cursor.position.offset = 0.;
        }
        // Keep the selected file record, but don't scroll back to it after sorting.
        self.state.reveal = !sorted || self.display_rows() == 0;
        self.reconcile_selection();
        Ok(())
    }

    /// Immediately retire the current request without clearing the displayed order.
    /// For asynchronous cancellation, drop the work or reply instead so a newer
    /// request cannot be retired by an older callback.
    pub fn cancel_order(&mut self) {
        self.state.pending = None;
    }

    pub(super) fn reconcile_selection(&mut self) {
        if self
            .selected
            .is_none_or(|(record, _)| self.display_row(record).is_none())
        {
            let column = self
                .selected
                .map(|(_, column)| column)
                .or(self.state.empty_column.take())
                .unwrap_or(0);
            let first = usize::from(self.state.header && self.display_rows() > 1);
            self.set_selected(self.file_record(first).map(|id| (id, column)));
            if self.selected.is_none() {
                self.state.empty_column = Some(column);
            }
        }
    }
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    pub fn order(&self) -> Option<&Order> {
        self.state.projection.as_ref().map(|p| p.order.as_ref())
    }

    /// Cached during the checked rebuild. Toggling a heading never scans rows.
    pub fn sort_stale(&self) -> bool {
        self.state.projection.as_ref().is_some_and(|p| {
            p.order.sort.is_some()
                && match p.stale {
                    Stale::Current => false,
                    Stale::IncludingZero => !self.header(),
                    Stale::Data => true,
                }
        })
    }

    /// Next heading action for tooltips, accessible names and activation.
    /// None restores file order while keeping the filter.
    pub fn next_sort(&self, column: usize) -> Option<Direction> {
        let pending = self.pending_order();
        let sort = pending
            .or_else(|| self.order())
            .and_then(|order| order.sort);
        match sort.filter(|&(c, _)| c == column) {
            None => Some(Direction::Ascending),
            Some((_, current)) if pending.is_none() && self.sort_stale() => Some(current),
            Some((_, Direction::Ascending)) => Some(Direction::Descending),
            Some((_, Direction::Descending)) => None,
        }
    }

    pub fn order_pending(&self) -> bool {
        self.pending_order().is_some()
    }

    pub(crate) fn pending_order(&self) -> Option<&Order> {
        // The work moves its sole weak reference into the reply. Dropping
        // either releases only that request, even on failure or misdelivery.
        self.state
            .pending
            .as_ref()
            .filter(|pending| Arc::weak_count(&pending.token) != 0)
            .map(|pending| pending.order.as_ref())
    }

    pub fn edits_locked(&self) -> bool {
        self.index.state() != TableState::Complete
            || self.order_pending()
            || self.index.records() == 0
    }

    pub fn moves_locked(&self) -> bool {
        self.index.state() != TableState::Complete
            || self.order_pending()
            || self.state.projection.is_some()
    }

    fn mapped_records<'a, R>(
        &'a self,
        capture: impl FnOnce(&'a Arc<Vec<usize>>) -> R,
    ) -> DisplayRecords<R> {
        match &self.state.projection {
            None => DisplayRecords::Identity(self.index.records()),
            Some(p) => DisplayRecords::Projected {
                records: capture(&p.records),
                heading: match (self.state.header, p.rows.first()) {
                    (true, Some(Some(rank))) => Heading::Rank(*rank),
                    (true, Some(None)) => Heading::Filtered,
                    _ => Heading::Absent,
                },
            },
        }
    }
    pub(super) fn shared_records(&self) -> DisplayRecords<Arc<Vec<usize>>> {
        self.mapped_records(Arc::clone)
    }

    pub fn display_rows(&self) -> usize {
        self.mapped_records(Arc::as_ref).len()
    }
    pub fn file_record(&self, row: usize) -> Option<usize> {
        self.mapped_records(Arc::as_ref).file_record(row)
    }

    pub fn display_row(&self, record: usize) -> Option<usize> {
        let Some(p) = &self.state.projection else {
            return (record < self.index.records()).then_some(record);
        };
        p.display_row(record, self.state.header)
    }
}

/// A heading is either absent, filtered out of the ordinary ranks, or
/// temporarily moved from its saved rank to display row zero.
#[derive(Clone, Copy)]
pub(super) enum Heading {
    Absent,
    Filtered,
    Rank(usize),
}

pub(super) enum DisplayRecords<R> {
    Identity(usize),
    Projected { records: R, heading: Heading },
}
impl<R: Deref<Target = Vec<usize>>> DisplayRecords<R> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Identity(n) => *n,
            Self::Projected { records, heading } => {
                records.len() + usize::from(matches!(heading, Heading::Filtered))
            }
        }
    }
    pub(super) fn file_record(&self, row: usize) -> Option<usize> {
        match self {
            Self::Identity(n) => (row < *n).then_some(row),
            Self::Projected { records, heading } => {
                let shifted = match heading {
                    Heading::Absent => false,
                    _ if row == 0 => return Some(0),
                    Heading::Filtered => true,
                    Heading::Rank(rank) => row <= *rank,
                };
                records.get(row - usize::from(shifted)).copied()
            }
        }
    }
}

impl Projection {
    pub(super) fn display_row(&self, record: usize, header: bool) -> Option<usize> {
        let rank = *self.rows.get(record)?;
        if header && record == 0 {
            return Some(0);
        }
        let row = rank?;
        let shifted = header && self.rows[0].is_none_or(|first| row < first);
        Some(row + usize::from(shifted))
    }
}

impl OrderWork {
    /// Run off the paint path. Superseding a request also cancels it.
    pub fn run(self, canceled: impl Fn() -> bool) -> Result<OrderReply, TableError> {
        let check = || {
            if self.token.strong_count() == 0 || canceled() {
                Err(TableError::Stale)
            } else {
                Ok(())
            }
        };
        check()?;
        let index = TableIndex {
            key: self.key,
            bytes: std::borrow::Cow::Borrowed(&self.bytes),
            offsets: self.offsets,
        };
        let projection = if *self.order == Order::default() {
            None
        } else {
            Some(Projection::build(index, self.order, check)?)
        };
        check()?;
        Ok(OrderReply {
            token: self.token,
            key: self.key,
            surface: self.surface,
            projection,
        })
    }
}

impl Projection {
    fn build(
        index: TableIndex<'_>,
        order: Arc<Order>,
        check: impl Fn() -> Result<(), TableError>,
    ) -> Result<Self, TableError> {
        let filter = order
            .filter
            .as_ref()
            .map(|(c, text)| (*c, text.to_lowercase()));
        let mut fields = Vec::new();
        let mut records = Vec::new();
        let mut keys = Vec::new();
        for record in 0..index.records() {
            check()?;
            let (body, at) = index.record(record, &mut fields)?;
            let lower = |column: usize| key_text(body, at, fields.get(column), index.key.dialect);
            if let Some((column, text)) = &filter
                && !lower(*column)?.contains(text)
            {
                continue;
            }
            if let Some((column, _)) = order.sort {
                keys.push((lower(column)?, record));
            } else {
                records.push(record);
            }
        }
        if let Some((_, direction)) = order.sort {
            records = sorted_records(&keys, direction, &check)?;
        }
        let mut rows = vec![None; index.records()];
        for (row, &record) in records.iter().enumerate() {
            check()?;
            rows[record] = Some(row);
        }
        Ok(Self {
            order,
            records: Arc::new(records),
            rows,
            stale: Stale::Current,
        })
    }
}

// Sort short runs, then merge indices so cancellation never waits for a
// full table sort. Equal keys always take the left (earlier file) record.
fn sorted_records(
    keys: &[(String, usize)],
    direction: Direction,
    check: impl Fn() -> Result<(), TableError>,
) -> Result<Vec<usize>, TableError> {
    const RUN: usize = 128;
    let compare = |a: usize, b: usize| ranked(&keys[a].0, &keys[b].0, direction);
    check()?;
    let mut order: Vec<_> = (0..keys.len()).collect();
    for run in order.chunks_mut(RUN) {
        check()?;
        run.sort_by(|&a, &b| compare(a, b));
    }
    let mut scratch = Vec::new();
    let mut width = RUN;
    while width < order.len() {
        scratch.clear();
        scratch.reserve(order.len());
        for pair in order.chunks(width * 2) {
            let (mut left, mut right) = pair.split_at(width.min(pair.len()));
            while let (Some(&a), Some(&b)) = (left.first(), right.first()) {
                if scratch.len().is_multiple_of(RUN) {
                    check()?;
                }
                if compare(a, b).is_gt() {
                    scratch.push(b);
                    right = &right[1..];
                } else {
                    scratch.push(a);
                    left = &left[1..];
                }
            }
            scratch.extend_from_slice(left);
            scratch.extend_from_slice(right);
        }
        std::mem::swap(&mut order, &mut scratch);
        width *= 2;
    }
    for block in order.chunks_mut(RUN) {
        check()?;
        for i in block {
            *i = keys[*i].1;
        }
    }
    Ok(order)
}

fn key_text(
    body: &[u8],
    at: u64,
    field: Option<&super::Field>,
    dialect: super::Dialect,
) -> Result<String, TableError> {
    Ok(Cell::decode(body, at, field, dialect)?.value.to_lowercase())
}

fn ranked(a: &str, b: &str, direction: Direction) -> Ordering {
    a.is_empty()
        .cmp(&b.is_empty())
        .then_with(|| match direction {
            Direction::Ascending => natural(a, b),
            Direction::Descending => natural(b, a),
        })
}

/// Record zero keeps its ordinary sort rank even when shown as the header.
pub(super) enum Stale {
    Current,
    IncludingZero,
    Data,
}

pub(super) struct SortCheck {
    records: Arc<Vec<usize>>,
    column: usize,
    direction: Direction,
}

impl Projection {
    pub(super) fn sort_check(&self) -> Option<SortCheck> {
        let (column, direction) = self.order.sort?;
        Some(SortCheck {
            records: self.records.clone(),
            column,
            direction,
        })
    }
}

impl SortCheck {
    /// Compare only retained ranks, without refiltering or reordering. A
    /// heading can be toggled later, so also compare across record zero.
    pub(super) fn run(
        &self,
        index: &TableIndex<'_>,
        canceled: impl Fn() -> bool,
    ) -> Result<Stale, TableError> {
        let mut fields = Vec::new();
        let mut previous = None;
        let mut zero = None;
        let mut stale = Stale::Current;
        for &record in self.records.iter() {
            if canceled() || record >= index.records() {
                return Err(TableError::Stale);
            }
            let (body, at) = index.record(record, &mut fields)?;
            let key = key_text(body, at, fields.get(self.column), index.key.dialect)?;
            let inverted = |a: &String| ranked(a, &key, self.direction).is_gt();
            if record == 0 {
                if previous.as_ref().is_some_and(inverted) {
                    stale = Stale::IncludingZero;
                }
                zero = Some(key);
            } else {
                if previous.as_ref().is_some_and(inverted) {
                    return Ok(Stale::Data);
                }
                if zero.take().as_ref().is_some_and(inverted) {
                    stale = Stale::IncludingZero;
                }
                previous = Some(key);
            }
        }
        Ok(stale)
    }
}

/// Unicode lowercase, then byte order with unsigned ASCII digit runs.
/// No locale tailoring, normalization, accent folding or numeric overflow.
/// Leading zeros compare equal.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (left, rest) = digits(a);
            a = rest;
            let (right, rest) = digits(b);
            b = rest;
            let order = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
            if order != Ordering::Equal {
                return order;
            }
        } else if x != y {
            return x.cmp(y);
        } else {
            a = &a[1..];
            b = &b[1..];
        }
    }
    a.len().cmp(&b.len())
}

fn digits(bytes: &[u8]) -> (&[u8], &[u8]) {
    let end = bytes
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(bytes.len());
    let (run, rest) = bytes.split_at(end);
    let zeros = run.iter().take_while(|&&b| b == b'0').count();
    (&run[zeros..], rest)
}

/// Distinct from a primary grid frame, even when both read the same bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectionKey(super::OpenId);

pub struct ReadWindow {
    pub key: ProjectionKey,
    inner: super::Window,
    display_rows: usize,
    header: bool,
}
impl ReadWindow {
    /// Size of the accepted projection including its header, before clipping.
    pub fn display_rows(&self) -> usize {
        self.display_rows
    }
    pub fn header(&self) -> bool {
        self.header
    }
    /// Absolute column in this window. Labels use the accepted header snapshot.
    pub fn label(&self, column: usize) -> Option<&super::ColumnLabel> {
        self.inner
            .labels
            .get(column.checked_sub(self.inner.columns.start)?)
    }
    pub fn file_record(&self, row: usize) -> Option<usize> {
        self.inner.file_record(row)
    }
    pub fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        self.inner.cell(row, column)
    }
    pub fn records(&self) -> std::ops::Range<usize> {
        self.inner.records.clone()
    }
    pub fn columns(&self) -> std::ops::Range<usize> {
        self.inner.columns.clone()
    }
}

/// An independent display order. The pending token belongs to this reader
/// alone. No document, selection or editing handle escapes to the consumer.
#[derive(Default)]
pub struct ReadProjection {
    pane: TablePane,
    accepted: Option<(SurfaceKey, IndexKey, ProjectionKey)>,
    pending_header: bool,
}

impl ReadProjection {
    pub fn start<S: Deref<Target = TablePane>>(
        &mut self,
        source: &GridState<'_, S>,
        order: Order,
    ) -> Result<OrderWork, TableError> {
        let work = source.reader(&mut self.pane).start_order(order)?;
        // The last accepted mapping remains readable until this token wins.
        self.pending_header = source.header();
        Ok(work)
    }
    /// Submit only the returned runner. Replacements share a single pending slot.
    pub fn queue<S: Deref<Target = TablePane>>(
        &mut self,
        source: &GridState<'_, S>,
        work: OrderWork,
    ) -> Option<OrderRunner> {
        source.reader(&mut self.pane).queue_order(work)
    }
    pub fn accept<S: Deref<Target = TablePane>>(
        &mut self,
        source: &GridState<'_, S>,
        reply: OrderReply,
    ) -> Result<(), TableError> {
        source.reader(&mut self.pane).accept_order(reply)?;
        self.pane.header = self.pending_header;
        self.accepted = Some((
            source.reader_surface(),
            source.index.key,
            ProjectionKey(super::OpenId::new()),
        ));
        Ok(())
    }
    pub fn visible<S: Deref<Target = TablePane>>(
        &self,
        source: &GridState<'_, S>,
        rows: std::ops::Range<usize>,
        columns: std::ops::Range<usize>,
    ) -> Result<ReadWindow, TableError> {
        let key = self.key(source).ok_or(TableError::Stale)?;
        let reader = source.reader(&self.pane);
        let inner = reader.visible(source.reader_surface(), rows, columns)?;
        Ok(ReadWindow {
            key,
            inner,
            display_rows: reader.display_rows(),
            header: reader.header(),
        })
    }
    pub fn key<S: Deref<Target = TablePane>>(
        &self,
        source: &GridState<'_, S>,
    ) -> Option<ProjectionKey> {
        let (surface, index, key) = self.accepted?;
        (surface == source.reader_surface() && index == source.index.key).then_some(key)
    }
}
impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    fn reader_surface(&self) -> SurfaceKey {
        // The reader snapshots its own header and order, independent of the
        // primary pane. A revision or binding change still retires its work.
        SurfaceKey {
            settings: 0,
            ..self.surface
        }
    }
    fn reader<T>(&self, state: T) -> GridState<'_, T> {
        GridState {
            surface: self.reader_surface(),
            state,
            index: TableIndex {
                key: self.index.key,
                bytes: self.index.bytes.clone(),
                offsets: self.index.offsets.clone(),
            },
        }
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use crate::presentation::gallery_table::{COMMA, synthetic};
    #[test]
    fn replacement_is_atomic_across_cancellation_and_header_changes() {
        let mut source = synthetic(b"Item,Group,Note\nA,keep,\nB,omit", COMMA).expect("fixture");
        source.set_header(true);
        let mut reader = ReadProjection::default();
        let filter = |value: &str| Order {
            sort: None,
            filter: Some((1, value.into())),
        };
        let first = reader
            .start(&source, filter("omit"))
            .expect("start")
            .run(|| false)
            .expect("run");
        reader.accept(&source, first).expect("accept");
        let key = reader.key(&source).expect("snapshot");
        source.set_header(false);
        let verify = |reader: &ReadProjection| {
            let w = reader
                .visible(&source, 1..2, 1..3)
                .expect("accepted window");
            assert_eq!(w.key, key);
            assert!(w.header());
            assert_eq!(w.display_rows(), 2);
            assert_eq!(w.file_record(1), Some(2));
            assert_eq!(w.label(1).expect("heading").accessible_name(), "Group");
            assert!(w.label(0).is_none() && w.label(3).is_none());
            assert_eq!(
                w.cell(1, 2).expect("sparse").kind,
                super::super::CellKind::Missing
            );
        };
        let work = reader.start(&source, filter("keep")).expect("replace");
        verify(&reader);
        assert!(matches!(work.run(|| true), Err(TableError::Stale)));
        verify(&reader);
        drop(reader.start(&source, Order::default()).expect("dropped"));
        verify(&reader);
        let invalid = Order {
            sort: Some((3, Direction::Ascending)),
            filter: None,
        };
        assert!(matches!(
            reader.start(&source, invalid),
            Err(TableError::InvalidColumn)
        ));
        verify(&reader);
        let reply = reader
            .start(&source, filter("keep"))
            .expect("retry")
            .run(|| false)
            .expect("success");
        verify(&reader);
        reader.accept(&source, reply).expect("commit");
        let w = reader.visible(&source, 0..10, 0..3).expect("new window");
        assert_ne!(w.key, key);
        assert!(!w.header());
        assert_eq!(w.display_rows(), 1);
        assert_eq!(w.file_record(0), Some(1));
        assert_eq!(w.label(1).expect("fallback").accessible_name(), "2");
    }

    #[test]
    fn reader_burst_shares_input_and_admits_only_latest_replacement() {
        let bytes = "a,b\n".repeat(5100);
        let source = synthetic(bytes.as_bytes(), COMMA).expect("fixture");
        let mut reader = ReadProjection::default();
        let first = reader.start(&source, Order::default()).expect("request");
        let runner = reader.queue(&source, first).expect("one worker");
        for i in 0..50 {
            let order = Order {
                sort: None,
                filter: Some((1, if i == 49 { "b" } else { "absent" }.into())),
            };
            let work = reader.start(&source, order).expect("start");
            assert!(Arc::ptr_eq(&work.bytes, &source.index.bytes));
            assert!(Arc::ptr_eq(&work.offsets, &source.index.offsets));
            assert!(reader.queue(&source, work).is_none());
        }
        let reply = runner.run().expect("last order");
        reader.accept(&source, reply).expect("accept");
        let w = reader
            .visible(&source, 2..usize::MAX, 0..2)
            .expect("bounded");
        assert_eq!(w.display_rows(), 5100);
        assert_eq!(w.records().start, 2);
        assert!(w.records().len() * w.columns().len() <= super::super::MAX_CELLS);
        assert_eq!(w.file_record(2), Some(2));
    }

    #[test]
    fn cancellable_runs_match_stable_natural_order_in_both_directions() {
        let keys: Vec<_> = (0..2051)
            .map(|i| {
                let value = match i % 5 {
                    0 => "".into(),
                    1 => "A02".into(),
                    _ => format!("A{}", i % 37),
                };
                (value, i * 2)
            })
            .collect();
        for direction in [Direction::Ascending, Direction::Descending] {
            let mut reference = keys.clone();
            reference.sort_by(|a, b| ranked(&a.0, &b.0, direction));
            let expected: Vec<_> = reference.iter().map(|x| x.1).collect();
            assert_eq!(
                sorted_records(&keys, direction, || Ok(())).expect("sort"),
                expected
            );
            let polls = std::cell::Cell::new(0);
            let result = sorted_records(&keys, direction, || {
                polls.set(polls.get() + 1);
                if polls.get() == 20 {
                    Err(TableError::Stale)
                } else {
                    Ok(())
                }
            });
            assert_eq!(result, Err(TableError::Stale));
            assert_eq!(polls.get(), 20);
        }
    }

    #[test]
    fn independent_filter_has_no_primary_side_effects_and_rejects_stale_work() {
        let mut grid = synthetic(
            b"Item,Group,Note\nA10,keep,one\nA1,omit,hidden\nA2,keep\nA3,keep,",
            COMMA,
        )
        .expect("sample");
        grid.set_header(true);
        grid.set_selected(Some((1, 2)));
        let order = |text: &str| Order {
            sort: Some((0, Direction::Ascending)),
            filter: Some((1, text.into())),
        };
        let primary = grid
            .start_order(order("keep"))
            .expect("primary")
            .run(|| false)
            .expect("sorted");
        grid.accept_order(primary).expect("primary reply");
        let mut reader = ReadProjection::default();
        let start = |r: &mut ReadProjection| {
            r.start(&grid, order("omit"))
                .expect("reader")
                .run(|| false)
                .expect("filtered")
        };
        let stale = start(&mut reader);
        let reply = start(&mut reader);
        assert_eq!(reader.accept(&grid, stale), Err(TableError::Stale));
        reader.accept(&grid, reply).expect("fresh");
        let w = reader
            .visible(&grid, 0..usize::MAX, 0..usize::MAX)
            .expect("window");
        assert_eq!(
            (w.file_record(0), w.file_record(1), w.file_record(2)),
            (Some(0), Some(2), None)
        );
        assert_eq!(grid.selected, Some((1, 2)));
        assert_eq!(
            (0..4).map(|i| grid.file_record(i)).collect::<Vec<_>>(),
            [Some(0), Some(3), Some(4), Some(1)]
        );
        let mut other = ReadProjection::default();
        let late = start(&mut other);
        let clear = grid
            .start_order(Order::default())
            .expect("clear")
            .run(|| false)
            .expect("primary");
        grid.accept_order(clear).expect("accept");
        assert_eq!(reader.key(&grid), Some(w.key));
        other
            .accept(&grid, late)
            .expect("independent of primary sort");
        assert_ne!(other.key(&grid), Some(w.key));
        let late = other
            .start(&grid, order("omit"))
            .expect("pending")
            .run(|| false)
            .expect("work");
        grid.surface.generation += 1;
        assert_eq!(other.accept(&grid, late), Err(TableError::Stale));
        assert!(matches!(
            reader.visible(&grid, 0..1, 0..1),
            Err(TableError::Stale)
        ));
    }
}
