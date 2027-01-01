//! The menus that open from the sidebar's own controls: sorting and browsing,
//! and entry or location options. They list only what works now.
use super::{BROWSE, CONTROLS, FIRST_ITEM, Mode, SORT, Sidebar, control_id, lines, tree::Stand};
use crate::{
    Host, Palette,
    controls::{self, MENU_LINE_HEIGHT},
    desktop::close_request,
    files::PathAction,
    icon::{Hint, Icon, LEAD, lead},
    modal,
    new_note::file_shortcut,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString,
    Size, Stateful, Toggled, Window, div, point, prelude::*, px, rgb,
};
use pell_design::{
    LABEL_SIZE,
    appearance::{MENU_GROUP_GAP, MENU_INSET, MENU_ROW_HEIGHT, MENU_ROW_PADDING},
    placement::browser::{self, Area},
};
use pell_views::{
    presentation::{
        files::labels as text,
        sidebar::{Destination, EntryKind, Target as Entry},
    },
    tool::Tool,
    window::{
        CollapseAll, CollapseRefusal, CollapseSummary, HostInput, WindowSessions,
        browser::{Browser, PathTarget, Place},
    },
};

/// The most items any of these menus has.
pub(super) const MAX_ITEMS: usize = 5;
const CAPTION_SIZE: f32 = 12.;
const CAPTION_LINE: f32 = CAPTION_SIZE * 1.42;
/// Left of a caption, and right of it.
const CAPTION_INDENT: f32 = 9.;
const RULE_INDENT: f32 = 6.;
/// The part of a row's width that a rule crosses.
const RULE_WIDTH: f32 = 0.94;
/// Above and below a place's name, once it needs more than a row's height.
const NAME_SPACE: f32 = 4.;

/// The control that asked to browse. Its menu opens there and returns there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    /// Sort and browse, whose own menu this one replaces.
    Sort,
    /// The folder's name above the search.
    Location,
}

impl Origin {
    fn slot(self) -> usize {
        match self {
            Self::Sort => SORT,
            Self::Location => BROWSE,
        }
    }
}

/// The list uses the folder name as its keyboard anchor only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LocationOrigin {
    Button,
    ButtonAt(gpui::Point<Pixels>),
    List,
    Pointer(gpui::Point<Pixels>),
}

impl LocationOrigin {
    fn anchor(self, button: impl FnOnce() -> Option<Area>) -> Option<Area> {
        match self {
            Self::ButtonAt(at) | Self::Pointer(at) => Some(pointer_anchor(at)),
            Self::Button | Self::List => button(),
        }
    }
}

pub(super) fn pointer_anchor(at: gpui::Point<Pixels>) -> Area {
    Area {
        left: at.x.into(),
        top: at.y.into(),
        width: 0.,
        height: 0.,
    }
}

pub(super) enum Kind {
    /// Sort and browse. Leaving or entering the full sidebar closes it.
    Sort { full: bool, picked: bool },
    Row {
        target: PathTarget,
        kind: EntryKind,
        name: String,
    },
    Location {
        place: Place,
        from: LocationOrigin,
        target: PathTarget,
    },
    /// The picked folder, the current one inside it and the picker.
    Browse { from: Origin, places: Vec<Place> },
}

pub(super) struct Popup {
    pub kind: Kind,
    parts: Vec<Part>,
    collapse: Option<CollapseAll>,
    /// The control it opened from, in the window it was measured in.
    anchor: Area,
    client: Size<Pixels>,
    /// The row that the options opened beside.
    pub stand: Option<Stand>,
    /// A caption too tall for the window. Every menu starts at its first line.
    caption: ScrollHandle,
    /// The menu itself, when long names leave it taller than the window.
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Browse,
    Full,
    Restore,
    Refresh,
    CollapseAll,
    Name,
    Enter,
    Picked,
    Current,
    Open,
    Path(PathAction),
}

impl Item {
    /// Its text and identity. A place shows its folder's name instead.
    fn label(self) -> &'static str {
        match self {
            Self::Picked => "picked-place",
            Self::Current => "current-place",
            Self::Refresh => text::REFRESH,
            Self::CollapseAll => text::COLLAPSE_ALL,
            Self::Name => text::SORT_NAME,
            Self::Open => Tool::OpenFolder.label(),
            Self::Browse => Tool::BrowseFolders.label(),
            Self::Full => Tool::FullSidebar.label(),
            Self::Restore => Tool::RestoreSidebar.label(),
            Self::Enter => Tool::BrowseFolder.label(),
            Self::Path(PathAction::Copy) => text::COPY_PATH,
            Self::Path(PathAction::CopyRelative) => text::COPY_RELATIVE_PATH,
            Self::Path(PathAction::Reveal) => text::REVEAL_PATH,
        }
    }

    /// A place has the icon of its folder instead.
    fn icon(self) -> Option<Icon> {
        match self {
            // The chosen order, not a command.
            Self::Name => Some(Icon::Check),
            Self::Refresh => Some(Icon::Retry),
            Self::CollapseAll => Some(Icon::CollapseAll),
            Self::Picked | Self::Current => None,
            Self::Open => Some(Tool::OpenFolder.icon()),
            Self::Browse => Some(Tool::BrowseFolders.icon()),
            Self::Full => Some(Tool::FullSidebar.icon()),
            Self::Restore => Some(Tool::RestoreSidebar.icon()),
            Self::Enter => Some(Tool::BrowseFolder.icon()),
            Self::Path(PathAction::Copy) => Some(Icon::CopyPath),
            Self::Path(PathAction::CopyRelative) => Some(Icon::CopyRelativePath),
            Self::Path(PathAction::Reveal) => Some(Icon::Reveal),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Caption,
    Rule,
    Item(Item),
}

/// A folder's options, below its name.
const FOLDER: &[Part] = &[Part::Caption, Part::Item(Item::Enter)];

const LOCATION: &[Part] = &[
    Part::Caption,
    Part::Item(Item::Refresh),
    Part::Item(Item::CollapseAll),
];

const fn sort(size: Item) -> [Part; 5] {
    [
        Part::Item(Item::Browse),
        Part::Item(size),
        Part::Rule,
        Part::Caption,
        Part::Item(Item::Name),
    ]
}

const fn sort_with_folder(size: Item) -> [Part; 8] {
    let [browse, size, rule, caption, order] = sort(size);
    [
        browse,
        size,
        rule,
        Part::Item(Item::Refresh),
        Part::Item(Item::CollapseAll),
        rule,
        caption,
        order,
    ]
}

/// The folders to browse, with the current one last if it is inside the other.
const PICKED: &[Part] = &[
    Part::Caption,
    Part::Item(Item::Picked),
    Part::Rule,
    Part::Item(Item::Open),
];
const NESTED: &[Part] = &[
    Part::Caption,
    Part::Item(Item::Picked),
    Part::Item(Item::Current),
    Part::Rule,
    Part::Item(Item::Open),
];

impl Kind {
    pub(super) fn sort(mode: Mode, browser: &Browser) -> Self {
        Self::Sort {
            full: mode == Mode::Full,
            picked: browser.state().is_some(),
        }
    }

    fn parts(&self) -> &'static [Part] {
        match self {
            Self::Browse { places, .. } if places.len() > 1 => NESTED,
            Self::Browse { .. } => PICKED,
            Self::Sort { full, picked } => match (*full, *picked) {
                (false, false) => const { &sort(Item::Full) },
                (true, false) => const { &sort(Item::Restore) },
                (false, true) => const { &sort_with_folder(Item::Full) },
                (true, true) => const { &sort_with_folder(Item::Restore) },
            },
            Self::Location { .. } => LOCATION,
            Self::Row {
                kind: EntryKind::Folder,
                ..
            } => FOLDER,
            Self::Row { .. } => &[Part::Caption],
        }
    }

    fn path_target(&self) -> Option<(PathTarget, EntryKind)> {
        match *self {
            Self::Row { target, kind, .. } => Some((target, kind)),
            Self::Location { target, .. } => Some((target, EntryKind::Folder)),
            _ => None,
        }
    }

    fn menu_parts(&self, clipboard: bool) -> Vec<Part> {
        let mut parts = self.parts().to_vec();
        if let Some((target, kind)) = self.path_target() {
            let actions = [
                PathAction::Copy,
                PathAction::CopyRelative,
                PathAction::Reveal,
            ]
            .into_iter()
            .filter(|action| action.available(kind, clipboard))
            .filter(|action| *action != PathAction::CopyRelative || target.entry().is_some());
            let mut actions = actions.peekable();
            if parts.len() > 1 && actions.peek().is_some() {
                parts.push(Part::Rule);
            }
            parts.extend(actions.map(|action| Part::Item(Item::Path(action))));
        }
        parts
    }

    #[cfg(test)]
    fn items(&self) -> impl Iterator<Item = Item> + use<> {
        items(self.parts())
    }

    fn caption(&self) -> &str {
        match self {
            Self::Sort { .. } => text::SORT_BY,
            Self::Row { name, .. } => name,
            Self::Location { place, .. } => &place.location.label,
            Self::Browse { .. } => text::BROWSE_TITLE,
        }
    }

    /// The folder that an item stands for.
    fn place(&self, item: Item) -> Option<&Place> {
        let Self::Browse { places, .. } = self else {
            return None;
        };
        match item {
            Item::Picked => places.first(),
            Item::Current => places.get(1),
            _ => None,
        }
    }

    /// The button to return to, or the tree.
    fn trigger(&self) -> Option<usize> {
        match self {
            Self::Sort { .. } => Some(SORT),
            Self::Browse { from, .. } => Some(from.slot()),
            Self::Location {
                from: LocationOrigin::Button | LocationOrigin::ButtonAt(_),
                ..
            } => Some(BROWSE),
            Self::Location { .. } | Self::Row { .. } => None,
        }
    }

    fn anchor_slot(&self) -> Option<usize> {
        match self {
            Self::Location {
                from: LocationOrigin::ButtonAt(_),
                ..
            } => None,
            Self::Location {
                from: LocationOrigin::List,
                ..
            } => Some(BROWSE),
            _ => self.trigger(),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Sort { .. } => text::SORT,
            Self::Location { .. }
            | Self::Row {
                kind: EntryKind::Folder,
                ..
            } => text::FOLDER_OPTIONS,
            Self::Row {
                kind: EntryKind::Link,
                ..
            } => text::LINK_OPTIONS,
            Self::Row { .. } => text::FILE_OPTIONS,
            Self::Browse { .. } => text::BROWSE_TITLE,
        }
    }

    /// Whether the entry this menu acts on has left the tree, or its places
    /// belong to another location. Opening an entry's options focused its row,
    /// and that focus moves on only when the row is gone.
    pub(super) fn is_gone(&self, browser: &Browser) -> bool {
        match self {
            Self::Sort { picked, .. } => *picked != browser.state().is_some(),
            Self::Location { place, target, .. } => {
                !browser.is_path_target(*target) || browser.places().last() != Some(place)
            }
            Self::Browse { places, .. } => *places != browser.places(),
            Self::Row { .. } => self.menu_row(browser).is_none(),
        }
    }

    /// Where the entry this menu acts on is listed now.
    pub(super) fn menu_row(&self, browser: &Browser) -> Option<usize> {
        let Self::Row { target, kind, .. } = *self else {
            return None;
        };
        let index = browser.focused_row()?;
        let row = browser.row(index)?;
        (row.kind == kind && Some(row.target) == target.entry() && browser.is_path_target(target))
            .then_some(index)
    }
}

