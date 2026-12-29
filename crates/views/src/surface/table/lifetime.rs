use super::order::{Projection, SortCheck, Stale};
use super::{Dialect, GridState, IndexKey, TableError, TableIndex, TablePane, index::Offsets};
use crate::surface::{ContentKey, Display, SurfaceKey};
use pell_actions::{OpenId, SavedText};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

struct Ready {
    bytes: Arc<[u8]>,
    offsets: Arc<Offsets>,
}

impl Ready {
    fn index(&self, key: IndexKey) -> TableIndex<'_> {
        TableIndex {
            key,
            bytes: std::borrow::Cow::Borrowed(&self.bytes),
            offsets: self.offsets.clone(),
        }
    }
}

/// The open worker has the pane ticket and bytes before the workspace assigns
/// an OpenId. Only the live owner can project them into a particular tab.
pub(crate) struct Table {
    pane: u64,
    content: ContentKey,
    dialect: Dialect,
    ready: Option<Ready>,
    state: TablePane,
    changes: super::structure::Changes,
    current: Option<Request>,
    running: Arc<()>,
}

impl Table {
    pub(crate) fn new(
        pane: u64,
        content: ContentKey,
        bytes: Arc<[u8]>,
        dialect: Dialect,
    ) -> Result<Self, TableError> {
        let offsets = Offsets::build(dialect, &bytes, || false)?;
        Ok(Self {
            pane,
            content,
            dialect,
            state: TablePane::default(),
            changes: Default::default(),
            ready: Some(Ready {
                bytes,
                offsets: offsets.into(),
            }),
            current: None,
            running: Arc::new(()),
        })
    }

    /// The write probe and promotion verified exactly the same bytes.
    pub(crate) fn promote(&mut self, snapshot: pell_actions::Snapshot) {
        self.content = ContentKey::Session(snapshot);
    }

    fn key(&self, open: OpenId) -> IndexKey {
        IndexKey {
            open,
            pane: self.pane,
            content: self.content,
            dialect: self.dialect,
        }
    }

    // Both counters only advance over the pane lifetime, including rebuilds.
    pub(crate) fn settings(&self, zoom_epoch: u64) -> u64 {
        zoom_epoch
            .checked_add(self.state.epoch)
            .expect("settings exhausted")
    }

