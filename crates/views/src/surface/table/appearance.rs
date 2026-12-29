//! View-only appearance and source-order number analysis.
use super::{
    GridState, IndexKey, TableError, TableIndex, TablePane, TableState, index::Offsets, value,
};
use crate::table_style::{ColumnScan, Scale, Style};
use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, OnceLock, Weak},
};

impl TablePane {
    pub fn style(&self) -> &Style {
        &self.style
    }
    pub fn set_style(&mut self, style: Style) {
        self.style = style;
    }
    pub fn total(&self) -> bool {
        self.total_row
    }
    pub fn set_total(&mut self, enabled: bool) {
        if enabled != self.total_row {
            self.total_row = enabled;
            self.numeric = None;
        }
    }
}

type Scales = Arc<[Option<Scale>]>;
pub(super) struct Cache {
    key: IndexKey,
    result: Arc<OnceLock<Scales>>,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    pub fn style(&self) -> &Style {
        self.state.style()
    }
    pub fn total(&self) -> bool {
        self.state.total()
    }
    pub fn layout_pins(&self) -> usize {
        self.requested_pins().max(usize::from(
            self.state.pinned_preview
                && self.index.columns() > 1
                && self
                    .state
                    .preview_mount
                    .as_ref()
                    .is_none_or(|mount| mount.strong_count() > 0),
        ))
    }

    pub fn visible_total(&self) -> bool {
        self.total()
            && self.order().is_none()
            && self.index.state() == TableState::Complete
            && self.index.records() > usize::from(self.header())
    }

    /// Only the currently mounted consumer of this scan should invalidate.
    pub fn owns_scan(&self, scan: &NumericScan) -> bool {
        self.state.numeric.as_ref().is_some_and(|c| {
            c.key == self.index_key() && scan.result.ptr_eq(&Arc::downgrade(&c.result))
        })
    }

    pub fn numeric_scales(&self) -> Option<Scales> {
        self.state
            .numeric
            .as_ref()
            .filter(|cache| cache.key == self.index_key())?
            .result
            .get()
            .cloned()
    }
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    // Appearance must not invalidate an in-flight order request.
    pub fn set_style(&mut self, style: Style) {
        self.state.set_style(style);
    }
    pub fn set_total(&mut self, enabled: bool) {
        self.state.set_total(enabled);
    }

    /// Keep this token on the mounted grid. Dropping the scene immediately
    /// retires any preview, even when the pane is already in a background tab.
    pub fn mount_preview(&mut self) -> Arc<()> {
        let mount = Arc::new(());
        self.state.preview_mount = Some(Arc::downgrade(&mount));
        self.state.pinned_preview = false;
        mount
    }

    pub fn set_pinned_preview(&mut self, enabled: bool) {
        self.state.pinned_preview =
            enabled && self.requested_pins() == 0 && self.index.columns() > 1;
    }

    /// Take one job per source revision and header/total choice. Projection
    /// changes never alter the source population used for scales.
    pub fn start_numeric_scan(&mut self) -> Option<NumericScan> {
        let key = self.index_key();
        if self.index.state() != TableState::Complete
            || self.state.numeric.as_ref().is_some_and(|c| c.key == key)
        {
            return None;
        }
        let cache = Cache {
            key,
            result: Arc::default(),
        };
        let job = NumericScan {
            key,
            bytes: Arc::clone(&self.index.bytes),
            offsets: self.index.offsets.clone(),
            rows: usize::from(self.header())
                ..self
                    .index
                    .records()
                    .saturating_sub(usize::from(self.total())),
            result: Arc::downgrade(&cache.result),
        };
        self.state.numeric = Some(cache);
        Some(job)
    }
}

/// A worker holds only the bounded source snapshot and a weak delivery slot.
pub struct NumericScan {
    key: IndexKey,
    bytes: Arc<[u8]>,
    offsets: Arc<Offsets>,
    rows: std::ops::Range<usize>,
    result: Weak<OnceLock<Scales>>,
}

impl NumericScan {
    pub fn run(&self) -> Result<(), TableError> {
        let index = TableIndex {
            key: self.key,
            bytes: std::borrow::Cow::Borrowed(&self.bytes),
            offsets: self.offsets.clone(),
        };
        let mut columns = Vec::new();
        columns.resize_with(index.columns(), ColumnScan::default);
        let mut fields = Vec::new();
        for row in self.rows.clone() {
            if self.result.strong_count() == 0 {
                return Err(TableError::Stale);
            }
            let (body, at) = index.record(row, &mut fields)?;
            for (scan, field) in columns.iter_mut().zip(&fields) {
                let bytes = value(body, at, field, self.key.dialect).map_err(TableError::Field)?;
                scan.push(
                    std::str::from_utf8(&bytes).expect("validated table with ASCII separators"),
                );
            }
        }
        let scales = columns.into_iter().map(ColumnScan::finish).collect();
        self.result
            .upgrade()
            .ok_or(TableError::Stale)?
            .set(scales)
            .map_err(|_| TableError::Stale)
    }
}
