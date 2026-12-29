pub const STYLES: &str = "Styles";
pub const TITLE: &str = "Table styles";
pub const UPDATING: &str = "Updating table styles";
pub const TABLE: &str = "Table";
pub const HEADER: &str = "Header";
pub const ROWS: &str = "Rows";
pub const LINES: &str = "Lines";
pub const PINNED: &str = "Pinned";
pub const TOTAL: &str = "Total";
pub const YOURS: &str = "Yours";
pub const SIMPLE: &str = "Simple";
pub const FILLED: &str = "Filled";
pub const EDITED: &str = "Edited";
pub const CUSTOM: &str = "Custom";
pub const ALL: &str = "All tables";
pub const FILE: &str = "This file";
pub const INHERITED: &str = "Built-in default";
pub const DEFAULT: &str = "Set default";
pub const DEFAULT_FOR: &str = "Set as default for";
pub const INHERIT: &str = "Use inherited style";
pub const CLEAR_TYPE: &str = "Clear type default";
pub const CLEAR_ALL: &str = "Clear default for all tables";
pub const RESET: &str = "Discard changes";
pub const DONE: &str = "Done";
pub const UNDO: &str = "Undo";
pub const SAVE: &str = "Save";
pub const UPDATE: &str = "Save in every file using this style";
pub const NEW: &str = "Save as new style";
pub const RENAME: &str = "Rename";
pub const DUPLICATE: &str = "Duplicate";
pub const DELETE: &str = "Delete";
pub const EDIT: &str = "Edit";
pub const OPTIONS: &str = "Options";
pub const NAME: &str = "Style name";
pub const CANCEL: &str = "Cancel";
pub const PREVIOUS: &str = "Previous";
pub const NEXT: &str = "Next";
pub const PREVIEW: &str = "Preview on the first column";
pub const TOTAL_ROW: &str = "Last row is a total";
pub const NO_HEADER: &str = "This table has no header row.";
pub const NO_PINS: &str = "This table has no pinned columns.";
pub const NO_TOTAL: &str = "This table has no total row.";
pub const COMPACT: &str = "Compact";
pub const NORMAL: &str = "Normal";
pub const SPACE: &str = "Spacing";
pub const FONT: &str = "Font";
pub const TEXT: &str = "Text";
pub const NUMBERS: &str = "Numbers";
pub const LINK_ROW: &str = "Same as text";
pub const LINK_HEAD: &str = "Same as header";
pub const SIZE: &str = "Size";
pub const LESS: &str = "Decrease size";
pub const MORE: &str = "Increase size";
pub const LINK: &str = "Link";
pub const STYLE: &str = "Style";
pub const BOLD: &str = "Bold";
pub const ITALIC: &str = "Italic";
pub const UNDERLINE: &str = "Underline";
pub const APPLY: &str = "Apply";
pub const RETRY: &str = "Reload styles";
pub const REOPEN: &str = "Style not saved. Reopen Styles to reload.";
pub const FAIL: &str = "Could not access saved styles.";
pub const STALE: &str = "Styles changed elsewhere. Reload before editing.";
pub const TAKEN: &str = "That style name is already in use.";
pub const INVALID: &str = "Check the style name or appearance. Use up to 24 characters.";
pub const CUSTOM_FONT: &str = "Font family";
pub const MY_STYLE: &str = "My style";
pub const CHOICE: &str = "Choice";
pub const PARTS: &str = "Styles and parts";
pub const SURFACE: (&str, &[&str]) = ("Surface", &["None", "Pale", "Raised"]);
pub const PIECES: (&str, &[&str]) = (
    "Pieces",
    &[
        "In one piece",
        "Separate header",
        "Separate rows",
        "Separate cells",
    ],
);
pub const CORNERS: (&str, &[&str]) = ("Corners", &["Square", "Soft", "Round", "Large"]);
pub const HEAD_FILL: (&str, &[&str]) = ("Header fill", &["None", "Light", "Medium", "Dark"]);
pub const HEAD_LINE: (&str, &[&str]) = (
    "Line below",
    &["None", "Thin", "Thick", "Double", "One for each column"],
);
pub const FILL: (&str, &[&str]) = (
    "Row fill",
    &["None", "Every other row", "All rows", "Every other column"],
);
pub const FILL_SHADE: (&str, &[&str]) = ("Row shade", &["Light", "Medium"]);
pub const ROWS_LINE: (&str, &[&str]) = ("Between rows", &["None", "Every row", "Every fifth row"]);
const _: () = assert!(ROWS_LINE.1.len() == crate::table_style::RowLines::ALL.len());
pub const COLS_LINE: (&str, &[&str]) =
    ("Between columns", &["None", "After pinned", "Every column"]);