fn items(parts: &[Part]) -> impl Iterator<Item = Item> + '_ {
    parts.iter().filter_map(|part| match part {
        Part::Item(item) => Some(*item),
        Part::Caption | Part::Rule => None,
    })
}

impl Part {
    /// The least space above and below. Neighbors share the larger of the two
    /// that meet, and the card's padding stays outside them.
    fn space(self) -> (f32, f32) {
        match self {
            Self::Caption => (4., 5.),
            Self::Rule => {
                let gap = (MENU_GROUP_GAP - 1.) / 2.;
                (gap, gap)
            }
            Self::Item(_) => (0., 0.),
        }
    }
}

/// The room for a name beside its icon.
fn name_width(menu: f32) -> f32 {
    (menu - 2. * MENU_INSET - 3. * MENU_ROW_PADDING - LEAD).max(0.)
}

/// The height of a place's row, which grows with the lines of its name.
fn place_height(lines: usize, painted: f32, row: f32) -> f32 {
    row.max(lines as f32 * painted + 2. * NAME_SPACE)
}

fn caption_width(menu: f32) -> f32 {
    (menu - 2. * (MENU_INSET + CAPTION_INDENT)).max(0.)
}

/// The part of the menu that an item is, and how far down the menu to be for it.
/// The first and last items take the menu to its ends, with the space there.
/// Another only has to be in view.
fn resting(parts: &[Part], item: usize, limit: f32) -> Option<(usize, Option<f32>)> {
    let items = parts.iter().enumerate();
    let mut items = items.filter(|(_, part)| matches!(part, Part::Item(_)));
    let (part, _) = items.nth(item)?;
    Some(if items.next().is_none() {
        (part, Some(limit))
    } else if item == 0 {
        (0, Some(0.))
    } else {
        (part, None)
    })
}

/// The height of a caption with this many lines. Further lines have the height
/// they are painted with, which is a whole number of device pixels.
fn caption_height(lines: usize, painted: f32) -> f32 {
    CAPTION_LINE + lines.saturating_sub(1) as f32 * painted
}

/// The whole lines in this height. Rounding can leave it just short of one.
fn whole_lines(height: f32, painted: f32) -> f32 {
    (height / painted + 0.01).floor()
}

/// Shorten a caption that would push the menu past this height to the whole
/// lines that fit. It scrolls on its own, so the items below stay in view.
fn fit_caption(parts: &[Part], rows: &[f32], caption: f32, painted: f32, max_height: f32) -> f32 {
    let room = max_height - height(parts, rows, 0.);
    if caption <= room.max(CAPTION_LINE) {
        return caption;
    }
    // Unlike a rounded scroll offset, the available height is a hard limit.
    (room / painted).floor().max(1.) * painted
}

/// How far down a page key moves a caption that shows this much of itself and
/// can move by `limit`. It stops at whole lines, also after the pointer stopped
/// between two, and pages share a line. Other keys, and a caption that fits, are
/// left alone.
fn page_caption(key: &str, top: f32, shown: f32, limit: f32, painted: f32) -> Option<f32> {
    if limit < painted / 2. {
        return None;
    }
    // GPUI can round the text up by a device pixel, and it rounds the limit, so
    // the pointer can go a little past the last line. Pages count from that line.
    let end = ((limit / painted).round() * painted).min(limit);
    let top = top.min(end);
    let page = (whole_lines(shown, painted) - 1.).max(1.);
    let line = match key {
        "pagedown" => whole_lines(top, painted) + page,
        // The first line shown whole becomes the last.
        "pageup" => (top / painted - 0.01).ceil() - page,
        _ => return None,
    };
    Some((line * painted).clamp(0., end))
}

/// Each part of a menu this wide, from the menu's own corner. Its items have
/// these heights, in order.
fn layout(parts: &[Part], rows: &[f32], caption: f32, width: f32) -> Vec<Area> {
    let mut rows = rows.iter().copied();
    let inner = (width - 2. * MENU_INSET).max(0.);
    let mut bottom = MENU_INSET;
    let mut below = 0_f32;
    parts
        .iter()
        .map(|part| {
            let (above, after) = part.space();
            let (indent, width, height) = match part {
                Part::Caption => (CAPTION_INDENT, caption_width(width), caption),
                Part::Rule => (RULE_INDENT, inner * RULE_WIDTH, 1.),
                Part::Item(_) => (0., inner, rows.next().unwrap_or(MENU_ROW_HEIGHT)),
            };
            let area = Area {
                left: MENU_INSET + indent,
                top: bottom + below.max(above),
                width,
                height,
            };
            bottom = area.top + height;
            below = after;
            area
        })
        .collect()
}

/// A menu's full height. Every menu ends with an item, and its width does not
/// change the height.
fn height(parts: &[Part], rows: &[f32], caption: f32) -> f32 {
    let last = layout(parts, rows, caption, 0.).pop();
    last.map_or(0., |area| area.top + area.height) + MENU_INSET
}

/// The space above each of these areas, once they are stacked.
fn gaps(areas: &[Area]) -> Vec<f32> {
    let mut bottom = MENU_INSET;
    let gap = |area: &Area| area.top - std::mem::replace(&mut bottom, area.top + area.height);
    areas.iter().map(gap).collect()
}

/// A part in a box with the space above it. GPUI measures what can scroll from
/// the top of the first box and leaves out its margin, so a margin here would
/// be missing below the last item.
fn spaced(gap: f32, part: impl IntoElement) -> Div {
    div().flex_none().w_full().pt(px(gap)).child(part)
}

/// Whether a key would act on the window or a document behind the menu.
fn reaches_window(event: &KeyDownEvent) -> bool {
    event.keystroke.key == "tab"
        || file_shortcut(event).is_some()
        || close_request(event, false).is_some()
}

/// The item a key moves to. It stays in the menu and wraps at each end.
fn step(at: usize, count: usize, key: &str, shift: bool) -> Option<usize> {
    Some(match key {
        "home" => 0,
        "end" => count - 1,
        "up" => (at + count - 1) % count,
        "tab" if shift => (at + count - 1) % count,
        "down" | "tab" => (at + 1) % count,
        _ => return None,
    })
}

impl Sidebar {
    fn mount_popup(&mut self, popup: Popup, sessions: &mut WindowSessions) {
        self.show_popup(popup);
        if let Some(popup) = &mut self.popup
            && popup.items().any(|item| item == Item::CollapseAll)
        {
            popup.collapse = sessions.capture_collapse(self.epoch);
        }
    }

