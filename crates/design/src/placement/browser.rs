//! The Files browser in logical pixels: its inset panel, the controls above the
//! tree and the parts of each row. Saved widths include a fixed offset
//! independent of the window inset.
use super::{
    GROUP, TOP, header,
    panels::{Bounds, MAX_WIDTH, MIN_WIDTH},
};

/// Added to the visible panel width to preserve the original saved widths.
pub const SAVED_WIDTH_OFFSET: f32 = 14.;
/// The width to save on reset, including [`SAVED_WIDTH_OFFSET`].
pub const DEFAULT_WIDTH: f32 = 266.;
/// One keyboard resize.
pub const RESIZE_STEP: f32 = 12.;
pub const PANEL_RADIUS: f32 = 12.;
/// Between the panel's edge and everything inside it.
pub const PANEL_PADDING: f32 = 8.;
/// Search and the tool beside it.
pub const TOOL_RADIUS: f32 = 7.;
/// Rows, their context controls and the location buttons.
pub const ROW_RADIUS: f32 = 8.;
/// Painted inside a focused row or button, so the viewport cannot clip it.
pub const FOCUS_INSIDE: f32 = 2.;
/// Painted outside the search field while its input has focus.
pub const SEARCH_FOCUS_OUTSIDE: f32 = 1.;
/// A row's own height.
pub const ROW_HEIGHT: f32 = 28.;
/// From one row to the next, including the gap after each row.
pub const ROW_PITCH: f32 = ROW_HEIGHT + ROW_GAP;
/// Between the search and whatever rests below it.
pub const SECTION_GAP: f32 = 8.;
/// Below the search, where more contrast rules off a scrolled list.
pub const SCROLL_RULE_TOP: f32 = 3.;

/// The least height of the line of text below the tree. Two lines of text fit.
pub const LINE_HEIGHT: f32 = 32.;
pub const LINE_TEXT: f32 = 16.;
/// Between the tree and that line. More contrast draws its rule at the top.
pub const LINE_GAP: f32 = 4.;
/// Beside its text and its action, and between them.
pub const LINE_START: f32 = 9.;
pub const LINE_END: f32 = 3.;
pub const LINE_SPACE: f32 = 7.;
pub const LINE_ACTION_HEIGHT: f32 = 26.;

/// Between controls that stand side by side.
const GAP: f32 = 2.;
const ROW_GAP: f32 = 1.;
/// The share of a row's face still in view when it begins to fade out.
const FADE_FROM: f32 = 0.75;
/// The opacity of the last sliver of a row at the panel's edge.
const EDGE_OPACITY: f32 = 0.55;
/// The space kept around a row brought into view, in row faces.
const CLEAR_ABOVE: f32 = 0.5;
const CLEAR_BELOW: f32 = 0.625;
const LOCATION_HEIGHT: f32 = 28.;
const TOOL_HEIGHT: f32 = 30.;
const SORT_WIDTH: f32 = 28.;
const ICON: f32 = 16.;
/// The dot for unsaved edits, centered where a row's options show.
const DOT: f32 = 12.;
/// The width of Back and of a row's options.
const NARROW_BUTTON: f32 = 26.;
const INDENT: f32 = 16.;
const MAX_DEPTH: usize = 4;
/// Deep rows keep most of a narrow tree for their names.
const MAX_INDENT: f32 = 0.23;
const POPUP_WIDTH: f32 = 294.;
const POPUP_GAP: f32 = 6.;
/// Kept between a popup and every edge of the window.
const POPUP_MARGIN: f32 = 8.;
/// The least of the window's height a long popup leaves free.
const POPUP_REVEAL: f32 = 80.;
const SPLITTER_WIDTH: f32 = 8.;
const SPLITTER_INSET: f32 = 12.;
/// The browser docks from this client width and is a sheet below it.
const DOCK_MIN_CLIENT: f32 = 735.;
/// Room kept beside a dock and beside a sheet, in saved width units.
/// [`MIN_WIDTH`] takes priority.
const DOCK_REVEAL: f32 = 405.;
const SHEET_REVEAL: f32 = 65.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    fn new(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            width: width.max(0.),
            height: height.max(0.),
        }
    }

    fn icon(self, left: f32, size: f32) -> Self {
        let top = self.top + (self.height - size) / 2.;
        Self::new(self.left + left, top, size, size)
    }

    pub fn right(self) -> f32 {
        self.left + self.width
    }

    pub fn bottom(self) -> f32 {
        self.top + self.height
    }
}