    fn index(ready: Option<&Ready>, surface: SurfaceKey, key: IndexKey) -> Option<TableIndex<'_>> {
        if surface.display != Display::Table || surface.content != key.content {
            return None;
        }
        Some(ready?.index(key))
    }

    pub(crate) fn grid(&self, surface: SurfaceKey) -> Option<GridState<'_, &TablePane>> {
        Some(GridState {
            surface,
            index: Self::index(self.ready.as_ref(), surface, self.key(surface.open))?,
            state: &self.state,
        })
    }

    pub(crate) fn grid_mut(
        &mut self,
        surface: SurfaceKey,
    ) -> Option<GridState<'_, &mut TablePane>> {
        Some(GridState {
            surface,
            index: Self::index(self.ready.as_ref(), surface, self.key(surface.open))?,
            state: &mut self.state,
        })
    }

    pub(crate) fn needs_source_mapping(&self) -> bool {
        self.state.follow_source
    }

    pub(crate) fn order_cleared(&self) -> bool {
        self.state.order_cleared
    }

    pub(crate) fn retain_source(&mut self, endpoints: (u64, u64)) -> bool {
        self.state.order_cleared = false;
        if self.ready.is_none() {
            self.state.source = Some(endpoints);
        }
        self.state.source.is_some()
    }

    pub(crate) fn source_range(&self) -> Result<Option<std::ops::Range<u64>>, TableError> {
        let Some((record, column)) = self.state.cursor.selected else {
            return Ok(None);
        };
        let Some(ready) = &self.ready else {
            return Ok(None);
        };
        ready
            .offsets
            .field_range(&ready.bytes, self.dialect, record, column)
    }

    pub(crate) fn remember_source(&mut self, endpoints: (u64, u64)) {
        self.state.source = Some(endpoints);
    }

    pub(crate) fn follow_source(&mut self, endpoints: (u64, u64)) -> Result<(), TableError> {
        let Some(ready) = &self.ready else {
            // A grid edit keeps its cursor unless Source chose a new target.
            // Repeated visits before delivery must not lose that choice.
            self.state.follow_source |= self.state.source.take() != Some(endpoints);
            return Ok(());
        };
        if self.state.source == Some(endpoints) {
            // Generated field endpoints preserve scroll. A mapped Source
            // caret still needs to be visible when returning to the grid.
            self.state.reveal |= self.state.cursor.decoded_offset.is_some();
            return Ok(());
        }
        let Some(caret) = ready
            .offsets
            .caret(&ready.bytes, self.dialect, endpoints.1)?
        else {
            // The head may be in an unfinished record beyond the index.
            // Keep the directed selection until a real grid choice replaces it.
            self.state.set_selected(None);
            self.state.follow_source = true;
            self.state.source = Some(endpoints);
            return Ok(());
        };
        let cell = caret.cell;
        if self.state.cursor.selected != Some(cell) {
            let mut row = cell.0;
            if let Some(order) = &self.state.projection {
                if let Some(display) = order.display_row(cell.0, self.state.header) {
                    row = display;
                } else {
                    self.state.projection = None;
                    self.state.empty_column = None;
                    self.state.order_cleared = true;
                }
            }
            self.state.set_selected(Some(cell));
            self.state.cursor.position = super::Position {
                record: row as u64,
                ..Default::default()
            };
        }
        self.state.follow_source = true;
        self.state.cursor.decoded_offset = Some(caret.decoded_offset);
        self.state.reveal = true;
        self.state.source = Some(endpoints);
        Ok(())
    }

    pub(crate) fn capture_move(&mut self) -> std::sync::Weak<()> {
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        self.state.movement = Some(token);
        request
    }

    pub(crate) fn cancel_move(&mut self) {
        self.state.movement = None;
    }

    pub(crate) fn move_input(&self) -> Result<MoveInput, pell_actions::Rejection> {
        let ready = self.ready.as_ref().ok_or(pell_actions::Rejection::Stale)?;
        Ok(MoveInput {
            bytes: ready.bytes.clone(),
            _slot: Slot::reserve(&self.running).ok_or(pell_actions::Rejection::Busy)?,
        })
    }

    pub(crate) fn dragged(&mut self, previous: IndexKey, from: usize, to: usize) {
        let current = self.key(previous.open);
        self.state.remap_drag(previous, current, from, to);
    }

    pub(crate) fn select_moved(&mut self, record: usize, column: usize) {
        self.state.follow_source = false;
        self.state.set_selected(Some((record, column)));
    }

    pub(crate) fn cancel_order(&mut self) {
        self.state.pending = None;
    }

    fn invalidate(&mut self, content: ContentKey, dialect: Dialect) {
        if (content, dialect) != (self.content, self.dialect) {
            self.current = None;
            self.ready = None;
            self.state.pinned_preview = false;
            self.state.numeric = None;
            self.state.source = None;
            self.cancel_order();
            self.cancel_move();
            self.state.projection = None;
            self.state.reveal = false;
            self.state.empty_column = None;
            self.state.order_cleared = false;
            if self.dialect != dialect {
                self.changes = Default::default();
                self.state.column_widths.clear();
                self.state.follow_source = false;
                self.state.cursor = Default::default();
            } else {
                self.state.cursor.decoded_offset = None;
            }
            self.content = content;
            self.dialect = dialect;
        }
    }

    pub(crate) fn edited_cells(
        &mut self,
        snapshot: pell_actions::Snapshot,
        edit: &pell_format_tabular::TableEdit,
        cell: (usize, usize),
    ) {
        self.changes.advance(&mut self.state, Some((edit, cell)));
        self.rebuild_after_change(snapshot);
    }

    pub(crate) fn history(
        &mut self,
        snapshot: pell_actions::Snapshot,
        command: pell_actions::HistoryCommand,
    ) {
        self.changes.travel(&mut self.state, command);
        self.rebuild_after_change(snapshot);
    }

    pub(crate) fn edited(&mut self, snapshot: pell_actions::Snapshot) {
        if self.content != ContentKey::Session(snapshot) {
            self.changes.advance(&mut self.state, None);
            self.rebuild_after_change(snapshot);
        }
    }

    fn rebuild_after_change(&mut self, snapshot: pell_actions::Snapshot) {
        let projection = self.state.projection.take();
        self.invalidate(ContentKey::Session(snapshot), self.dialect);
        self.state.projection = projection;
    }

    pub(crate) fn cancel(&mut self) {
        self.state.pinned_preview = false;
        self.state.reveal = false;
        self.cancel_order();
        self.cancel_move();
        self.current = None;
    }

    pub(crate) fn start(
        &mut self,
        surface: SurfaceKey,
        capture: impl FnOnce() -> Result<(SavedText, &'static [u8]), pell_actions::Rejection>,
    ) -> Result<Option<TableWork>, pell_actions::Rejection> {
        self.invalidate(surface.content, self.dialect);
        if surface.display != Display::Table
            || self.ready.is_some()
            || self
                .current
                .as_ref()
                .is_some_and(|request| Arc::strong_count(&request.token) > 1)
        {
            return Ok(None);
        }
        let slot = Slot::reserve(&self.running).ok_or(pell_actions::Rejection::Busy)?;
        let (text, prefix) = capture()?;
        let key = self.key(surface.open);
        let token = Arc::new(AtomicBool::new(false));
        self.current = Some(Request {
            key,
            token: token.clone(),
        });
        Ok(Some(TableWork {
            key,
            token,
            text,
            prefix,
            sort: self
                .state
                .projection
                .as_ref()
                .and_then(Projection::sort_check),
            _slot: slot,
        }))
    }

    pub(crate) fn accept(
        &mut self,
        surface: SurfaceKey,
        reply: TableReply,
        visible: bool,
    ) -> Accepted {
        self.invalidate(surface.content, self.dialect);
        let Some(current) = &self.current else {
            return Accepted::Dropped;
        };
        // A complete rebuild always replaces an empty index at record and
        // byte zero. No partial result may be appended or replayed.
        if self.ready.is_some()
            || reply.key != self.key(surface.open)
            || reply.key != current.key
            || !Arc::ptr_eq(&reply.token, &current.token)
        {
            return Accepted::Dropped;
        }
        self.current = None;
        match reply.result {
            Ok((ready, stale)) => {
                ready.offsets.clamp_cursor(&mut self.state.cursor);
                if self.state.projection.is_some() {
                    let index = ready.index(reply.key);
                    self.changes
                        .reconcile_order(&mut self.state, index.columns());
                    if let Some(projection) = &mut self.state.projection {
                        projection.stale = stale;
                    }
                    GridState {
                        surface,
                        index,
                        state: &mut self.state,
                    }
                    .reconcile_selection();
                }
                self.state.reveal = true;
                self.ready = Some(ready);
            }
            Err(error) => return Accepted::Failed(error),
        }
        if visible && surface.display == Display::Table {
            Accepted::Visible
        } else {
            Accepted::Hidden
        }
    }
}