    fn collapse_option(
        &mut self,
        sessions: &mut WindowSessions,
        epoch: u64,
        slot: usize,
        input: Option<HostInput>,
    ) -> Result<CollapseSummary, CollapseRefusal> {
        if !self.admits(epoch, Some(slot)) {
            return Err(CollapseRefusal::Stale);
        }
        let popup = self.popup.as_mut().ok_or(CollapseRefusal::Stale)?;
        if popup.item_at(slot) != Some(Item::CollapseAll) {
            return Err(CollapseRefusal::Stale);
        }
        let call = popup.collapse.take().ok_or(CollapseRefusal::Denied)?;
        sessions.collapse_all(call, self.epoch, input)
    }

    pub(super) fn show_popup(&mut self, popup: Popup) {
        self.epoch += 1;
        self.popup = Some(popup);
    }

    /// Drop the menu when another surface takes the focus.
    pub(crate) fn retire_popup(&mut self) {
        self.popup = None;
    }

    /// Whether this row's options are open, which keeps its button shown.
    pub(super) fn shows_options(&self, entry: &Entry) -> bool {
        matches!(&self.popup, Some(Popup { kind: Kind::Row { target, .. }, .. })
            if target.entry() == Some(*entry))
    }

    /// The folder name reports expansion only for its list of places.
    pub(super) fn opened_from(&self, slot: usize) -> bool {
        let trigger = self.popup.as_ref().and_then(|popup| match &popup.kind {
            Kind::Location { .. } => None,
            kind => kind.trigger(),
        });
        trigger == Some(slot)
    }
}

impl Popup {
    fn new(kind: Kind, anchor: Area, client: Size<Pixels>, clipboard: bool) -> Self {
        let parts = kind.menu_parts(clipboard);
        Self {
            kind,
            parts,
            collapse: None,
            anchor,
            client,
            stand: None,
            caption: ScrollHandle::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn items(&self) -> impl Iterator<Item = Item> + '_ {
        items(&self.parts)
    }

    fn item_at(&self, slot: usize) -> Option<Item> {
        self.items().nth(slot.checked_sub(FIRST_ITEM)?)
    }

    /// Whether what it acts on has gone or its row has another place.
    /// `row` is where [`Kind::menu_row`] finds it now.
    fn is_over(&self, client: Size<Pixels>, row: Option<usize>, browser: &Browser) -> bool {
        self.client != client
            || match self.stand {
                Some(stand) => row != Some(stand.row),
                None => self.kind.is_gone(browser),
            }
    }

    /// Bring an item into view if the menu is taller than the window.
    fn reveal(&self, item: usize) {
        let limit = self.scroll.max_offset().y.into();
        let Some((part, top)) = resting(&self.parts, item, limit) else {
            return;
        };
        // This also replaces an earlier request that was not painted yet.
        self.scroll.scroll_to_item(part);
        if let Some(top) = top {
            self.scroll.set_offset(point(px(0.), px(-top)));
        }
    }

    /// Turn a page of the caption. Any page key it takes shows the focus, also at
    /// either end, because a pointer may have opened the menu.
    fn turn_page(
        &self,
        key: &str,
        shown: Pixels,
        limit: Pixels,
        painted: Pixels,
        tab_navigation: &mut bool,
    ) -> bool {
        let top = -f32::from(self.caption.offset().y);
        let next = page_caption(key, top, shown.into(), limit.into(), painted.into());
        let Some(next) = next else {
            return false;
        };
        self.caption.set_offset(point(px(0.), px(-next)));
        *tab_navigation = true;
        true
    }

    #[cfg(test)]
    pub(super) fn at_origin() -> Self {
        let anchor = Area {
            left: 0.,
            top: 0.,
            width: 28.,
            height: 30.,
        };
        Self::new(
            Kind::Sort {
                full: false,
                picked: false,
            },
            anchor,
            Size::default(),
            true,
        )
    }
}

impl Host {
    pub(super) fn open_popup(
        &mut self,
        kind: Kind,
        anchor: Area,
        stand: Option<Stand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_current(self.sidebar.epoch()) || self.sidebar.mode() == Mode::Hidden {
            return;
        }
        let clipboard = pell_platform::Clipboard::for_window(window).is_some();
        let mut popup = Popup::new(kind, anchor, window.viewport_size(), clipboard);
        if popup.items().next().is_none() {
            return;
        }
        popup.stand = stand;
        // The menu covers the edge, so nothing may still be dragging it.
        self.end_sidebar_drag(cx);
        self.press = None;
        self.end_input(window, cx);
        self.modal_press = None;
        self.sidebar.mount_popup(popup, &mut self.sessions);
        self.tab_navigation = window.last_input_was_keyboard();
        let first = self.button_focus(control_id(FIRST_ITEM), cx).clone();
        self.focus_control(&first, window, cx);
        cx.notify();
    }

    /// The button a menu opens from, where it is now.
    fn trigger_area(&self, slot: usize, window: &Window, cx: &gpui::App) -> Option<Area> {
        let contents = self.sidebar_contents(window, cx);
        if slot == BROWSE {
            contents.location.map(|location| location.browse.target)
        } else {
            Some(contents.sort.target)
        }
    }

    pub(super) fn show_sort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = Kind::sort(self.sidebar.mode(), self.sessions.browser());
        let anchor = self.sidebar_contents(window, cx).sort.target;
        self.open_popup(kind, anchor, None, window, cx);
    }

    pub(super) fn show_location_options(
        &mut self,
        from: LocationOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let browser = self.sessions.browser();
        let (Some(place), Some(target)) = (
            browser.places().pop(),
            browser.path_target(Destination::Current),
        ) else {
            return;
        };
        if let Some(anchor) = from.anchor(|| self.trigger_area(BROWSE, window, cx)) {
            self.open_popup(
                Kind::Location {
                    place,
                    from,
                    target,
                },
                anchor,
                None,
                window,
                cx,
            );
        }
    }

    /// List the folders this window can browse, or go straight to the picker
    /// before there is one.
    pub(super) fn show_places(
        &mut self,
        from: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places = self.sessions.browser().places();
        if places.is_empty() {
            self.browse_folders(window, cx);
        } else if let Some(anchor) = self.trigger_area(from.slot(), window, cx) {
            self.open_popup(Kind::Browse { from, places }, anchor, None, window, cx);
        }
    }

    /// Close the menu and return to the control it opened from.
    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Popup> {
        let popup = self.sidebar.popup.take()?;
        self.modal_press = None;
        if popup.stand.is_some()
            && let Some(view) = &mut self.sidebar.view
        {
            view.keep_scroll_on_focus = true;
        }
        let focus = match popup.kind.trigger() {
            Some(slot) => Some(self.button_focus(control_id(slot), cx).clone()),
            None => self.tree_focus(),
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
        Some(popup)
    }

    /// A menu ends with the space it was placed in, with the folders it acts on
    /// or when another surface takes over. Until then it keeps the focus and
    /// follows its button, if any. Run this before anything is placed.
    pub(super) fn settle_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = &self.sidebar.popup else {
            return;
        };
        if !self.sidebar_ready() {
            self.sidebar.popup = None;
            return;
        }
        let browser = self.sessions.browser();
        let row = popup.kind.menu_row(browser);
        if popup.is_over(window.viewport_size(), row, browser) {
            self.close_popup(window, cx);
            if let Some(row) = row {
                self.scroll_tree(row);
            }
            return;
        }
        let count = popup.items().count();
        let trigger = popup.kind.anchor_slot();
        // Assistive technology can move focus behind the menu.
        if !(0..count).any(|item| self.sidebar_control_focused(FIRST_ITEM + item, window)) {
            let first = self.button_focus(control_id(FIRST_ITEM), cx).clone();
            window.focus(&first, cx);
            if let Some(popup) = &self.sidebar.popup {
                popup.reveal(0);
            }
        }
        // A folder that finished opening can add or remove the location row.
        let anchor = trigger.and_then(|slot| self.trigger_area(slot, window, cx));
        if let (Some(anchor), Some(popup)) = (anchor, &mut self.sidebar.popup) {
            if popup.collapse.is_some() && popup.anchor != anchor {
                self.modal_press = None;
            }
            popup.anchor = anchor;
        }
    }

    /// End the row's options when the list moved under them, and show the row
    /// again. A menu that has replaced them since stays.
    pub(super) fn leave_row_options(
        &mut self,
        stand: Stand,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar.epoch != epoch
            || !self
                .sidebar
                .popup
                .as_ref()
                .is_some_and(|popup| popup.stand == Some(stand))
        {
            return;
        };
        self.close_popup(window, cx);
        self.scroll_tree(stand.row);
    }

    /// Keep window and document shortcuts from acting behind an open menu,
    /// wherever the focus is. Return false without one.
    pub(crate) fn hold_popup_key(
        &self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.sidebar.popup.is_none() {
            return false;
        }
        if reaches_window(event) {
            window.prevent_default();
            cx.stop_propagation();
        }
        true
    }