/// A button's press target and the icon it paints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Button {
    pub target: Area,
    pub icon: Area,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The visible panel in client coordinates.
    pub panel: Area,
    /// The document's bounds. A sheet covers it without moving it.
    pub pane: Bounds,
    pub docked: bool,
    /// The resizable edge, centered on the panel's right side. A full panel has
    /// none.
    pub splitter: Option<Area>,
}

/// Fit the open browser. `caption_depth` is the native caption's measured
/// height, or zero without one over the client. A panel narrowed by the window
/// leaves the saved width unchanged.
pub fn place(client: (f32, f32), caption_depth: f32, saved: f32) -> Placement {
    let (width, height) = client;
    let width = width.max(0.);
    let docked = docks(width);
    let edge = header(width).edge;
    let top = (TOP + GROUP + edge).max(caption_depth);
    let visible = (fit(width, saved) - SAVED_WIDTH_OFFSET).min(width - 2. * edge);
    let panel = Area::new(edge, top, visible, height - edge - top);
    Placement {
        panel,
        pane: Bounds {
            start: if docked { panel.right() } else { 0. },
            end: width,
        },
        docked,
        splitter: Some(Area::new(
            panel.right() - SPLITTER_WIDTH / 2.,
            panel.top + SPLITTER_INSET,
            SPLITTER_WIDTH,
            panel.height - 2. * SPLITTER_INSET,
        )),
    }
}

/// The width a dock or sheet shows and the widest it can show, both in saved
/// width units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub width: f32,
    pub max: f32,
}

pub fn limits(client_width: f32, saved: f32) -> Limits {
    Limits {
        width: fit(client_width, saved),
        max: fit(client_width, MAX_WIDTH),
    }
}

/// The width to save for a drag, key or reset, or none if it is already saved.
/// Measure a drag or key step from the fitted [`Limits::width`] and a drag's
/// movement from where it began. The result can exceed [`Limits::max`], and a
/// wider window then shows the rest. A window that narrows on its own never
/// calls this, so the saved width returns with the space.
pub fn resize(saved: f32, requested: f32) -> Option<f32> {
    let width = whole_width(requested);
    (width != saved).then_some(width)
}

fn docks(client: f32) -> bool {
    client >= DOCK_MIN_CLIENT
}

fn fit(client: f32, saved: f32) -> f32 {
    let reveal = if docks(client) {
        DOCK_REVEAL
    } else {
        SHEET_REVEAL
    };
    let room = (client - reveal).max(MIN_WIDTH);
    whole_width(saved).min(room.round())
}

fn whole_width(width: f32) -> f32 {
    if width.is_nan() {
        DEFAULT_WIDTH
    } else {
        width.round().clamp(MIN_WIDTH, MAX_WIDTH)
    }
}

/// The row above search. It names the folder on show, with the way back while
/// there is one. There is no row before a folder is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationRow {
    Hidden,
    Current,
    CurrentWithBack,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Location {
    pub back: Option<Button>,
    pub browse: Button,
    pub label: Area,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Search {
    pub field: Area,
    pub icon: Area,
    pub input: Area,
    /// Present only while the field has text.
    pub clear: Option<Button>,
}

/// Everything inside the panel, in client coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contents {
    pub location: Option<Location>,
    pub search: Search,
    /// Sort and browse.
    pub sort: Button,
    /// The list's scroll viewport, from the bottom of the search to the bottom
    /// of the panel.
    pub list: Area,
    /// Where the rows rest inside it, clear of the search and the panel's edge.
    pub tree: Area,
}

impl Placement {
    /// Widen the panel to the window's insets, over a document that stays where
    /// it is. The height is the same, so the list keeps its place.
    pub fn full(self) -> Self {
        Self {
            panel: Area {
                width: (self.pane.end - 2. * self.panel.left).max(0.),
                ..self.panel
            },
            splitter: None,
            ..self
        }
    }

    pub fn contents(&self, location: LocationRow, has_filter: bool) -> Contents {
        let left = self.panel.left + PANEL_PADDING;
        let width = (self.panel.width - 2. * PANEL_PADDING).max(0.);
        let mut top = self.panel.top + PANEL_PADDING;
        let location = (location != LocationRow::Hidden).then(|| {
            let row = Area::new(left, top, width, LOCATION_HEIGHT);
            top = row.bottom() + SECTION_GAP;
            place_location(row, location == LocationRow::CurrentWithBack)
        });

        let sort = Area::new(left + width - SORT_WIDTH, top, SORT_WIDTH, TOOL_HEIGHT);
        let field = Area::new(left, top, sort.left - GAP - left, TOOL_HEIGHT);

        let list_top = field.bottom();
        let tree_top = list_top + SECTION_GAP;
        Contents {
            location,
            search: place_search(field, has_filter),
            sort: Button {
                target: sort,
                icon: sort.icon(6., ICON),
            },
            list: Area::new(left, list_top, width, self.panel.bottom() - list_top),
            tree: Area::new(
                left,
                tree_top,
                width,
                self.panel.bottom() - PANEL_PADDING - tree_top,
            ),
        }
    }
}

