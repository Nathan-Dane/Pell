//! Shared delimited table semantics.

mod clipboard;
mod edit;
mod encode;
mod evidence;
mod fields;
mod reorder;
mod scanner;

pub use clipboard::{TSV, parse_tsv};
pub use edit::{CellValue, TableEdit, edit_table};
pub use encode::{Unrepresentable, encode, replace};
pub use evidence::{Evidence, Weakness, sample};
pub use fields::{Field, FieldError, Form, decoded_offset, fields, value};
pub use reorder::{MoveError, RecordMove, move_record};
pub use scanner::{End, Limit, MAX_FIELDS, MAX_STEP_BYTES, Record, Scanner, Step};

/// ASCII field separator and optional quote, distinct from each other and CR/LF.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dialect {
    pub delimiter: u8,
    pub quote: Option<u8>,
}

/// Initial interpretation before inspecting the file or applying preferences.
#[derive(Debug, Eq, PartialEq)]
pub struct Delimited {
    pub format: pell_format_core::Format,
    pub delimiter: u8,
    pub quote: Option<u8>,
    /// Other separators eligible only on consistent multi-record evidence.
    pub alternates: &'static [u8],
}
