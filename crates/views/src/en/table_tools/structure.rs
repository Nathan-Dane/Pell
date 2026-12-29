pub const ROW_NUMBERS: &str = "Row numbers";
pub const TITLE: &str = "Rows and columns";
pub const ABOVE: &str = "Add above";
pub const BELOW: &str = "Add below";
pub const LEFT: &str = "Add left";
pub const RIGHT: &str = "Add right";
pub const REMOVE_ROW: &str = "Delete row";
pub const REMOVE_COLUMN: &str = "Delete column";
pub const WIDTH: &str = "Width";
pub const FIT: &str = "Fit to content";
pub const RESET: &str = "Reset width";
pub const DECREASE: &str = "Decrease width";
pub const INCREASE: &str = "Increase width";
pub const HEADER: &str = "Header row";
pub const TOTAL_ROW: &str = "Total row";
pub const ONLY_ROW: &str = "Only row";
pub const ONLY_COLUMN: &str = "Only column";
pub const READ_ONLY: &str = "Read only";
pub const END: &str = "End of file";
pub const CHECKING: &str = "Checking…";
pub const KEPT: &str = "New row stays here until sorting or filtering changes.";
pub const EMPTY: &str = "Empty";
pub fn row(n: usize) -> String {
    format!("Row {n}")
}
pub fn sort_hint(label: &str, next: Option<crate::surface::table::Direction>) -> String {
    use crate::surface::table::Direction;
    match next {
        None => "Restore file order".into(),
        Some(Direction::Ascending) => format!("Sort {label} ascending"),
        Some(Direction::Descending) => format!("Sort {label} descending"),
    }
}

pub fn move_blocked(sorted: bool, filtered: bool) -> &'static str {
    match (sorted, filtered) {
        (true, true) => "Restore file order and clear the filter to move rows.",
        (true, false) => "Restore file order to move rows.",
        _ => "Clear the filter to move rows.",
    }
}

pub fn column(n: usize) -> String {
    format!("Column {}", n + 1)
}
pub fn anchor(n: usize, after: bool) -> String {
    let edge = if after { "After" } else { "Before" };
    format!("{edge} row {n}")
}
pub fn insertion(n: usize, name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(18).collect();
    if name.is_empty() {
        format!("Saves before row {n}")
    } else {
        format!("Saves before “{name}”, row {n}")
    }
}
pub fn amount(n: usize, hidden: usize, confirm: bool) -> String {
    if n == 0 {
        return EMPTY.into();
    }
    let unit = if n == 1 { "value" } else { "values" };
    let suffix = if hidden == 0 {
        String::new()
    } else {
        format!(", {hidden} hidden")
    };
    if confirm {
        format!("Delete {n} {unit}{suffix}?")
    } else {
        format!("{n} {unit}{suffix}")
    }
}

pub const CELL: &str = "Cell";
pub const CUT: &str = "Cut";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "Paste";
pub const RENAME: &str = "Rename";
pub const TABLE: &str = "Table";
pub const RESET_ALL: &str = "Reset all widths";
pub const MIN_WIDTH: &str = "Minimum width";
pub const MAX_WIDTH: &str = "Maximum width";
pub const CUT_KEY: &str = if cfg!(target_os = "macos") {
    "⌘X"
} else {
    "Ctrl+X"
};
pub const COPY_KEY: &str = if cfg!(target_os = "macos") {
    "⌘C"
} else {
    "Ctrl+C"
};
pub const PASTE_KEY: &str = if cfg!(target_os = "macos") {
    "⌘V"
} else {
    "Ctrl+V"
};
pub const CLEAR_KEY: &str = if cfg!(target_os = "macos") {
    "⌫"
} else {
    "Delete"
};
pub fn cells(n: usize) -> String {
    format!("{n} cells")
}
pub fn named_column(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
    format!("Column “{name}”")
}

pub const CLIP_FAILED: &str = "Could not transfer these cells. The table is unchanged.";
pub fn missing(rows: usize, columns: usize) -> String {
    let mut parts = Vec::new();
    if rows > 0 {
        parts.push(format!("{rows} row{}", if rows == 1 { "" } else { "s" }));
    }
    if columns > 0 {
        parts.push(format!(
            "{columns} column{}",
            if columns == 1 { "" } else { "s" }
        ));
    }
    format!("Not enough room. Add {}.", parts.join(" and "))
}