fn place_location(row: Area, has_back: bool) -> Location {
    // The buttons are a little taller than the row that spaces them.
    let button = |left: f32, width: f32| {
        let top = row.top - (TOOL_HEIGHT - row.height) / 2.;
        Area::new(left, top, width, TOOL_HEIGHT)
    };
    let back = has_back.then(|| {
        let target = button(row.left, NARROW_BUTTON);
        Button {
            target,
            icon: target.icon(8., ICON),
        }
    });
    let start = back.map_or(row.left, |back| back.target.right() + GAP);
    let browse = button(start, row.right() - start);
    let label = browse.left + 30.;
    Location {
        back,
        browse: Button {
            target: browse,
            icon: browse.icon(6., ICON),
        },
        label: Area::new(
            label,
            browse.top,
            browse.right() - 6. - label,
            browse.height,
        ),
    }
}

fn place_search(field: Area, has_filter: bool) -> Search {
    let clear = has_filter.then(|| {
        let target = Area::new(field.right() - 36., field.top + 3., 28., 24.);
        Button {
            target,
            icon: target.icon(6., ICON),
        }
    });
    let start = field.left + 30.;
    let end = clear.map_or(field.right() - 8., |clear| clear.target.left - 6.);
    Search {
        field,
        icon: field.icon(8., ICON),
        input: Area::new(start, field.top, end - start, field.height),
        clear,
    }
}

/// Below the control that opened it and level with one of its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Popup {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    /// Its content scrolls beyond this.
    pub max_height: f32,
}

/// Place a menu of this height inside the client. One opened from the far half
/// of the window ends with its trigger instead of starting with it. A menu
/// without room below moves up and can cover the trigger.
pub fn popup(client: (f32, f32), trigger: Area, height: f32) -> Popup {
    let (client_width, client_height) = client;
    let width = POPUP_WIDTH.min(client_width - 2. * POPUP_MARGIN).max(0.);
    let wanted = if trigger.left > client_width / 2. {
        trigger.right() - width
    } else {
        trigger.left
    };
    let max_height = (client_height - POPUP_REVEAL).max(0.);
    let height = height.min(max_height);
    let last = |room: f32| room.max(POPUP_MARGIN);
    Popup {
        left: wanted.clamp(POPUP_MARGIN, last(client_width - POPUP_MARGIN - width)),
        top: (trigger.bottom() + POPUP_GAP)
            .clamp(POPUP_MARGIN, last(client_height - POPUP_MARGIN - height)),
        width,
        max_height,
    }
}

/// How far the panel's round corner rises above its bottom edge, this far in
/// from its side.
pub fn corner_rise(from_side: f32) -> f32 {
    let across = (PANEL_RADIUS - from_side).clamp(0., PANEL_RADIUS);
    PANEL_RADIUS - (PANEL_RADIUS * PANEL_RADIUS - across * across).sqrt()
}

/// What the list's viewport ends at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListEnd {
    Panel,
    /// Messages in the same panel, which rows must not run into.
    Messages,
}

/// Why a list has to move before it is drawn again. Otherwise it stays where it
/// was left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// The pitch it was left with, when the window now rounds rows differently.
    pub pitch: Option<f32>,
    /// It stood at its end, and its viewport became shorter.
    pub at_end: bool,
    /// A row to bring into view.
    pub reveal: Option<usize>,
    /// A row to bring back if the new measures no longer show all of it.
    pub keep: Option<usize>,
}

/// Rows of one height in a scroll viewport. The space before the first row and
/// after the last one belongs to the content. The window rounds a row's face
/// and the way to the next row on their own, so neither follows from the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct List {
    pub viewport: f32,
    /// Where rows begin to show. Above it the viewport stays empty.
    pub start: f32,
    /// [`ROW_PITCH`] as the window rounds it.
    pub pitch: f32,
    /// [`ROW_HEIGHT`] as the window rounds it.
    pub face: f32,
    /// [`PANEL_PADDING`] as the window rounds it, which follows the last row.
    pub bottom: f32,
    pub rows: usize,
}

impl List {
    /// Whether any row can show at all.
    pub fn has_room(self) -> bool {
        self.viewport > self.start
    }

    /// Whether both place a row at the same scroll offset alike. Rows can come
    /// and go without a difference.
    pub fn measures_like(self, other: Self) -> bool {
        let rows = other.rows;
        Self { rows, ..self } == other
    }