    pub(super) fn popup_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = &self.sidebar.popup else {
            return false;
        };
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.control || m.alt || m.platform {
            return reaches_window(event);
        }
        if let Some(escape) = modal::Escape::from_event(event) {
            if escape == modal::Escape::Fresh {
                self.close_popup(window, cx);
            }
            return true;
        }
        // The item keeps the focus and stays in view while the name moves.
        let shown = popup.caption.bounds().size.height;
        let limit = popup.caption.max_offset().y;
        let painted = window.pixel_snap(px(CAPTION_LINE));
        if !m.shift && popup.turn_page(&key.key, shown, limit, painted, &mut self.tab_navigation) {
            cx.notify();
            return true;
        }
        let count = popup.items().count();
        let at = (FIRST_ITEM..CONTROLS)
            .position(|slot| self.sidebar_control_focused(slot, window))
            .unwrap_or_default();
        let Some(next) = step(at, count, &key.key, m.shift) else {
            return false;
        };
        popup.reveal(next);
        let focus = self.button_focus(control_id(FIRST_ITEM + next), cx).clone();
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    fn collapse_input(&self, window: &Window, cx: &gpui::App) -> Option<HostInput> {
        let search = self.sidebar.view.as_ref()?.search.read(cx);
        // Opening the menu ended editor input. Check holds that can survive
        // that transition or arrive while the menu owns focus.
        let held = !window.is_window_active()
            || self.file_in_flight()
            || self.save_retry.is_some()
            || self.table_holds_focus()
            || self.sidebar.picking
            || self.sessions.browser().is_opening()
            || self.sidebar.drag.is_some()
            || self.sidebar.path_copy.is_some()
            || self.sidebar.path_reveal
            || search.submittable().is_none();
        Some(if held {
            HostInput::Held
        } else {
            HostInput::Idle
        })
    }

    fn choose_item(
        &mut self,
        item: Item,
        epoch: u64,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_slot_current(epoch, slot) {
            return;
        }
        let Some(popup) = &self.sidebar.popup else {
            return;
        };
        let browser = self.sessions.browser();
        if popup.is_over(
            window.viewport_size(),
            popup.kind.menu_row(browser),
            browser,
        ) || popup.stand.is_some_and(|stand| {
            self.sidebar
                .view
                .as_ref()
                .is_some_and(|view| view.stand_moved(stand))
        }) || popup.item_at(slot) != Some(item)
        {
            self.close_popup(window, cx);
            return;
        }
        // Consume the exact live occurrence before dismissal returns focus.
        let collapsed = if item == Item::CollapseAll {
            if let Some(trigger) = popup.kind.anchor_slot()
                && self.trigger_area(trigger, window, cx) != Some(popup.anchor)
            {
                self.close_popup(window, cx);
                return;
            }
            let input = self.collapse_input(window, cx);
            self.sidebar
                .collapse_option(&mut self.sessions, epoch, slot, input)
                .ok()
        } else {
            None
        };
        let Some(popup) = self.close_popup(window, cx) else {
            return;
        };
        match item {
            Item::Browse => self.show_places(Origin::Sort, window, cx),
            Item::Refresh => {
                if popup.kind.trigger().is_none()
                    && let Some(view) = &mut self.sidebar.view
                {
                    view.keep_scroll_on_focus = true;
                }
                self.sessions.browser_mut().refresh();
                self.browsed(window, cx);
            }
            Item::CollapseAll => {
                let Some(summary) = collapsed else {
                    return;
                };
                let browser = self.sessions.browser();
                if let Some(row) = browser.focused_row()
                    && browser
                        .row(row)
                        .is_some_and(|entry| Some(entry.target.key().id()) == summary.focused)
                {
                    self.scroll_tree(row);
                }
                self.browsed(window, cx);
            }
            Item::Open => self.browse_folders(window, cx),
            Item::Picked | Item::Current => {
                if let Some(place) = popup.kind.place(item) {
                    self.visit_place(&place.target, window, cx);
                }
            }
            Item::Full | Item::Restore => {
                self.sidebar.toggle_full();
                cx.notify();
            }
            Item::Enter => {
                if let Some(entry) = popup
                    .kind
                    .path_target()
                    .and_then(|(target, _)| target.entry())
                {
                    self.enter_folder(&entry, window, cx);
                }
            }
            Item::Path(action) => {
                if let Some((target, _)) = popup.kind.path_target() {
                    self.run_path_action(target, action, window, cx);
                }
            }
            // Rows are always in this order, so choosing it only confirms it.
            Item::Name => {}
        }
    }