pub const PATTERN: (&str, &[&str]) = ("Line style", &["Solid", "Dashed", "Dotted"]);
pub const LINE_SHADE: (&str, &[&str]) = ("Line shade", &["Light", "Dark"]);
pub const EDGE: (&str, &[&str]) = ("Outline", &["None", "Top", "Top and bottom", "All around"]);
pub const STROKE: (&str, &[&str]) = ("Outline weight", &["Thin", "Thick", "Double"]);
pub const ACCENT: (&str, &[&str]) = ("Fill", &["None", "Lighter", "As the header"]);
pub const TOTAL_LINE: (&str, &[&str]) = ("Line above", &["None", "Thin", "Double"]);
pub const MARKS: (&str, &[&str]) = ("Number style", &["Plain", "Bars", "Heat map"]);
pub const PLACES: (&str, &[&str]) = ("Decimals", &["Auto", "0", "1", "2", "3", "4"]);
pub const FONTS: (&str, &[&str]) = ("Font", &["Sans", "Serif", "Mono", "Rounded"]);
pub const WEIGHT: (&str, &[&str]) = ("Weight", &["Light", "Regular", "Bold", "Heavy"]);
pub const CASE: (&str, &[&str]) = ("Case", &["As typed", "Upper", "Lower"]);
pub const INK: (&str, &[&str]) = (
    "Colour",
    &[
        "Normal", "Quiet", "Blue", "Purple", "Red", "Orange", "Gold", "Green",
    ],
);
pub const ALIGN: (&str, &[&str]) = ("Alignment", &["Left", "Centre", "Right", "Column"]);
pub fn edited(name: &str) -> String {
    format!("{name}, edited")
}
pub fn options(name: &str) -> String {
    format!("Options for {name}")
}
pub const SPACING_FAILED: &str = "Could not change table spacing.";
pub fn choice(role: Option<crate::table_style::Role>, group: &str, value: &str) -> String {
    use crate::table_style::Role;
    let section = match role {
        Some(Role::Row) => TEXT,
        Some(Role::Number) => NUMBERS,
        Some(Role::Pinned) => PINNED,
        Some(Role::Total) => TOTAL,
        Some(Role::Header) => HEADER,
        None => return format!("{group}, {value}"),
    };
    format!("{section}, {group}, {value}")
}
pub fn duplicate(name: &str) -> String {
    format!("{} copy", name.chars().take(19).collect::<String>())
}
pub fn error(failure: crate::presentation::styles::Failure) -> &'static str {
    use crate::presentation::styles::Failure::*;
    match failure {
        NameTaken => TAKEN,
        Invalid => INVALID,
        Stale => STALE,
        Unavailable => FAIL,
        Spacing => SPACING_FAILED,
        Reopen => REOPEN,
    }
}
pub const EDIT_SUFFIX: &str = ", edited";
pub const NEW_SHORT: &str = "Save as new";

pub const SEARCH: &str = "Search";
pub const INSTALLED: &str = if cfg!(target_os = "macos") {
    "On this Mac"
} else {
    "Installed fonts"
};
pub const SAVE_STYLE: &str = "Save style";
pub const SHADE: &str = "Shade";
pub const MIXED: &str = "Mixed";
pub const FEWER: &str = "Fewer decimals";
pub const MORE_PLACES: &str = "More decimals";
pub const AS_WRITTEN: &str = "Decimals as written";
pub const NO_NUMBERS: &str = "None in this table";
pub fn files(kind: &str) -> String {
    format!("{} files", kind.to_ascii_uppercase())
}
pub fn reset_set(label: &str) -> String {
    format!("Reset {}", label.to_lowercase())
}

pub fn tile_group(group: crate::table_style::TileGroup) -> &'static str {
    use crate::table_style::TileGroup::*;
    match group {
        Yours => YOURS,
        Simple => SIMPLE,
        Lines => LINES,
        Filled => FILLED,
    }
}
