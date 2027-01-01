//! Native Find offers and short status labels.
use super::{OpenId, Screen, SurfaceKey};
use crate::{presentation::find::Hits, surface::Display};

pub const SHORTCUT: (&str, &str) = if cfg!(target_os = "macos") {
    ("⌘F", "Meta+F")
} else {
    ("Ctrl+F", "Control+F")
};

pub const QUERY: &str = "Find in this document";
pub const SEARCHING: &str = "Searching…";
pub const UNAVAILABLE: &str = "Find is unavailable in paged text and byte views.";
pub const TOO_SMALL: &str = "Make the window larger to use Find.";

pub fn target(screen: &Screen, open: OpenId) -> Option<SurfaceKey> {
    let key = match screen {
        Screen::Example(p) => p.surface_key(open)?,
        Screen::Inspection(i) => i.surface_key(open)?,
    };
    match (key.display, screen) {
        (Display::Text, Screen::Example(_)) | (Display::Table, _) => Some(key),
        _ => None,
    }
}

pub fn status(hits: &Hits, current: Option<usize>, hidden: usize) -> String {
    let (total, one, many) = match hits {
        Hits::Text(ranges) => (ranges.len(), "match", "matches"),
        Hits::Cells(cells) => (cells.len(), "cell", "cells"),
    };
    let unit = if total == 1 { one } else { many };
    let mut text = match (total, current) {
        (0, _) => "No matches".to_owned(),
        (_, Some(index)) if matches!(hits, Hits::Text(_)) => format!("{} of {total}", index + 1),
        (_, Some(index)) => format!("{} of {total} {unit}", index + 1),
        _ => format!("{total} {unit}"),
    };
    if hidden > 0 {
        let rows = if hidden == 1 { "row" } else { "rows" };
        text.push_str(&format!(" · {hidden} {rows} hidden by filter"));
    }
    text
}

#[test]
fn filtered_counts_include_hidden_rows_even_without_hits() {
    assert_eq!(
        status(&Hits::Cells(vec![]), None, 2),
        "No matches · 2 rows hidden by filter"
    );
    assert_eq!(
        status(&Hits::Cells(vec![(0, 0), (1, 0)]), Some(1), 1),
        "2 of 2 cells · 1 row hidden by filter"
    );
    let source = Hits::Text(vec![0..1, 2..3]);
    assert_eq!(status(&source, None, 0), "2 matches");
    assert_eq!(status(&source, Some(0), 0), "1 of 2");
}
