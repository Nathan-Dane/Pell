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
