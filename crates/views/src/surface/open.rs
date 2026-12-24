use super::Builtin;
use pell_actions::{
    EDITABLE_LIMIT,
    files::{Opening, TextCheck, UnsafeKind},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Raw {
    Unsafe(UnsafeKind),
    // A converted page or a confirmed binary format needs no further decoding.
    Bytes,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ContentReasons {
    pub raw: Option<Raw>,
    pub oversized: bool,
}

/// Only signature confirmation sees a capped prefix. Text safety needs every
/// byte of a complete opening, even beyond the first page of unsafe input.
pub(crate) fn first(opening: &Opening, formats: &[Builtin]) -> (Option<Builtin>, ContentReasons) {
    let bytes = &opening.window.bytes;
    let signature = formats.iter().copied().find(|entry| match entry {
        Builtin::Plain(_) | Builtin::Delimited(_) => false,
        #[cfg(test)]
        Builtin::Binary(binary) => binary.confirm(&bytes[..bytes.len().min(8192)], opening.len),
    });
    let raw = if signature.is_some() {
        Some(Raw::Bytes)
    } else {
        let mut check = TextCheck::default();
        check
            .push(bytes)
            .and_then(|()| {
                if opening.window.more {
                    Ok(())
                } else {
                    check.finish()
                }
            })
            .err()
            .map(|error| Raw::Unsafe(error.kind))
    };
    (
        signature,
        ContentReasons {
            raw,
            oversized: opening.len > EDITABLE_LIMIT as u64,
        },
    )
}

use super::{
    ContentKey, Display, DisplayReason, Shown,
    table::{Table, TableError},
};
use pell_format_tabular::{Evidence, Weakness, sample};

/// Only complete, safe native openings can supply a complete index.
pub(crate) fn settle(
    mut shown: Shown,
    opening: &Opening,
    pane: u64,
    content: ContentKey,
) -> Result<(Shown, Option<Box<Table>>), TableError> {
    let Some(Builtin::Delimited(defaults)) = shown.recognized else {
        return Ok((shown, None));
    };
    if opening.window.more {
        return Ok((shown, None));
    }
    let bytes = &opening.window.bytes;
    match sample(bytes, true, defaults) {
        Evidence::Confident(dialect) => {
            let table = Table::new(pane, content, bytes.clone(), dialect)?;
            shown.display = Display::Table;
            shown.offered = &[Display::Table, Display::Text];
            Ok((shown, Some(Box::new(table))))
        }
        Evidence::Weak(reason) => {
            if reason != Weakness::Empty {
                shown.offered = &[Display::Text, Display::Table];
            }
            shown.reason = Some(match reason {
                Weakness::Ambiguous => DisplayReason::Ambiguous,
                other => DisplayReason::Weak(other),
            });
            Ok((shown, None))
        }
    }
}