    /// The furthest this list scrolls.
    pub fn end(self) -> f32 {
        if self.rows == 0 {
            return 0.;
        }
        let content = SECTION_GAP + self.rows as f32 * self.pitch + self.bottom;
        (content - self.viewport).max(0.)
    }

    /// The top of a row's face, measured from the top of the viewport.
    pub fn row_top(self, row: usize, scrolled: f32) -> f32 {
        SECTION_GAP + row as f32 * self.pitch - scrolled
    }

    fn shows(self, row: usize, scrolled: f32) -> bool {
        let top = self.row_top(row, scrolled);
        top >= self.start && top + self.face <= self.viewport
    }

    /// Whether any of a row whose face starts here is in view. A row can lie
    /// across a list with no height, which still shows none of it.
    pub fn touches(self, top: f32) -> bool {
        self.has_room() && top + self.face > self.start && top < self.viewport
    }

    /// The least scroll that leaves this row clear of both edges. At the very
    /// top and end there is nothing further to clear.
    pub fn reveal(self, row: usize, scrolled: f32) -> f32 {
        let face = self.face;
        let top = self.row_top(row.min(self.rows.saturating_sub(1)), 0.);
        let last = top - self.start - CLEAR_ABOVE * face;
        let first = top + face + CLEAR_BELOW * face - self.viewport;
        scrolled.max(first).min(last).clamp(0., self.end())
    }

    /// Keep the first row in view where it was when rows had another pitch.
    fn repitched(self, scrolled: f32, before: f32) -> f32 {
        let row = ((scrolled - SECTION_GAP) / before).floor().max(0.);
        (scrolled + row * (self.pitch - before)).clamp(0., self.end())
    }

    /// Where the list stands once it has moved for these reasons.
    pub fn settle(self, scrolled: f32, motion: Motion) -> f32 {
        let mut at = match motion.pitch {
            _ if motion.at_end => self.end(),
            Some(pitch) => self.repitched(scrolled, pitch),
            None => scrolled,
        };
        if let Some(row) = motion.keep.filter(|&row| !self.shows(row, at)) {
            at = self.reveal(row, at);
        }
        motion.reveal.map_or(at, |row| self.reveal(row, at))
    }

    /// The opacity of a whole row whose face starts here, from how much of the
    /// face is in view.
    pub fn opacity(self, top: f32, end: ListEnd) -> f32 {
        let share = |visible: f32| (visible / self.face).clamp(0., 1.);
        let fade = |share: f32| (share / FADE_FROM).min(1.);
        let above = fade(share(top + self.face - self.start));
        let below = share(self.viewport - top);
        above.min(match end {
            ListEnd::Panel => EDGE_OPACITY + (1. - EDGE_OPACITY) * below,
            ListEnd::Messages => fade(below),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder,
    File,
}

/// One row, measured from the tree's left edge and the row's own top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// The hover and selection fill, including the trailing column.
    pub face: Area,
    /// Opens a file or discloses a folder. Its focus line stays inside.
    pub target: Area,
    /// The folder's arrow. A file leaves the space empty to align its icon.
    pub disclosure: Option<Area>,
    pub icon: Area,
    pub label: Area,
    /// Row options, revealed by hover or by focus anywhere in the row. The space
    /// is always reserved, so revealing them never moves the name.
    pub context: Area,
    /// The dot for unsaved edits. The options cover the same space.
    pub unsaved: Area,
}

/// Place a row in a tree of this width. Depth starts at zero.
pub fn row(tree_width: f32, depth: usize, kind: RowKind) -> Row {
    let indent = (INDENT * depth.min(MAX_DEPTH) as f32).min(tree_width * MAX_INDENT);
    let face = Area::new(indent, 0., tree_width - indent, ROW_HEIGHT);
    // As high as the row, so it never reaches into the next one.
    let context = Area::new(tree_width - NARROW_BUTTON, 0., NARROW_BUTTON, ROW_HEIGHT);
    let target = Area::new(indent, 0., context.left - GAP - indent, ROW_HEIGHT);
    let icon = target.icon(22., ICON);
    let label = icon.right() + 6.;
    Row {
        face,
        target,
        disclosure: (kind == RowKind::Folder)
            .then(|| Area::new(indent + 4., icon.top, 12., icon.height)),
        icon,
        label: Area::new(label, icon.top, target.right() - label, icon.height),
        context,
        unsaved: Area::new(
            context.left + (NARROW_BUTTON - DOT) / 2.,
            icon.top,
            DOT,
            icon.height,
        ),
    }
}

#[cfg(test)]
mod tests;