    /// The open menu over a layer that closes it, in front of the sidebar.
    pub(super) fn popup_layer(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let popup = self.sidebar.popup.as_ref()?;
        let menu = controls::MenuStyle::new(p, pell_platform::primary_pointer(window));
        let row: f32 = menu.row_height.into();
        let client = window.viewport_size();
        let client = (client.width.into(), client.height.into());
        let parts = popup.parts.clone();
        let caption = SharedString::from(popup.kind.caption().to_owned());
        let places: Vec<Option<Place>> = popup
            .items()
            .map(|item| popup.kind.place(item).cloned())
            .collect();
        // Neither the width nor the limit depends on the height.
        let space = browser::popup(client, popup.anchor, 0.);
        let mut run = window.text_style().to_run(caption.len());
        run.font.weight = FontWeight::SEMIBOLD;
        // Layout rounds the caption's width and line height to device pixels.
        let wrap = window.pixel_snap(px(caption_width(space.width)));
        let text = window.text_system();
        let caption_lines = lines::wrap(text, &caption, CAPTION_SIZE, &run, wrap.into());
        let caption_line = window.pixel_snap(px(CAPTION_LINE));
        let painted = caption_line.into();
        let tall = caption_height(caption_lines.len(), painted);
        let name_width = window.pixel_snap(px(name_width(space.width)));
        let name_line = window.pixel_snap(px(MENU_LINE_HEIGHT));
        let places: Vec<Option<(Place, Vec<SharedString>)>> = places
            .into_iter()
            .map(|place| {
                let place = place?;
                let name = &place.location.label;
                let mut run = window.text_style().to_run(name.len());
                if place.current {
                    run.font.weight = FontWeight::SEMIBOLD;
                }
                let lines = lines::wrap(text, name, LABEL_SIZE, &run, name_width.into());
                Some((place, lines))
            })
            .collect();
        let rows: Vec<f32> = places
            .iter()
            .map(|place| match place {
                Some((_, lines)) => place_height(lines.len(), name_line.into(), row),
                None => row,
            })
            .collect();
        let tall = fit_caption(&parts, &rows, tall, painted, space.max_height);
        let place = browser::popup(client, popup.anchor, height(&parts, &rows, tall));
        let label = popup.kind.label();
        let (scroll, card_scroll) = (popup.caption.clone(), popup.scroll.clone());
        let mut places = places.into_iter();
        let mut slot = FIRST_ITEM;
        let mut content = Vec::new();
        let areas = layout(&parts, &rows, tall, place.width);
        for ((part, area), gap) in parts.iter().zip(&areas).zip(gaps(&areas)) {
            let indent = px(area.left - MENU_INSET);
            let part = match part {
                Part::Rule => modal::menu_rule(p)
                    .my_0()
                    .ml(indent)
                    .mr_0()
                    .w(px(area.width))
                    .into_any_element(),
                Part::Caption => div()
                    .id("files-popup-caption")
                    .ml(indent)
                    .w(px(area.width))
                    .h(px(area.height))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .text_size(px(CAPTION_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.theme.files_secondary().rgb))
                    .child(
                        lines::stack(caption_lines.clone(), caption_line)
                            .id("files-popup-name")
                            .role(Role::Label)
                            .aria_value(caption.clone()),
                    )
                    .into_any_element(),
                Part::Item(item) => {
                    let row = match places.next().flatten() {
                        Some((place, lines)) => {
                            let name = lines::stack(lines, name_line).flex_none().w(name_width);
                            self.popup_place(*item, place, name, slot, menu, cx)
                                .h(px(area.height))
                        }
                        None => self.popup_item(*item, slot, menu, cx),
                    };
                    slot += 1;
                    row.into_any_element()
                }
            };
            content.push(spaced(gap, part));
        }
        let card = modal::menu_card("files-popup", p)
            .absolute()
            .left(px(place.left))
            .top(px(place.top))
            .w(px(place.width))
            .max_h(px(place.max_height))
            .track_scroll(&card_scroll)
            .occlude()
            .role(Role::Menu)
            .aria_label(label)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .children(content);
        let epoch = self.sidebar.epoch();
        Some(
            div()
                .id("files-popup-layer")
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(cx.listener(move |host, event, window, cx| {
                    window.prevent_default();
                    controls::clear_focus_cues(host, event, window, cx);
                    if host.sidebar.epoch() == epoch {
                        host.close_popup(window, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(card.on_any_mouse_down(|_, _, cx| cx.stop_propagation())),
        )
    }

    fn popup_item(
        &mut self,
        item: Item,
        slot: usize,
        menu: controls::MenuStyle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = menu.palette;
        let focus = self.button_focus(control_id(slot), cx).clone();
        let kind = controls::ButtonKind::Quiet;
        let id = item.label();
        let row = controls::styled_menu_row(self.tab_navigation, cx, menu, id, id, kind, &focus)
            .justify_start()
            .map(|row| match item {
                Item::Name => row.role(Role::MenuItemRadio).aria_toggled(Toggled::True),
                _ => row.role(Role::MenuItem),
            })
            .children(item.icon().map(|icon| lead(icon, p.ink)))
            .child(gpui::Text::new_inaccessible(item.label().into()));
        self.popup_action(row, item, slot, &focus, cx)
    }

    /// A folder to browse, with the lines of its name. Its path tells it from
    /// another with the same name.
    fn popup_place(
        &mut self,
        item: Item,
        place: Place,
        lines: Div,
        slot: usize,
        menu: controls::MenuStyle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = menu.palette;
        let focus = self.button_focus(control_id(slot), cx).clone();
        let (kind, toggled) = if place.current {
            (controls::ButtonKind::Selected, Toggled::True)
        } else {
            (controls::ButtonKind::Quiet, Toggled::False)
        };
        let ink = p.theme.menu_row(kind).foreground.rgb;
        let icon = place.icon();
        let id = item.label();
        let name = SharedString::from(place.location.label);
        let path = SharedString::from(place.location.full_path);
        let hint = path.clone();
        let row = controls::styled_menu_row(self.tab_navigation, cx, menu, id, id, kind, &focus)
            .justify_start()
            .role(Role::MenuItemRadio)
            .aria_toggled(toggled)
            .aria_label(name)
            .aria_description(path)
            .tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone())).into())
            .child(lead(icon, ink))
            .child(lines);
        self.popup_action(row, item, slot, &focus, cx)
    }

    fn popup_action(
        &self,
        row: Stateful<Div>,
        item: Item,
        slot: usize,
        focus: &FocusHandle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let epoch = self.sidebar.epoch;
        let target = modal::Target::Sidebar(epoch, slot);
        self.guarded_action(row, target, focus, cx, move |host, window, cx| {
            host.choose_item(item, epoch, slot, window, cx);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{NoopTextSystem, TextSystem, WindowTextSystem};
    use pell_design::appearance::COARSE_MENU_ROW_HEIGHT;
    use std::sync::Arc;

    #[test]
    fn sorting_offers_the_picker_the_other_size_and_the_order() {
        for (full, size, label, icon) in [
            (false, Item::Full, "Full sidebar", Icon::SidebarFull),
            (true, Item::Restore, "Restore sidebar", Icon::SidebarRestore),
        ] {
            let menu = Kind::Sort {
                full,
                picked: false,
            };
            // The rule and caption come between the actions and the order.
            assert_eq!(
                menu.parts(),
                [
                    Part::Item(Item::Browse),
                    Part::Item(size),
                    Part::Rule,
                    Part::Caption,
                    Part::Item(Item::Name),
                ]
            );
            assert_eq!(menu.items().count(), 3);
            assert_eq!((size.label(), size.icon()), (label, Some(icon)));
        }
    }

    #[test]
    fn five_items_fit_and_every_key_can_reach_both_ends() {
        for full in [false, true] {
            let menu = Kind::Sort { full, picked: true };
            let size = if full { Item::Restore } else { Item::Full };
            assert_eq!(
                menu.parts(),
                [
                    Part::Item(Item::Browse),
                    Part::Item(size),
                    Part::Rule,
                    Part::Item(Item::Refresh),
                    Part::Item(Item::CollapseAll),
                    Part::Rule,
                    Part::Caption,
                    Part::Item(Item::Name),
                ]
            );
            assert_eq!(menu.items().count(), MAX_ITEMS);
            assert_eq!(menu.trigger(), Some(SORT));
            for row in [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT] {
                for scale in [1_f32, 1.75] {
                    let snap = |value: f32| (value * scale).round() / scale;
                    let rows = [snap(row); MAX_ITEMS];
                    let tall = height(menu.parts(), &rows, snap(CAPTION_LINE));
                    let place = browser::popup((430., 390.), Popup::at_origin().anchor, tall);
                    assert!(tall <= place.max_height);
                    let areas = layout(menu.parts(), &rows, snap(CAPTION_LINE), place.width);
                    for (at, part) in [0, 1, 3, 4, 7].into_iter().enumerate() {
                        assert_eq!(resting(menu.parts(), at, 0.).expect("item").0, part);
                        assert!(areas[part].top + areas[part].height <= tall);
                        let next = (at + 1) % MAX_ITEMS;
                        for key in ["down", "tab"] {
                            assert_eq!(step(at, MAX_ITEMS, key, false), Some(next));
                        }
                        assert_eq!(step(next, MAX_ITEMS, "up", false), Some(at));
                        assert_eq!(step(next, MAX_ITEMS, "tab", true), Some(at));
                        assert_eq!(step(at, MAX_ITEMS, "home", false), Some(0));
                        assert_eq!(step(at, MAX_ITEMS, "end", false), Some(4));
                    }
                }
            }
        }
        assert_eq!(
            (Item::Refresh.label(), Item::Refresh.icon()),
            ("Refresh", Some(Icon::Retry))
        );
        assert_eq!(
            (Item::CollapseAll.label(), Item::CollapseAll.icon()),
            ("Collapse all", Some(Icon::CollapseAll))
        );
    }

    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.02, "{actual} != {expected}");
    }

    fn check(parts: &[Part], row: f32, width: f32, expected: &[[f32; 4]], total: f32) {
        let areas = layout(parts, &[row; MAX_ITEMS], CAPTION_LINE, width);
        assert_eq!(areas.len(), expected.len());
        for (area, [left, top, width, height]) in areas.into_iter().zip(expected) {
            near(area.left, *left);
            near(area.top, *top);
            near(area.width, *width);
            near(area.height, *height);
        }
        near(height(parts, &[row; MAX_ITEMS], CAPTION_LINE), total);
    }

    #[test]
    fn a_rule_and_the_caption_below_it_share_their_space() {
        let fine = MENU_ROW_HEIGHT;
        let coarse = COARSE_MENU_ROW_HEIGHT;
        assert_eq!((fine, coarse), (28., 36.));
        for full in [false, true] {
            let menu = Kind::Sort {
                full,
                picked: false,
            };
            let expected = [
                [4., 4., 286., 28.],
                [4., 32., 286., 28.],
                [10., 63., 268.84, 1.],
                [13., 68., 268., 17.04],
                [4., 90.04, 286., 28.],
            ];
            check(menu.parts(), fine, 294., &expected, 122.04);
            let expected = [
                [4., 4., 286., 36.],
                [4., 40., 286., 36.],
                [10., 79., 268.84, 1.],
                [13., 84., 268., 17.04],
                [4., 106.04, 286., 36.],
            ];
            check(menu.parts(), coarse, 294., &expected, 146.04);
            // A narrower menu keeps its insets, and the rule its share.
            let expected = [
                [4., 4., 192., 28.],
                [4., 32., 192., 28.],
                [10., 63., 180.48, 1.],
                [13., 68., 174., 17.04],
                [4., 90.04, 192., 28.],
            ];
            check(menu.parts(), fine, 200., &expected, 122.04);
        }
    }

    #[test]
    fn a_folder_menu_keeps_its_caption_below_the_padding() {
        let expected = [[13., 8., 268., 17.04], [4., 30.04, 286., 28.]];
        check(FOLDER, 28., 294., &expected, 62.04);
        let expected = [[13., 8., 268., 17.04], [4., 30.04, 286., 36.]];
        check(FOLDER, 36., 294., &expected, 70.04);
    }

    #[test]
    fn browsing_lists_its_places_above_the_picker() {
        for (parts, row, total) in [
            (PICKED, 28., 97.04),
            (PICKED, 36., 113.04),
            (NESTED, 28., 125.04),
            (NESTED, 36., 149.04),
        ] {
            let mut expected = vec![[13., 8., 268., 17.04], [4., 30.04, 286., row]];
            let mut bottom = 30.04 + row;
            if parts == NESTED {
                expected.push([4., bottom, 286., row]);
                bottom += row;
            }
            expected.push([10., bottom + 3., 268.84, 1.]);
            expected.push([4., bottom + 7., 286., row]);
            check(parts, row, 294., &expected, total);
        }
    }

    #[test]
    fn a_long_place_name_makes_only_its_own_row_taller() {
        assert_eq!(name_width(294.), 246.);
        assert_eq!(place_height(1, 20., 28.), 28.);
        assert_eq!(place_height(1, 20., 36.), 36.);
        let tall = place_height(3, 20., 28.);
        assert_eq!(tall, 68.);
        let rows = [28., tall, 28.];
        let areas = layout(NESTED, &rows, CAPTION_LINE, 294.);
        let items: Vec<_> = areas.iter().map(|area| (area.top, area.height)).collect();
        near(items[1].1, 28.);
        near(items[2].0, 58.04);
        near(items[2].1, tall);
        near(items[4].0, 58.04 + tall + 7.);
        near(height(NESTED, &rows, CAPTION_LINE), 125.04 + tall - 28.);
    }

    #[test]
    fn pointer_options_keep_their_anchor_at_each_edge() {
        let button = Popup::at_origin().anchor;
        for from in [LocationOrigin::Button, LocationOrigin::List] {
            assert_eq!(from.anchor(|| Some(button)), Some(button));
        }
        for left in [0., 110., 429.] {
            for top in [0., 120., 389.] {
                let at = point(px(left), px(top));
                let anchor = pointer_anchor(at);
                for from in [LocationOrigin::Pointer(at), LocationOrigin::ButtonAt(at)] {
                    assert_eq!(from.anchor(|| panic!("used button")), Some(anchor));
                }
                assert_eq!(
                    (anchor.left, anchor.top, anchor.width, anchor.height),
                    (left, top, 0., 0.)
                );
                let rows = [COARSE_MENU_ROW_HEIGHT; 2];
                let limit = browser::popup((430., 390.), anchor, 0.).max_height;
                if (left, top) == (110., 120.) {
                    let place = browser::popup((430., 390.), anchor, 80.);
                    assert_eq!((place.left, place.top), (110., 126.));
                }
                for painted in painted_lines() {
                    let caption = fit_caption(LOCATION, &rows, 900., painted, limit);
                    near(caption / painted, (caption / painted).round());
                    let tall = height(LOCATION, &rows, caption);
                    let place = browser::popup((430., 390.), anchor, tall);
                    assert!(place.left >= 8. && place.left + place.width <= 422.);
                    assert!(place.top >= 8. && place.top + tall <= 382.01);
                    assert!(tall <= limit);
                }
            }
        }
    }

    #[test]
    fn the_places_menu_opens_beside_either_button() {
        let area = |left, top, width| Area {
            left,
            top,
            width,
            height: 30.,
        };
        // Sort in the dock, the sheet and the full sidebar, where it ends level
        // with the tree. Then a button before the middle, and the location.
        for (client, trigger, left, top) in [
            ((740., 510.), area(236., 75., 28.), 236., 111.),
            ((740., 510.), area(688., 75., 28.), 422., 111.),
            ((430., 390.), area(236., 75., 28.), 8., 111.),
            ((430., 390.), area(378., 75., 28.), 112., 111.),
            ((1080., 720.), area(1028., 75., 28.), 762., 111.),
            ((430., 390.), area(204., 75., 28.), 128., 111.),
            ((740., 510.), area(52., 74., 212.), 52., 110.),
        ] {
            for parts in [PICKED, NESTED] {
                let tall = height(parts, &[MENU_ROW_HEIGHT; MAX_ITEMS], CAPTION_LINE);
                let place = browser::popup(client, trigger, tall);
                assert_eq!((place.left, place.top), (left, top));
                assert!(tall <= place.max_height);
            }
        }
    }

    #[test]
    fn collapse_binds_both_menus_once_and_matches_a_direct_host_call() {
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-collapse-menu-{}", std::process::id()));
        std::fs::create_dir(&root).expect("new test folder");
        std::fs::create_dir_all(root.join("folder/child")).expect("tree");
        let mut sessions = WindowSessions::empty();
        let browser = sessions.browser_mut();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.clone())));
        let finish = |browser: &mut Browser| {
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
        };
        finish(browser);
        let folder = browser.row(0).expect("folder").target;
        let expand = |sessions: &mut WindowSessions| {
            let browser = sessions.browser_mut();
            assert!(browser.toggle(&folder));
            finish(browser);
            let child = browser.row(1).expect("child").target;
            assert!(browser.focus(&child));
        };
        let idle = Some(HostInput::Idle);
        expand(&mut sessions);
        let call = sessions.capture_collapse(1).expect("host");
        let expected = sessions.collapse_all(call, 1, idle).expect("collapse");
        assert!(expected.changed);
        assert_eq!(expected.focused, Some(folder.key().id()));

        let mut sidebar = Sidebar::default();
        for location in [false, true] {
            expand(&mut sessions);
            let mount = |sidebar: &mut Sidebar, sessions: &mut WindowSessions| {
                let browser = sessions.browser();
                let kind = if location {
                    Kind::Location {
                        place: browser.places().pop().expect("place"),
                        from: LocationOrigin::Button,
                        target: browser.path_target(Destination::Current).expect("path"),
                    }
                } else {
                    Kind::sort(Mode::Dock, browser)
                };
                let popup = Popup::new(kind, Popup::at_origin().anchor, Size::default(), true);
                let slot = FIRST_ITEM
                    + popup
                        .items()
                        .position(|i| i == Item::CollapseAll)
                        .expect("option");
                sidebar.mount_popup(popup, sessions);
                (sidebar.epoch(), slot)
            };
            let (old, slot) = mount(&mut sidebar, &mut sessions);
            let (epoch, current) = mount(&mut sidebar, &mut sessions);
            assert_eq!(slot, current);
            for (mount, wrong) in [(old, slot), (epoch, FIRST_ITEM)] {
                assert_eq!(
                    sidebar.collapse_option(&mut sessions, mount, wrong, idle),
                    Err(CollapseRefusal::Stale)
                );
            }
            assert_eq!(
                sidebar.collapse_option(&mut sessions, epoch, slot, idle),
                Ok(expected)
            );
            assert_eq!(sessions.browser().count(), 1);
            assert_eq!(
                sidebar.collapse_option(&mut sessions, epoch, slot, idle),
                Err(CollapseRefusal::Denied)
            );
        }
        std::fs::remove_dir_all(root).expect("remove tree");
    }

