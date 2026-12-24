//! Synthetic table model. No file recognition, session or write access.
use crate::surface::{
    ContentKey, Display, SurfaceKey,
    table::{Dialect, GridState, TableError},
};
use pell_actions::OpenId;

pub const COMMA: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};

pub fn example() -> GridState<'static> {
    synthetic(
        b"City,Region,Notes\r\nRibe,South,\"First\nSecond\"\nOslo,\n\"York\"!,North,",
        COMMA,
    )
    .expect("valid synthetic table")
}

pub fn synthetic(bytes: &[u8], dialect: Dialect) -> Result<GridState<'_>, TableError> {
    let key = SurfaceKey {
        open: OpenId::new(),
        content: ContentKey::Custom(0),
        display: Display::Table,
        settings: 0,
        generation: 0,
    };
    GridState::new(key, 0, dialect, bytes)
}