// One allocation per request. A late reply keeps its own identity alive even
// if a canceled request is immediately replaced at the very same key.
struct Request {
    key: IndexKey,
    token: Arc<AtomicBool>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.token.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct MoveInput {
    pub(crate) bytes: Arc<[u8]>,
    _slot: Slot,
}

static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// The worker owns both reservations through return, including after close.
/// Completed replies waiting for delivery no longer occupy a worker.
struct Slot {
    _pane: Arc<()>,
}

impl Slot {
    fn reserve(pane: &Arc<()>) -> Option<Self> {
        if Arc::strong_count(pane) != 1 {
            return None;
        }
        RUNNING
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .ok()?;
        Some(Self {
            _pane: pane.clone(),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct TableWork {
    key: IndexKey,
    token: Arc<AtomicBool>,
    text: SavedText,
    prefix: &'static [u8],
    sort: Option<SortCheck>,
    _slot: Slot,
}

pub struct TableReply {
    key: IndexKey,
    token: Arc<AtomicBool>,
    result: Result<(Ready, Stale), TableError>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Accepted {
    Dropped,
    Hidden,
    Visible,
    Failed(TableError),
}

impl TableReply {
    pub(crate) fn open(&self) -> OpenId {
        self.key.open
    }
}

impl TableWork {
    /// Sorted rebuilds also compare full decoded keys. Schedule these off input.
    pub fn requires_background(&self) -> bool {
        self.sort.is_some()
    }

    pub fn execute(self) -> TableReply {
        let result = self.rebuild();
        TableReply {
            key: self.key,
            token: self.token,
            result,
        }
    }

    fn rebuild(&self) -> Result<(Ready, Stale), TableError> {
        let canceled = || self.token.load(Ordering::Relaxed);
        let text = self.text.content();
        let mut bytes = Vec::with_capacity(self.prefix.len() + text.len_bytes());
        bytes.extend_from_slice(self.prefix);
        for chunk in text
            .chunks(0..text.len_bytes())
            .map_err(|_| TableError::Stale)?
        {
            for part in chunk.as_bytes().chunks(pell_format_tabular::MAX_STEP_BYTES) {
                if canceled() {
                    return Err(TableError::Stale);
                }
                bytes.extend_from_slice(part);
            }
        }
        let offsets = Offsets::build(self.key.dialect, &bytes, canceled)?;
        let ready = Ready {
            bytes: bytes.into(),
            offsets: offsets.into(),
        };
        let stale = match &self.sort {
            Some(sort) => sort.run(&ready.index(self.key), canceled)?,
            None => Stale::Current,
        };
        Ok((ready, stale))
    }
}

#[cfg(test)]
mod tests {
    use super::super::TABLE_JOB_TEST;
    use super::*;
    use crate::presentation::gallery_table::COMMA;
    use pell_actions::Session;

    #[test]
    fn table_switch_dialect_change_resets_grid_coordinates() {
        let content = ContentKey::Custom(1);
        let mut table = Table::new(1, content, Arc::from(&b"a,b"[..]), COMMA).expect("table");
        table.state.set_selected(Some((0, 1)));
        table.state.cursor.position.x = 40.0;
        table.state.cursor.decoded_offset = Some(1);
        table.invalidate(
            content,
            Dialect {
                delimiter: b';',
                ..COMMA
            },
        );
        assert_eq!(table.state.cursor.selected, None);
        assert_eq!(table.state.cursor.position, Default::default());
        assert_eq!(table.state.cursor.decoded_offset, None);
    }

    #[test]
    fn dropping_unexecuted_work_releases_application_and_pane_slots() {
        let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
        let session = Session::new("a,b".into());
        let surface = SurfaceKey {
            open: OpenId::new(),
            display: Display::Table,
            settings: 0,
            generation: 1,
            content: ContentKey::Session(session.snapshot()),
        };
        let [mut first, mut second, mut third] = [1, 2, 3].map(|pane| {
            Table::new(
                pane,
                ContentKey::Custom(pane),
                Arc::from(&b"a,b"[..]),
                COMMA,
            )
            .expect("initial")
        });
        let start = |table: &mut Table| table.start(surface, || Ok((session.capture()?, b"")));
        let reserve = |table: &mut Table| start(table).expect("available slot").expect("work");
        let a = reserve(&mut first);
        let b = reserve(&mut second);
        assert!(matches!(
            start(&mut third),
            Err(pell_actions::Rejection::Busy)
        ));
        drop(a);
        let c = reserve(&mut third);
        assert!(matches!(
            start(&mut first),
            Err(pell_actions::Rejection::Busy)
        ));
        drop(b);
        let retry = reserve(&mut first);
        drop((c, retry));
        assert_eq!(RUNNING.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn returning_to_the_same_dialect_and_continuing_reject_retired_requests_in_any_order() {
        let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
        let session = Session::new("a,b\n1,2\n3,4".into());
        let mut surface = SurfaceKey {
            open: OpenId::new(),
            display: Display::Table,
            settings: 0,
            generation: 1,
            content: ContentKey::Session(session.snapshot()),
        };
        let alternative = Dialect {
            delimiter: b';',
            ..COMMA
        };
        for middle in [COMMA, alternative] {
            for order in [
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
            ] {
                let mut table = Table::new(1, ContentKey::Custom(1), Arc::from(&b"a,b"[..]), COMMA)
                    .expect("initial");
                let mut replies = [COMMA, middle, COMMA].map(|dialect| {
                    if table.dialect == dialect {
                        table.cancel();
                    }
                    table.invalidate(surface.content, dialect);
                    let work = table
                        .start(surface, || Ok((session.capture()?, b"")))
                        .expect("capture")
                        .expect("job");
                    let reply = work.execute();
                    assert_eq!(Arc::strong_count(&table.running), 1);
                    Some(reply)
                });
                let mut accepted = false;
                for which in order {
                    let result = table.accept(surface, replies[which].take().expect("reply"), true);
                    assert_eq!(
                        result,
                        if which == 2 {
                            Accepted::Visible
                        } else {
                            Accepted::Dropped
                        }
                    );
                    accepted |= which == 2;
                    assert_eq!(table.grid(surface).is_some(), accepted);
                }
                let ready = table.grid(surface).expect("ready");
                let window = ready.visible(surface, 0..10, 0..2).expect("frame");
                assert_eq!(
                    window
                        .cells
                        .iter()
                        .map(|c| c.value.as_str())
                        .collect::<Vec<_>>(),
                    ["a", "b", "1", "2", "3", "4"]
                );
                let key = ready.index_key();
                let offsets = ready.index.offsets.clone();
                surface.display = Display::Bytes;
                for _ in 0..3 {
                    surface.generation += 1;
                    assert!(table.grid(surface).is_none());
                    assert!(
                        table
                            .start(surface, || unreachable!())
                            .expect("no work")
                            .is_none()
                    );
                }
                surface.display = Display::Table;
                let returned = table.grid(surface).expect("same index");
                assert_eq!(returned.index_key(), key);
                assert!(Arc::ptr_eq(&offsets, &returned.index.offsets));
                assert!(
                    table
                        .start(surface, || unreachable!())
                        .expect("no work")
                        .is_none()
                );
            }
        }
    }
}