    #[test]
    fn the_places_menu_follows_the_location_and_its_button() {
        let temporary = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder");
        let root = temporary.join(format!("pell-places-{}", std::process::id()));
        std::fs::create_dir_all(root.join("same/same")).expect("folders");
        let finish = |browser: &mut Browser| {
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
        };
        let mut browser = Browser::default();
        assert!(browser.places().is_empty(), "the picker opens directly");
        let modes = [Mode::Dock, Mode::Sheet, Mode::Full];
        for mode in modes {
            assert_eq!(Kind::sort(mode, &browser).items().count(), 3);
        }
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.join("same"))));
        finish(&mut browser);
        let menu = |browser: &Browser, from| Kind::Browse {
            from,
            places: browser.places(),
        };

        for mode in modes {
            let sort = Kind::sort(mode, &browser);
            assert_eq!(sort.items().count(), 5);
            assert_eq!(
                sort.items().nth(1),
                Some(if mode == Mode::Full {
                    Item::Restore
                } else {
                    Item::Full
                })
            );
        }
        let picked = menu(&browser, Origin::Sort);
        assert_eq!(picked.parts(), PICKED);
        assert_eq!(picked.trigger(), Some(SORT));
        assert!(
            picked
                .place(Item::Picked)
                .is_some_and(|place| place.current)
        );
        assert!(picked.place(Item::Current).is_none());
        // A place shows its folder's state, not what an item does.
        assert_eq!([Item::Picked, Item::Current].map(Item::icon), [None; 2]);
        assert_eq!(Item::Open.label(), "Open folder…");
        assert_eq!(Item::Open.icon(), Some(Icon::FolderBrowse));

        let target = browser
            .path_target(Destination::Current)
            .expect("current location");
        let options = |from| Kind::Location {
            place: picked.place(Item::Picked).expect("location").clone(),
            from,
            target,
        };
        let mut sidebar = Sidebar::default();
        for (from, anchor, focus) in [
            (LocationOrigin::Button, Some(BROWSE), Some(BROWSE)),
            (
                LocationOrigin::ButtonAt(point(px(110.), px(120.))),
                None,
                Some(BROWSE),
            ),
            (LocationOrigin::List, Some(BROWSE), None),
            (
                LocationOrigin::Pointer(point(px(429.), px(389.))),
                None,
                None,
            ),
        ] {
            let kind = options(from);
            assert_eq!(
                kind.parts(),
                [
                    Part::Caption,
                    Part::Item(Item::Refresh),
                    Part::Item(Item::CollapseAll)
                ]
            );
            assert_eq!(kind.caption(), "same");
            assert_eq!(kind.label(), text::FOLDER_OPTIONS);
            assert!(!kind.is_gone(&browser));
            assert_eq!((kind.anchor_slot(), kind.trigger()), (anchor, focus));
            sidebar.popup = Some(Popup {
                kind,
                ..Popup::at_origin()
            });
            assert!(!sidebar.opened_from(BROWSE));
        }
        let inner = browser.row(0).expect("inner folder").target;
        assert!(browser.enter(&inner));
        assert!(picked.is_gone(&browser));
        assert!(options(LocationOrigin::Button).is_gone(&browser));
        finish(&mut browser);
        let nested = menu(&browser, Origin::Location);
        assert_eq!(nested.parts(), NESTED);
        assert_eq!(nested.items().count(), 3);
        assert_eq!(nested.trigger(), Some(BROWSE));
        // Equal names have different paths, and only one is marked.
        let outer = nested.place(Item::Picked).expect("picked folder");
        let current = nested.place(Item::Current).expect("current folder");
        assert_eq!(outer.location.label, current.location.label);
        assert_ne!(outer.location.full_path, current.location.full_path);
        assert_eq!((outer.current, current.current), (false, true));
        // Listing the folder again keeps the menu.
        browser.refresh();
        finish(&mut browser);
        assert!(!nested.is_gone(&browser));
        let target = outer.target;
        assert!(browser.visit_place(&target));
        assert!(nested.is_gone(&browser));
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn a_folder_menu_is_over_once_its_row_has_another_place() {
        let temporary = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder");
        let root = temporary.join(format!("pell-moved-row-{}", std::process::id()));
        std::fs::create_dir_all(root.join("m")).expect("folder");
        std::fs::write(root.join("a.md"), "").expect("file");
        let finish = |browser: &mut Browser| {
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
        };
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.clone())));
        finish(&mut browser);

        let entry = browser.row(1).expect("folder").target;
        assert!(browser.focus(&entry));
        let list = browser::List {
            viewport: 300.,
            start: 0.,
            pitch: browser::ROW_PITCH,
            face: browser::ROW_HEIGHT,
            bottom: browser::PANEL_PADDING,
            rows: browser.count(),
        };
        let mut popup = Popup {
            kind: Kind::Row {
                target: browser
                    .path_target(Destination::Entry(entry))
                    .expect("folder path target"),
                kind: EntryKind::Folder,
                name: "m".into(),
            },
            ..Popup::at_origin()
        };
        assert_eq!(popup.kind.parts(), [Part::Caption, Part::Item(Item::Enter)]);
        assert_eq!(
            (popup.kind.trigger(), popup.kind.anchor_slot()),
            (None, None)
        );
        popup.stand = Some(Stand::new(list, 1, 0.));
        assert!(popup.is_over(gpui::size(px(430.), px(390.)), Some(1), &browser));
        let found = |popup: &Popup, browser: &Browser| {
            let row = popup.kind.menu_row(browser);
            (row, popup.is_over(popup.client, row, browser))
        };
        assert_eq!(found(&popup, &browser), (Some(1), false));
        browser.refresh();
        finish(&mut browser);
        assert_eq!(found(&popup, &browser), (Some(1), false));

        // The folder is still there, but another order gives it another row.
        browser.set_folders_first(true);
        assert_eq!(found(&popup, &browser), (Some(0), true));
        browser.set_folders_first(false);
        assert_eq!(found(&popup, &browser), (Some(1), false));

        std::fs::remove_dir(root.join("m")).expect("remove");
        browser.refresh();
        finish(&mut browser);
        assert_eq!(found(&popup, &browser), (None, true));
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn path_menu_parts_follow_the_row_kind_and_platform_capabilities() {
        let mut browser = Browser::default();
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-path-menu-{}", std::process::id()));
        std::fs::create_dir(&root).expect("create folder");
        std::fs::write(root.join("note.md"), "").expect("file");
        let choice = browser.begin_choice();
        assert!(browser.finish_choice(choice, Some(root.clone())));
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
        let target = browser.path_target(Destination::Current).expect("current");
        let location = Kind::Location {
            place: browser.places().pop().expect("current place"),
            from: LocationOrigin::Button,
            target,
        };
        let offered = |mode: &Kind, clipboard| {
            let parts = mode.menu_parts(clipboard);
            items(&parts).collect::<Vec<_>>()
        };
        let copy = Item::Path(PathAction::Copy);
        let reveal = Item::Path(PathAction::Reveal);
        let mut expected = vec![Item::Refresh, Item::CollapseAll, copy];
        if cfg!(any(target_os = "macos", windows)) {
            expected.push(reveal);
        }
        assert_eq!(offered(&location, true), expected);
        expected.retain(|&item| item != copy);
        assert_eq!(offered(&location, false), expected);

        let row = browser.row(0).expect("file row");
        let target = browser
            .path_target(Destination::Entry(row.target))
            .expect("file target");
        for kind in [
            EntryKind::Folder,
            EntryKind::File,
            EntryKind::Link,
            EntryKind::Unavailable,
        ] {
            let row = Kind::Row {
                target,
                kind,
                name: "name".into(),
            };
            if kind == EntryKind::Unavailable {
                assert!(offered(&row, true).is_empty());
                continue;
            }
            let actions = offered(&row, false);
            let can_reveal =
                cfg!(target_os = "macos") || (cfg!(windows) && kind != EntryKind::Link);
            let mut expected = Vec::new();
            if kind == EntryKind::Folder {
                expected.push(Item::Enter);
                assert!(row.menu_parts(true).contains(&Part::Rule));
            }
            if can_reveal {
                expected.push(reveal);
            }
            assert_eq!(actions, expected);
            let end = usize::from(kind == EntryKind::Folder);
            expected.insert(end, copy);
            expected.insert(end + 1, Item::Path(PathAction::CopyRelative));
            assert_eq!(offered(&row, true), expected);
        }
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn the_first_and_last_items_show_the_ends_of_a_menu() {
        // The menu can move 71 px, 5 of them below Open folder….
        assert_eq!(resting(NESTED, 0, 71.), Some((0, Some(0.))));
        assert_eq!(resting(NESTED, 1, 71.), Some((2, None)));
        assert_eq!(resting(NESTED, 2, 71.), Some((4, Some(71.))));
        assert_eq!(resting(NESTED, 3, 71.), None);
        assert_eq!(resting(PICKED, 1, 71.), Some((3, Some(71.))));
        // The only item is the last. It has to be in view.
        assert_eq!(resting(FOLDER, 0, 9.), Some((1, Some(9.))));
    }

    #[test]
    fn a_menu_can_scroll_through_all_of_its_height() {
        // GPUI adds the card's padding to the span of the boxes in it, which has
        // their padding but not the margin above the first.
        let scrolls = |areas: &[Area], shown: f32| {
            let boxes = areas.iter().zip(gaps(areas)).map(|(area, gap)| {
                let mut part = spaced(gap, div());
                let style = part.style();
                assert!(style.margin.top.is_none());
                assert_eq!(style.padding.top, Some(px(gap).into()));
                gap + area.height
            });
            boxes.sum::<f32>() + 2. * MENU_INSET - shown
        };
        // Two names of 240 letters in a low window, below either button.
        let rows = [168., 168., MENU_ROW_HEIGHT];
        for (width, left, top) in [430., 740., 1080.]
            .into_iter()
            .flat_map(|width| [(width, 20., 96.), (width, 238., 52.)])
        {
            let anchor = Area {
                left,
                top,
                width: 28.,
                height: 30.,
            };
            let space = browser::popup((width, 400.), anchor, 0.);
            let areas = layout(NESTED, &rows, CAPTION_LINE, space.width);
            let limit = scrolls(&areas, space.max_height);
            assert!(limit > 0., "the menu is too tall for the window");
            // At the end, the last item stops the whole inset above the edge.
            let last = areas.last().expect("an item");
            near(
                space.max_height - (last.top + last.height - limit),
                MENU_INSET,
            );
            assert_eq!(areas[0].top, MENU_INSET + 4.);
        }
        for full in [false, true] {
            let parts = Kind::Sort {
                full,
                picked: false,
            }
            .parts();
            let areas = layout(parts, &[MENU_ROW_HEIGHT; MAX_ITEMS], CAPTION_LINE, 294.);
            near(scrolls(&areas, 100.), 22.04);
        }
    }

    #[test]
    fn a_long_folder_name_wraps_between_words_and_inside_one() {
        let fonts = Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new())));
        let text = WindowTextSystem::new(fonts);
        // Every letter here is 7.2 px wide, and an emoji twice that.
        let lines = |name: &str, width| {
            let run = gpui::TextStyle::default().to_run(name.len());
            lines::wrap(&text, name, CAPTION_SIZE, &run, width).len()
        };
        let width = caption_width(294.);
        assert_eq!(width, 268.);
        for (name, expected) in [
            (text::SORT_BY.to_owned(), 1),
            ("a".repeat(36), 1),
            ("a".repeat(37), 1),
            ("a".repeat(38), 2),
            ("a".repeat(100), 3),
            (format!("{} {}", "a".repeat(30), "b".repeat(30)), 2),
            ("\u{1f4c1}".repeat(40), 3),
        ] {
            assert_eq!(lines(&name, width), expected, "{name}");
        }
        assert_eq!(lines(&"a".repeat(36), caption_width(200.)), 2);
    }

    #[test]
    fn a_wrapped_caption_moves_only_what_is_below_it() {
        // At 100%, 125%, 150% and 200%.
        for scale in [1_f32, 1.25, 1.5, 2.] {
            let painted = (CAPTION_LINE * scale).round() / scale;
            assert_eq!(caption_height(1, painted), CAPTION_LINE);
            for lines in 1..=6 {
                let caption = caption_height(lines, painted);
                // The box and its text round to the same device pixels.
                let text = lines as f32 * painted * scale;
                near((caption * scale).round(), text);
                let [name, item] = layout(FOLDER, &[MENU_ROW_HEIGHT], caption, 294.)[..] else {
                    panic!("a caption and one item");
                };
                near(name.top, 8.);
                near(name.height, caption);
                near(item.top, 8. + caption + 5.);
                near(
                    height(FOLDER, &[MENU_ROW_HEIGHT], caption),
                    62.04 + caption - CAPTION_LINE,
                );
            }
        }
    }

    /// A caption line as painted at each supported scale.
    fn painted_lines() -> [f32; 5] {
        [1_f32, 1.25, 1.5, 1.75, 2.].map(|scale| (CAPTION_LINE * scale).round() / scale)
    }

    #[test]
    fn an_oversized_caption_shows_whole_lines_and_leaves_its_items_in_view() {
        let anchor = Area {
            left: 238.,
            top: 300.,
            width: 26.,
            height: 30.,
        };
        for (row, painted) in [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT]
            .into_iter()
            .flat_map(|row| painted_lines().map(|painted| (row, painted)))
        {
            let space = browser::popup((430., 390.), anchor, 0.);
            let fit = |lines| {
                let caption = caption_height(lines, painted);
                fit_caption(FOLDER, &[row], caption, painted, space.max_height)
            };
            // A caption that fits keeps its height.
            assert_eq!(fit(1), CAPTION_LINE);
            assert_eq!(fit(3), caption_height(3, painted));
            let caption = fit(60);
            let lines = caption / painted;
            near(lines, lines.round());
            let tall = height(FOLDER, &[row], caption);
            assert!(tall <= space.max_height + 0.01);
            assert!(tall + painted > space.max_height, "one more line fits");
            let place = browser::popup((430., 390.), anchor, tall);
            assert_eq!(
                (place.width, place.max_height),
                (space.width, space.max_height)
            );
            near(place.top + tall, 382.);
            let item = layout(FOLDER, &[row], caption, place.width)[1];
            near(item.top + item.height + MENU_INSET, tall);
        }
        // Without any room it keeps one line, and the whole menu scrolls.
        assert_eq!(fit_caption(FOLDER, &[MENU_ROW_HEIGHT], 500., 17., 20.), 17.);
    }

    #[test]
    fn page_keys_stop_at_whole_lines_and_repeat_one() {
        let space = browser::popup((430., 390.), Popup::at_origin().anchor, 0.);
        for (lines, painted) in [18, 19, 60]
            .into_iter()
            .flat_map(|lines| painted_lines().map(|painted| (lines, painted)))
        {
            let caption = caption_height(lines, painted);
            let shown = fit_caption(
                FOLDER,
                &[MENU_ROW_HEIGHT],
                caption,
                painted,
                space.max_height,
            );
            let limit = lines as f32 * painted - shown;
            let page = (shown / painted).round() - 1.;
            let turn = |key, top| page_caption(key, top, shown, limit, painted);
            let mut top = 0.;
            // One more press than it takes stays at the end.
            for press in 1..=lines {
                top = turn("pagedown", top).expect("a page down");
                near(top, (press as f32 * page * painted).min(limit));
            }
            near(top, limit);
            for press in 1..=lines {
                top = turn("pageup", top).expect("a page up");
                near(top, (limit - press as f32 * page * painted).max(0.));
            }
            assert_eq!(top, 0.);
            // The pointer can stop between two lines. The next page is aligned
            // again and repeats a line that was whole.
            let between = 1.5 * painted;
            near(
                turn("pagedown", between).expect("a page down"),
                ((1. + page) * painted).min(limit),
            );
            assert_eq!(turn("pageup", between), Some(0.));
            // The items keep every other key.
            for key in [
                "up", "down", "home", "end", "tab", "enter", "space", "escape",
            ] {
                assert_eq!(turn(key, 0.), None, "{key}");
            }
        }
    }

    #[test]
    fn pages_end_at_the_last_line_when_the_limit_is_rounded() {
        let space = browser::popup((430., 390.), Popup::at_origin().anchor, 0.);
        for scale in [1_f32, 1.25, 1.5, 1.75, 2.] {
            let painted = (CAPTION_LINE * scale).round() / scale;
            for lines in [17, 60] {
                let caption = caption_height(lines, painted);
                let shown = fit_caption(
                    FOLDER,
                    &[MENU_ROW_HEIGHT],
                    caption,
                    painted,
                    space.max_height,
                );
                let last = lines as f32 * painted - shown;
                let page = shown - painted;
                // The text can be a device pixel taller than its lines, and the
                // limit has two decimals.
                for extra in [0., 1.] {
                    let limit = ((last + extra / scale) * 100.).round() / 100.;
                    let turn = |key, top| {
                        page_caption(key, top, shown, limit, painted).expect("a page key")
                    };
                    let mut top = 0.;
                    for _ in 0..lines {
                        top = turn("pagedown", top);
                        assert!(top <= limit);
                    }
                    near(top, last);
                    // The pointer stops at the limit itself. The first line there
                    // becomes the last one of the page before.
                    near(turn("pagedown", limit), last);
                    near(turn("pageup", limit), (last - page).max(0.));
                    assert_eq!(turn("pageup", limit), turn("pageup", top));
                }
            }
        }
        // 17 lines at 150%, with 14 shown and 79 device pixels to scroll.
        let painted = 26. / 1.5;
        let end = page_caption("pagedown", 0., 14. * painted, 52.67, painted);
        near(end.expect("a page down") * 1.5, 78.);
    }

    #[test]
    fn a_page_key_shows_the_focus_after_a_pointer_opened_the_menu() {
        let menu = Popup::at_origin();
        let press = |key: &str, limit: f32| {
            let mut tab_navigation = false;
            let used = menu.turn_page(key, px(255.), px(limit), px(17.), &mut tab_navigation);
            assert_eq!(used, tab_navigation, "{key}");
            used
        };
        // At the start, on the way and at the end.
        for (key, offset) in [
            ("pageup", 0.),
            ("pagedown", -51.),
            ("pagedown", -51.),
            ("pageup", 0.),
        ] {
            assert!(press(key, 51.), "{key}");
            assert_eq!(menu.caption.offset().y, px(offset), "{key}");
        }
        // Neither another key nor a caption that fits takes it.
        assert!(!press("a", 51.));
        assert!(!press("pagedown", 0.));
        assert_eq!(menu.caption.offset().y, px(0.));
    }

    #[test]
    fn a_new_menu_starts_at_the_first_line_of_its_caption() {
        let read = Popup::at_origin();
        read.caption.set_offset(point(px(0.), px(-64.)));
        assert_eq!(Popup::at_origin().caption.offset().y, px(0.));
        assert_eq!(read.caption.offset().y, px(-64.));
    }

    #[test]
    fn menus_align_with_their_trigger_and_stay_in_the_window() {
        let sort = |left| Area {
            left,
            top: 75.,
            width: 28.,
            height: 30.,
        };
        for (client, full, trigger, left) in [
            ((740., 510.), false, 236., 236.),
            // In the full sidebar it ends with the button.
            ((740., 510.), true, 688., 422.),
            ((1080., 720.), true, 1028., 762.),
            ((430., 390.), true, 378., 112.),
            // Past the middle of the smallest window, the left margin comes
            // before the button's edge. Before the middle, the right one does.
            ((430., 390.), false, 236., 8.),
            ((430., 390.), false, 204., 128.),
        ] {
            let tall = height(
                Kind::Sort {
                    full,
                    picked: false,
                }
                .parts(),
                &[MENU_ROW_HEIGHT; MAX_ITEMS],
                CAPTION_LINE,
            );
            let place = browser::popup(client, sort(trigger), tall);
            assert_eq!((place.left, place.top, place.width), (left, 111., 294.));
            assert!(tall <= place.max_height);
        }
        // Without room below, the whole menu moves up to the bottom margin.
        let low = Area {
            left: 238.,
            top: 420.,
            width: 26.,
            height: 30.,
        };
        for parts in [
            FOLDER,
            Kind::Sort {
                full: false,
                picked: false,
            }
            .parts(),
        ] {
            for row in [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT] {
                let tall = height(parts, &[row; MAX_ITEMS], CAPTION_LINE);
                let place = browser::popup((740., 510.), low, tall);
                near(place.top + tall, 502.);
            }
        }
    }

    #[test]
    fn window_and_document_shortcuts_stop_at_the_menu() {
        let event = |key: &'static str, primary: bool| {
            let mut keystroke = gpui::Keystroke::parse(key).expect("key");
            if primary {
                keystroke.modifiers.platform = cfg!(target_os = "macos");
                keystroke.modifiers.control = !cfg!(target_os = "macos");
            }
            KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }
        };
        for key in ["tab", "shift-tab", "ctrl-tab", "ctrl-shift-tab", "alt-tab"] {
            assert!(reaches_window(&event(key, false)), "{key}");
        }
        for key in ["n", "o", "s", "shift-s", "w"] {
            let mut event = event(key, true);
            assert!(reaches_window(&event), "{key}");
            // Its repeats do not get through either.
            event.is_held = true;
            assert!(reaches_window(&event), "{key}");
        }
        // The focused item handles its own keys.
        for key in ["enter", "space", "down", "escape", "n"] {
            assert!(!reaches_window(&event(key, false)), "{key}");
        }
    }

    #[test]
    fn keys_stay_in_the_menu_and_leave_activation_to_the_item() {
        for (key, shift, from, to) in [
            ("down", false, 1, 0),
            ("up", false, 0, 1),
            ("tab", false, 1, 0),
            ("tab", true, 0, 1),
            ("home", false, 1, 0),
            ("end", false, 0, 1),
        ] {
            assert_eq!(step(from, 2, key, shift), Some(to), "{key}");
            assert_eq!(step(0, 1, key, shift), Some(0), "{key}");
        }
        for key in ["enter", "space", "a", "left"] {
            assert_eq!(step(0, 2, key, false), None);
        }
    }
}
