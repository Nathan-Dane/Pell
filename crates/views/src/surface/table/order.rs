use super::{
    Cell, GridState, IndexKey, SurfaceKey, TableError, TableIndex, TablePane, TableState,
    index::Offsets,
};
use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Ascending,
    Descending,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub struct Order {
    pub sort: Option<(usize, Direction)>,
    /// Column and literal substring. An empty substring clears the filter.
    pub filter: Option<(usize, String)>,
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
    bytes: Box<[u8]>,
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
    order: Arc<Order>,
    records: Vec<usize>,
    rows: Vec<Option<usize>>,
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    /// Start a replacement, retiring any previous request. Keep the current
    /// frame usable until the worker returns.
    pub fn start_order(&mut self, mut order: Order) -> Result<OrderWork, TableError> {
        if self.index.state() != TableState::Complete {
            return Err(TableError::Incomplete);
        }
        order.filter = order.filter.filter(|(_, text)| !text.is_empty());
        if order.sort.is_some_and(|(c, _)| c >= self.index.columns())
            || order
                .filter
                .as_ref()
                .is_some_and(|(c, _)| *c >= self.index.columns())
        {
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
            bytes: self.index.bytes.into(),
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
        self.state.projection = reply.projection;
        self.state.reveal = true;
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

    pub fn moves_locked(&self) -> bool {
        self.index.state() != TableState::Complete
            || self.order_pending()
            || self.state.projection.is_some()
    }

    // Keep record zero's ordinary rank so switching headers requires no scan.
    pub fn display_rows(&self) -> usize {
        self.state.projection.as_ref().map_or_else(
            || self.index.records(),
            |p| p.records.len() + usize::from(self.state.header && p.rows.first() == Some(&None)),
        )
    }

    pub fn file_record(&self, row: usize) -> Option<usize> {
        let Some(p) = &self.state.projection else {
            return (row < self.index.records()).then_some(row);
        };
        if self.state.header && row == 0 {
            return (!p.rows.is_empty()).then_some(0);
        }
        let shifted = self.state.header && p.rows.first()?.is_none_or(|rank| row <= rank);
        p.records.get(row - usize::from(shifted)).copied()
    }

    pub fn display_row(&self, record: usize) -> Option<usize> {
        let Some(p) = &self.state.projection else {
            return (record < self.index.records()).then_some(record);
        };
        p.display_row(record, self.state.header)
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
            bytes: &self.bytes,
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
        let mut keys = BinaryHeap::new();
        for record in 0..index.records() {
            check()?;
            let (body, at) = index.record(record, &mut fields)?;
            let lower = |column: usize| -> Result<String, TableError> {
                Ok(
                    Cell::decode(body, at, fields.get(column), index.key.dialect)?
                        .value
                        .to_lowercase(),
                )
            };
            if let Some((column, text)) = &filter
                && !lower(*column)?.contains(text)
            {
                continue;
            }
            if let Some((column, direction)) = order.sort {
                keys.push((
                    SortKey {
                        value: lower(column)?,
                        direction,
                    },
                    Reverse(record),
                ));
            } else {
                records.push(record);
            }
        }
        // A heap lets a superseded sort stop between records in both passes.
        // Equal keys always pop in file order, including for descending sorts.
        while let Some((_, Reverse(record))) = keys.pop() {
            check()?;
            records.push(record);
        }
        let mut rows = vec![None; index.records()];
        for (row, &record) in records.iter().enumerate() {
            check()?;
            rows[record] = Some(row);
        }
        Ok(Self {
            order,
            records,
            rows,
        })
    }
}

struct SortKey {
    value: String,
    direction: Direction,
}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> Ordering {
        use Direction::*;
        // BinaryHeap pops the greatest key first.
        match (self.direction, other.direction) {
            (Ascending, Ascending) => natural(&other.value, &self.value),
            (Descending, Descending) => natural(&self.value, &other.value),
            (Ascending, Descending) => Ordering::Less,
            (Descending, Ascending) => Ordering::Greater,
        }
    }
}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for SortKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for SortKey {}

/// Unicode lowercase, then byte order with unsigned ASCII digit runs.
/// No locale tailoring, normalization, accent folding or numeric overflow.
/// Leading zeros compare equal. The record number breaks ties.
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
