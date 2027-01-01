//! The menus that open from the sidebar's own controls: sorting and browsing,
//! and entry or location options. They list only what works now.
use super::{BROWSE, FIRST_ITEM, Mode, SORT, ShowOffer, Sidebar, control_id, lines, tree::Stand};
use crate::{
    Host, Palette,
    controls::{self, MENU_LINE_HEIGHT},
    desktop::close_request,
    files::PathAction,
    icon::Icon,
    menu, modal,
    new_note::file_shortcut,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString,
    Size, Stateful, Window, div, point, prelude::*, px, rgb,
};
use pell_design::{
    LABEL_SIZE,
    appearance::MENU_INSET,
    placement::browser::{self, Area},
};
use pell_views::{
    presentation::{
        files::{
            labels as text,
            menu::{OptionAction, SortAction, options, sort_with_show},
        },
        sidebar::{Destination, EntryKind, Target as Entry},
    },
    tool::Tool,
    window::{
        CollapseRefusal, CollapseSummary, FolderOptions, HostInput, ResizeSidebar, WindowSessions,
        browser::{Browser, PathTarget, Place},
    },
};

use pell_interface::{
    Entry as Action, Event, FrameId, Id, Node, Role as Meaning, Settlement, Surface, Update,
    Window as MenuWindow,
    layout::{
        CAPTION_LINE, CAPTION_SIZE, Part as Piece, caption_height, caption_width, fit_caption,
        gaps, height, name_width, page_caption, place_height, resting,
    },
};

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
    Sort {
        mode: Mode,
        picked: bool,
        show: Option<ShowOffer>,
    },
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
    port: Box<dyn MenuWindow<usize, Icon>>,
    bindings: Vec<Item>,
    resize: Option<ResizeSidebar>,
    options: Option<FolderOptions>,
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
    Sort(SortAction),
    Option(OptionAction),
    Enter,
    Picked,
    Current,
    Open,
    Path(PathAction),
}

impl Item {
    fn option(self) -> Option<OptionAction> {
        match self {
            Self::Sort(SortAction::Option(action)) | Self::Option(action) => Some(action),
            _ => None,
        }
    }
}

fn resumes_show(accepted: Option<Item>) -> bool {
    accepted.and_then(Item::option) == Some(OptionAction::Refresh)
}

/// Legacy siblings stay on the same interaction route until their owners
/// supply declarations. The shared adapter never receives this enum.
type Intent = Node<Item, Icon>;

fn command(id: Id, item: Item, tool: Tool) -> Intent {
    Node::Command(Action::new(id, item, tool.label(), Some(tool.icon())))
}

/// Native labels reserve \! for escapes and double it on literal names.
/// Keep the original label on the place for identity checks.
fn menu_name(label: &str) -> String {
    if label.is_empty() || !label.trim().is_empty() {
        return label.to_owned();
    }
    let mut visible = String::from(r"\!");
    for ch in label.chars() {
        visible.extend(ch.escape_unicode());
    }
    visible
}

impl Kind {
    pub(super) fn sort(mode: Mode, browser: &Browser) -> Self {
        Self::Sort {
            mode,
            picked: browser.state().is_some(),
            show: None,
        }
    }

    fn with_show(mut self, offer: Option<ShowOffer>) -> Self {
        if let Self::Sort {
            picked: true, show, ..
        } = &mut self
        {
            *show = offer;
        }
        self
    }

    fn check_offer(&self, current: impl FnOnce(&ShowOffer) -> bool) -> Result<(), CollapseRefusal> {
        let Self::Sort {
            show: Some(offer), ..
        } = self
        else {
            return Err(CollapseRefusal::Stale);
        };
        current(offer).then_some(()).ok_or(CollapseRefusal::Stale)
    }

    fn declarations(&self) -> Vec<Intent> {
        match self {
            Self::Sort { mode, picked, show } => sort_with_show(*mode, *picked, show.is_some())
                .into_iter()
                .map(|node| node.map(Item::Sort))
                .collect(),
            Self::Location { place, .. } => vec![
                Node::Caption(menu_name(&place.location.label)),
                options().map(Item::Option),
            ],
            Self::Row {
                kind: EntryKind::Folder,
                name,
                ..
            } => vec![
                Node::Caption(menu_name(name)),
                command("files.enter", Item::Enter, Tool::BrowseFolder),
            ],
            Self::Row { name, .. } => vec![Node::Caption(menu_name(name))],
            Self::Browse { places, .. } => {
                let mut group = vec![Node::Caption(text::BROWSE_TITLE.to_owned())];
                for (id, item, place) in [
                    ("files.picked", Item::Picked, places.first()),
                    ("files.current", Item::Current, places.get(1)),
                ] {
                    if let Some(place) = place {
                        let mut e = Action::new(
                            id,
                            item,
                            menu_name(&place.location.label),
                            Some(place.icon()),
                        );
                        e.checked = Some(place.current);
                        e.description = Some(place.location.full_path.clone());
                        group.push(Node::Command(e));
                    }
                }
                vec![
                    Node::Group(group),
                    Node::Group(vec![command("files.open", Item::Open, Tool::OpenFolder)]),
                ]
            }
        }
    }

    fn path_target(&self) -> Option<(PathTarget, EntryKind)> {
        match *self {
            Self::Row { target, kind, .. } => Some((target, kind)),
            Self::Location { target, .. } => Some((target, EntryKind::Folder)),
            _ => None,
        }
    }

    fn menu(&self, clipboard: bool) -> Vec<Intent> {
        let mut nodes = self.declarations();
        if let Some((target, kind)) = self.path_target() {
            let paths: Vec<_> = [
                (
                    PathAction::Copy,
                    "files.copy",
                    text::COPY_PATH,
                    Icon::CopyPath,
                ),
                (
                    PathAction::CopyRelative,
                    "files.relative",
                    text::COPY_RELATIVE_PATH,
                    Icon::CopyRelativePath,
                ),
                (
                    PathAction::Reveal,
                    "files.reveal",
                    text::REVEAL_PATH,
                    Icon::Reveal,
                ),
            ]
            .into_iter()
            .filter(|(action, ..)| action.available(kind, clipboard))
            .filter(|(action, ..)| *action != PathAction::CopyRelative || target.entry().is_some())
            .map(|(action, id, label, icon)| {
                Node::Command(Action::new(id, Item::Path(action), label, Some(icon)))
            })
            .collect();
            if !paths.is_empty() {
                nodes.push(Node::Group(paths));
            }
        }
        nodes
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

fn bind(nodes: Vec<Intent>, factory: menu::Factory) -> Option<Bound> {
    let mut bindings = Vec::new();
    let nodes = nodes
        .into_iter()
        .map(|node| {
            node.map(|action| {
                let index = bindings.len();
                bindings.push(action);
                index
            })
        })
        .collect();
    let port = factory(Surface::Menu(nodes)).ok()?;
    Some(Bound { bindings, port })
}

struct Bound {
    port: Box<dyn MenuWindow<usize, Icon>>,
    bindings: Vec<Item>,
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

impl Sidebar {
    fn mount_popup(&mut self, popup: Popup, sessions: &mut WindowSessions) {
        self.show_popup(popup);
        let mode = self.mode();
        let Some(popup) = &mut self.popup else {
            return;
        };
        match popup.kind {
            Kind::Sort { mode: offered, .. } => {
                if offered == mode
                    && !popup.kind.is_gone(sessions.browser())
                    && let Some(sort) = sessions.capture_sort(self.epoch, mode)
                {
                    popup.resize = Some(sort.resize);
                    popup.options = sort.options;
                }
            }
            Kind::Location { .. } => popup.options = sessions.capture_options(self.epoch),
            Kind::Browse { .. } | Kind::Row { .. } => {}
        }
    }

    /// Take the host request once. Check its actual slot and live authority
    /// before returning an action that can survive focus restoration.
    fn admit_request(
        &mut self,
        sessions: &mut WindowSessions,
        epoch: u64,
        slot: usize,
        input: Option<HostInput>,
    ) -> Result<(Item, Option<CollapseSummary>), CollapseRefusal> {
        if !self.admits(epoch, Some(slot)) {
            return Err(CollapseRefusal::Stale);
        }
        let mode = self.mode();
        let popup = self.popup.as_mut().ok_or(CollapseRefusal::Stale)?;
        let item = popup.take_request(slot).ok_or(CollapseRefusal::Stale)?;
        match item {
            Item::Sort(SortAction::Show) => {
                if popup.resize.is_none() || popup.options.is_none() {
                    return Err(CollapseRefusal::Denied);
                }
                // Show owns this release. Drop both scoped siblings together.
                popup.resize = None;
                popup.options = None;
                if input != Some(HostInput::Idle)
                    || sessions.is_terminal()
                    || sessions.checking_close()
                    || sessions.pending_review().is_some()
                    || sessions.opening()
                    || sessions.writer().is_some()
                {
                    return Err(CollapseRefusal::Busy);
                }
                if !matches!(popup.kind, Kind::Sort { mode: offered, picked: true, show: Some(_) }
                    if offered == mode)
                    || popup.kind.is_gone(sessions.browser())
                {
                    return Err(CollapseRefusal::Stale);
                }
                Ok((item, None))
            }
            Item::Sort(SortAction::Resize(action)) => {
                let call = popup.resize.take().ok_or(CollapseRefusal::Denied)?;
                let accepted = sessions.resize_sidebar(call, action, self.epoch, mode, input)?;
                Ok((Item::Sort(SortAction::Resize(accepted)), None))
            }
            Item::Sort(SortAction::Option(action)) | Item::Option(action) => {
                let summary = self.folder_option(sessions, epoch, slot, action, input)?;
                Ok((item, summary))
            }
            Item::Sort(SortAction::Browse | SortAction::Name)
            | Item::Enter
            | Item::Picked
            | Item::Current
            | Item::Open
            | Item::Path(_) => Ok((item, None)),
        }
    }

    fn folder_option(
        &mut self,
        sessions: &mut WindowSessions,
        epoch: u64,
        slot: usize,
        action: OptionAction,
        input: Option<HostInput>,
    ) -> Result<Option<CollapseSummary>, CollapseRefusal> {
        if !self.admits(epoch, Some(slot)) {
            return Err(CollapseRefusal::Stale);
        }
        let popup = self.popup.as_mut().ok_or(CollapseRefusal::Stale)?;
        if popup.item_at(slot).and_then(Item::option) != Some(action) {
            return Err(CollapseRefusal::Stale);
        }
        let pair = popup.options.take().ok_or(CollapseRefusal::Denied)?;
        match action {
            OptionAction::CollapseAll => sessions
                .collapse_all(pair.collapse, self.epoch, input)
                .map(Some),
            OptionAction::Refresh => sessions
                .refresh_folder(pair.refresh, self.epoch, input)
                .map(|()| None),
        }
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
    fn create(
        kind: Kind,
        anchor: Area,
        client: Size<Pixels>,
        clipboard: bool,
        factory: menu::Factory,
    ) -> Option<Self> {
        let Bound { port, bindings } = bind(kind.menu(clipboard), factory)?;
        Some(Self {
            kind,
            port,
            bindings,
            resize: None,
            options: None,
            anchor,
            client,
            stand: None,
            caption: ScrollHandle::new(),
            scroll: ScrollHandle::new(),
        })
    }

    #[cfg(test)]
    fn new(kind: Kind, anchor: Area, client: Size<Pixels>, clipboard: bool) -> Self {
        Self::create(kind, anchor, client, clipboard, pell_host::mount).expect("menu")
    }

    pub(super) fn count(&self) -> usize {
        self.port.frame().rows.len()
    }

    fn item_at(&self, slot: usize) -> Option<Item> {
        self.bindings.get(slot.checked_sub(FIRST_ITEM)?).copied()
    }

    fn take_request(&mut self, slot: usize) -> Option<Item> {
        let binding = self.port.take_request()?;
        if slot.checked_sub(FIRST_ITEM)? != binding {
            return None;
        }
        self.item_at(slot)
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
        let Some((part, top)) = resting(&self.port.frame().parts, item, limit) else {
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
                mode: Mode::Dock,
                picked: false,
                show: None,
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
        let Some(factory) = self.sidebar.menu_factory else {
            return;
        };
        let Some(mut popup) =
            Popup::create(kind, anchor, window.viewport_size(), clipboard, factory)
        else {
            return;
        };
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
        let kind =
            Kind::sort(self.sidebar.mode(), self.sessions.browser()).with_show(self.show_offer());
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

    /// Restore the trigger before resuming the old walk or cancelling its line.
    fn dismiss_popup(
        &mut self,
        accepted: Option<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Popup> {
        let popup = self.close_popup(window, cx)?;
        if resumes_show(accepted) {
            self.resume_show_after_refresh(window, cx);
        } else {
            self.cancel_show(window, cx);
        }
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
            // A covering decision already owns focus.
            self.sidebar.popup = None;
            self.cancel_show(window, cx);
            return;
        }
        let browser = self.sessions.browser();
        let row = popup.kind.menu_row(browser);
        if popup.is_over(window.viewport_size(), row, browser) {
            self.dismiss_popup(None, window, cx);
            if let Some(row) = row {
                self.scroll_tree(row);
            }
            return;
        }
        let count = popup.count();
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
            if popup.options.is_some() && popup.anchor != anchor {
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
        self.dismiss_popup(None, window, cx);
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
        // Native guarded buttons finish Enter and Space on release.
        if matches!(key.key.as_str(), "enter" | "space") {
            return false;
        }
        // The item keeps the focus and stays in view while the name moves.
        let shown = popup.caption.bounds().size.height;
        let limit = popup.caption.max_offset().y;
        let painted = window.pixel_snap(px(CAPTION_LINE));
        if !m.shift && popup.turn_page(&key.key, shown, limit, painted, &mut self.tab_navigation) {
            cx.notify();
            return true;
        }
        let count = popup.count();
        let at = (FIRST_ITEM..FIRST_ITEM + count)
            .position(|slot| self.sidebar_control_focused(slot, window));
        let Some(popup) = self.sidebar.popup.as_mut() else {
            return false;
        };
        let frame = popup.port.frame().id;
        if let Some(i) = at {
            let id = popup.port.frame().rows[i].id;
            popup.port.input(frame, Event::Focus(id));
        }
        let next = match menu::key(popup.port.as_mut(), frame, event) {
            Update::Ignored => return false,
            Update::Dismiss => {
                self.dismiss_popup(None, window, cx);
                return true;
            }
            Update::Focus(id) => {
                let Some(i) = popup.port.frame().index(id) else {
                    return true;
                };
                i
            }
            Update::Consumed => return true,
            Update::Requested => {
                if let Some(i) = at {
                    self.choose_item(self.sidebar.epoch, FIRST_ITEM + i, window, cx);
                }
                return true;
            }
        };
        popup.reveal(next);
        let focus = self.button_focus(control_id(FIRST_ITEM + next), cx).clone();
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    fn option_input(&self, window: &Window, cx: &gpui::App) -> Option<HostInput> {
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

    /// The popup still owns focus here. Files checks this same offer again
    /// after the focus callback, before starting the walk.
    fn check_show_release(&self, cx: &gpui::App) -> Result<(), CollapseRefusal> {
        if self.tabs.menu.is_some()
            || self.search_marked(cx)
            || matches!(self.sessions.active(), Some(super::Screen::Example(p))
                if p.source_capture().is_some_and(|input| input.is_marked()))
        {
            return Err(CollapseRefusal::Busy);
        }
        let popup = self.sidebar.popup.as_ref().ok_or(CollapseRefusal::Stale)?;
        popup
            .kind
            .check_offer(|offer| self.show_offer_current(offer))
    }

    fn choose_item(
        &mut self,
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
        }) {
            self.dismiss_popup(None, window, cx);
            return;
        }
        if let Some(trigger) = popup.kind.anchor_slot()
            && self.trigger_area(trigger, window, cx) != Some(popup.anchor)
        {
            self.dismiss_popup(None, window, cx);
            return;
        }
        let input = self.option_input(window, cx);
        let result = self
            .sidebar
            .admit_request(&mut self.sessions, epoch, slot, input)
            .and_then(|choice| {
                if choice.0 == Item::Sort(SortAction::Show) {
                    self.check_show_release(cx)?;
                }
                Ok(choice)
            });
        let Some(popup) = self.sidebar.popup.as_mut() else {
            return;
        };
        let outcome = if result.is_ok() {
            Settlement::Accepted
        } else {
            Settlement::Retired
        };
        if popup.port.settle(outcome) != Update::Dismiss {
            return;
        }
        let accepted = result.as_ref().ok().map(|(item, _)| *item);
        let Some(popup) = self.dismiss_popup(accepted, window, cx) else {
            return;
        };
        let Ok((item, summary)) = result else {
            return;
        };
        match item {
            Item::Sort(SortAction::Show) => {
                let Kind::Sort {
                    show: Some(offer), ..
                } = popup.kind
                else {
                    return;
                };
                self.show_current_file(offer, window, cx);
            }
            Item::Sort(SortAction::Browse) => self.show_places(Origin::Sort, window, cx),
            Item::Sort(SortAction::Option(_)) | Item::Option(_) => {
                if let Some(summary) = summary {
                    let browser = self.sessions.browser();
                    if let Some(row) = browser.focused_row()
                        && browser
                            .row(row)
                            .is_some_and(|entry| Some(entry.target.key().id()) == summary.focused)
                    {
                        self.scroll_tree(row);
                    }
                } else if popup.kind.trigger().is_none()
                    && let Some(view) = &mut self.sidebar.view
                {
                    view.keep_scroll_on_focus = true;
                }
                self.browsed(window, cx);
            }
            Item::Open => self.browse_folders(window, cx),
            Item::Picked | Item::Current => {
                if let Some(place) = popup.kind.place(item) {
                    self.visit_place(&place.target, window, cx);
                }
            }
            Item::Sort(SortAction::Resize(action)) => {
                self.sidebar.apply_size(action);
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
            Item::Sort(SortAction::Name) => {}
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
        let frame = popup.port.frame();
        let parts = &frame.parts;
        let caption = SharedString::from(frame.caption.clone().unwrap_or_default());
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
        let names: Vec<_> = frame
            .rows
            .iter()
            .map(|entry| {
                entry.description.as_ref()?;
                let mut run = window.text_style().to_run(entry.name.len());
                if entry.role == Meaning::Radio(true) {
                    run.font.weight = FontWeight::SEMIBOLD;
                }
                Some(lines::wrap(
                    text,
                    &entry.name,
                    LABEL_SIZE,
                    &run,
                    name_width.into(),
                ))
            })
            .collect();
        let rows: Vec<f32> = names
            .iter()
            .map(|place| match place {
                Some(lines) => place_height(lines.len(), name_line.into(), row),
                None => row,
            })
            .collect();
        let tall = fit_caption(parts, &rows, tall, painted, space.max_height);
        let place = browser::popup(client, popup.anchor, height(parts, &rows, tall));
        let label = popup.kind.label();
        let (scroll, card_scroll) = (popup.caption.clone(), popup.scroll.clone());
        let mut names = names.into_iter();
        let mut slot = FIRST_ITEM;
        let mut content = Vec::new();
        let areas = menu::boxes(frame, place.width, &rows, tall);
        let rows = frame.rows.clone();
        let frame_id = frame.id;
        let parts = parts.clone();
        for ((part, area), gap) in parts.iter().zip(&areas).zip(gaps(&areas)) {
            let indent = px(area.left - MENU_INSET);
            let part = match part {
                Piece::Rule => modal::menu_rule(p)
                    .my_0()
                    .ml(indent)
                    .mr_0()
                    .w(px(area.width))
                    .into_any_element(),
                Piece::Caption => div()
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
                Piece::Item(id) => {
                    let entry = &rows[slot - FIRST_ITEM];
                    let label = names
                        .next()
                        .flatten()
                        .map(|name| lines::stack(name, name_line).flex_none().w(name_width));
                    let focus = self.button_focus(control_id(slot), cx).clone();
                    let row = menu::row(entry, label, menu, &focus, self.tab_navigation, cx)
                        .h(px(area.height));
                    let row = self.popup_action(row, frame_id, id, slot, &focus, cx);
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
                        host.dismiss_popup(None, window, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(card.on_any_mouse_down(|_, _, cx| cx.stop_propagation())),
        )
    }

    fn popup_action(
        &self,
        row: Stateful<Div>,
        frame: FrameId,
        id: Id,
        slot: usize,
        focus: &FocusHandle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let epoch = self.sidebar.epoch;
        let target = modal::Target::Sidebar(epoch, slot);
        let host = cx.weak_entity();
        let row = row.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if window.is_window_active()
                    && host.sidebar_slot_current(epoch, slot)
                    && let Some(popup) = host.sidebar.popup.as_mut()
                    && menu::accessible(popup.port.as_mut(), frame, id) == Update::Requested
                {
                    host.modal_press = None;
                    host.choose_item(epoch, slot, window, cx);
                }
            });
        });
        self.guarded_action(row, target, focus, cx, move |host, window, cx| {
            let Some(popup) = host.sidebar.popup.as_mut() else {
                return;
            };
            if menu::activate(popup.port.as_mut(), frame, id) == Update::Requested {
                host.choose_item(epoch, slot, window, cx);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{NoopTextSystem, TextSystem, WindowTextSystem};
    use pell_design::appearance::{COARSE_MENU_ROW_HEIGHT, MENU_ROW_HEIGHT};
    use pell_interface::layout::{layout, step};
    use pell_views::window::SidebarAction;
    type Part = Piece<Item>;
    const SORT_ITEMS: usize = 5;

    /// A folder's options, below its name.
    const FOLDER: &[Part] = &[Part::Caption, Part::Item(Item::Enter)];

    const LOCATION: &[Part] = &[
        Part::Caption,
        Part::Item(Item::Option(OptionAction::Refresh)),
        Part::Item(Item::Option(OptionAction::CollapseAll)),
    ];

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

    fn projected(nodes: Vec<Intent>) -> Vec<Part> {
        let Some(Bound { bindings, port }) = bind(nodes, pell_host::mount) else {
            return Vec::new();
        };
        let mut items = bindings.into_iter();
        port.frame()
            .parts
            .iter()
            .map(|part| match part {
                Piece::Caption => Part::Caption,
                Piece::Rule => Part::Rule,
                Piece::Item(_) => Part::Item(items.next().expect("bound row")),
            })
            .collect()
    }

    fn items(parts: &[Part]) -> impl Iterator<Item = Item> + '_ {
        parts.iter().filter_map(|p| {
            if let Part::Item(i) = p {
                Some(*i)
            } else {
                None
            }
        })
    }

    impl Kind {
        fn parts(&self) -> Vec<Part> {
            projected(self.declarations())
        }
        fn menu_parts(&self, clipboard: bool) -> Vec<Part> {
            projected(self.menu(clipboard))
        }
        fn items(&self) -> impl Iterator<Item = Item> + use<> {
            self.parts()
                .into_iter()
                .filter_map(|p| if let Part::Item(i) = p { Some(i) } else { None })
        }
    }

    fn face(kind: &Kind, item: Item) -> (String, Option<Icon>) {
        let bound = bind(kind.declarations(), pell_host::mount).expect("menu");
        let index = bound
            .bindings
            .iter()
            .position(|&i| i == item)
            .expect("item");
        let row = &bound.port.frame().rows[index];
        (row.name.clone(), row.icon)
    }
    use std::sync::Arc;

    #[test]
    fn sorting_offers_the_picker_the_other_size_and_the_order() {
        for (mode, action, label, icon) in [
            (
                Mode::Dock,
                SidebarAction::Full,
                "Full sidebar",
                Icon::SidebarFull,
            ),
            (
                Mode::Full,
                SidebarAction::Restore,
                "Restore sidebar",
                Icon::SidebarRestore,
            ),
        ] {
            let size = Item::Sort(SortAction::Resize(action));
            let menu = Kind::Sort {
                mode,
                picked: false,
                show: None,
            };
            // The rule and caption come between the actions and the order.
            assert_eq!(
                menu.parts(),
                [
                    Part::Item(Item::Sort(SortAction::Browse)),
                    Part::Item(size),
                    Part::Rule,
                    Part::Caption,
                    Part::Item(Item::Sort(SortAction::Name)),
                ]
            );
            assert_eq!(menu.items().count(), 3);
            assert_eq!(face(&menu, size), (label.to_owned(), Some(icon)));
        }
    }

    #[test]
    fn five_items_fit_and_every_key_can_reach_both_ends() {
        for mode in [Mode::Dock, Mode::Full] {
            let menu = Kind::Sort {
                mode,
                picked: true,
                show: None,
            };
            let size = Item::Sort(SortAction::Resize(mode.size_action().expect("visible")));
            assert_eq!(
                menu.parts(),
                [
                    Part::Item(Item::Sort(SortAction::Browse)),
                    Part::Item(size),
                    Part::Rule,
                    Part::Item(Item::Sort(SortAction::Option(OptionAction::Refresh))),
                    Part::Item(Item::Sort(SortAction::Option(OptionAction::CollapseAll))),
                    Part::Rule,
                    Part::Caption,
                    Part::Item(Item::Sort(SortAction::Name)),
                ]
            );
            assert_eq!(menu.items().count(), SORT_ITEMS);
            assert_eq!(menu.trigger(), Some(SORT));
            for row in [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT] {
                for scale in [1_f32, 1.75] {
                    let snap = |value: f32| (value * scale).round() / scale;
                    let rows = [snap(row); SORT_ITEMS];
                    let tall = height(&menu.parts(), &rows, snap(CAPTION_LINE));
                    let place = browser::popup((430., 390.), Popup::at_origin().anchor, tall);
                    assert!(tall <= place.max_height);
                    let areas = layout(&menu.parts(), &rows, snap(CAPTION_LINE), place.width);
                    for (at, part) in [0, 1, 3, 4, 7].into_iter().enumerate() {
                        assert_eq!(resting(&menu.parts(), at, 0.).expect("item").0, part);
                        assert!(areas[part].top + areas[part].height <= tall);
                        let next = (at + 1) % SORT_ITEMS;
                        for key in ["down", "tab"] {
                            assert_eq!(step(at, SORT_ITEMS, key, false), Some(next));
                        }
                        assert_eq!(step(next, SORT_ITEMS, "up", false), Some(at));
                        assert_eq!(step(next, SORT_ITEMS, "tab", true), Some(at));
                        assert_eq!(step(at, SORT_ITEMS, "home", false), Some(0));
                        assert_eq!(step(at, SORT_ITEMS, "end", false), Some(4));
                    }
                }
            }
        }
        assert_eq!(
            face(
                &Kind::Sort {
                    mode: Mode::Dock,
                    picked: true,
                    show: None,
                },
                Item::Sort(SortAction::Option(OptionAction::Refresh))
            ),
            ("Refresh".to_owned(), Some(Icon::Retry))
        );
        assert_eq!(
            face(
                &Kind::Sort {
                    mode: Mode::Dock,
                    picked: true,
                    show: None,
                },
                Item::Sort(SortAction::Option(OptionAction::CollapseAll))
            ),
            ("Collapse all".to_owned(), Some(Icon::CollapseAll))
        );
    }

    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.02, "{actual} != {expected}");
    }

    fn check(parts: &[Part], row: f32, width: f32, expected: &[[f32; 4]], total: f32) {
        let areas = layout(parts, &[row; SORT_ITEMS], CAPTION_LINE, width);
        assert_eq!(areas.len(), expected.len());
        for (area, [left, top, width, height]) in areas.into_iter().zip(expected) {
            near(area.left, *left);
            near(area.top, *top);
            near(area.width, *width);
            near(area.height, *height);
        }
        near(height(parts, &[row; SORT_ITEMS], CAPTION_LINE), total);
    }

    #[test]
    fn a_rule_and_the_caption_below_it_share_their_space() {
        let fine = MENU_ROW_HEIGHT;
        let coarse = COARSE_MENU_ROW_HEIGHT;
        assert_eq!((fine, coarse), (28., 36.));
        for mode in [Mode::Dock, Mode::Full] {
            let menu = Kind::Sort {
                mode,
                picked: false,
                show: None,
            };
            let expected = [
                [4., 4., 286., 28.],
                [4., 32., 286., 28.],
                [10., 63., 268.84, 1.],
                [13., 68., 268., 17.04],
                [4., 90.04, 286., 28.],
            ];
            check(&menu.parts(), fine, 294., &expected, 122.04);
            let expected = [
                [4., 4., 286., 36.],
                [4., 40., 286., 36.],
                [10., 79., 268.84, 1.],
                [13., 84., 268., 17.04],
                [4., 106.04, 286., 36.],
            ];
            check(&menu.parts(), coarse, 294., &expected, 146.04);
            // A narrower menu keeps its insets, and the rule its share.
            let expected = [
                [4., 4., 192., 28.],
                [4., 32., 192., 28.],
                [10., 63., 180.48, 1.],
                [13., 68., 174., 17.04],
                [4., 90.04, 192., 28.],
            ];
            check(&menu.parts(), fine, 200., &expected, 122.04);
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
                let tall = height(parts, &[MENU_ROW_HEIGHT; SORT_ITEMS], CAPTION_LINE);
                let place = browser::popup(client, trigger, tall);
                assert_eq!((place.left, place.top), (left, top));
                assert!(tall <= place.max_height);
            }
        }
    }

    #[test]
    fn show_uses_a_dynamic_slot_and_keeps_the_original_offer() -> std::io::Result<()> {
        use pell_views::operations::OpenId;

        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-show-sort-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let document = OpenId::new();
        let path = root.join("Maps/Tide.md");
        let offer = || {
            Some(ShowOffer {
                document,
                path: path.clone(),
            })
        };
        let mut sessions = WindowSessions::empty();
        let mut sidebar = Sidebar::default();
        sidebar.show();
        let empty = Kind::sort(sidebar.mode(), sessions.browser()).with_show(offer());
        assert_eq!(empty.items().count(), 3);
        let browser = sessions.browser_mut();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.clone())));
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
        assert!(browser.can_show(&path));
        let location = Kind::Location {
            place: browser.places().pop().expect("folder"),
            from: LocationOrigin::Button,
            target: browser.path_target(Destination::Current).expect("current"),
        };
        assert_eq!(location.with_show(offer()).parts(), LOCATION);
        let mount = |sidebar: &mut Sidebar, sessions: &mut WindowSessions| {
            let kind = Kind::sort(sidebar.mode(), sessions.browser()).with_show(offer());
            let popup = Popup::new(kind, Popup::at_origin().anchor, Size::default(), true);
            sidebar.mount_popup(popup, sessions);
            sidebar.epoch()
        };
        let old = mount(&mut sidebar, &mut sessions);
        let old_frame = sidebar.popup.as_ref().expect("first").port.frame().id;
        let epoch = mount(&mut sidebar, &mut sessions);
        let popup = sidebar.popup.as_mut().expect("replacement");
        let frame = popup.port.frame();
        let at = frame.index("files.show").expect("offered");
        let slot = FIRST_ITEM + at;
        assert_eq!(frame.index("files.refresh"), Some(at + 1));
        assert_eq!(frame.index("files.collapse_all"), Some(at + 2));
        assert_eq!(frame.rows[at].name, text::SHOW_IN_FILES);
        assert_eq!(frame.rows[at].icon, Some(Icon::ShowInFiles));
        assert!(frame.rows[at].description.is_none());
        let cells =
            pell_trace_renderer::Screen::paint(frame, 224, 240, &vec![28.; frame.rows.len()], 17.)
                .expect("frame");
        assert_eq!(cells.nodes.len(), 6);
        assert_eq!(cells.nodes[at].name, text::SHOW_IN_FILES);
        assert_eq!(
            menu::activate(popup.port.as_mut(), old_frame, "files.show"),
            Update::Ignored
        );
        assert_eq!(
            cells.key(popup.port.as_mut(), "end", false),
            Update::Focus("files.order.name")
        );
        assert_eq!(cells.accessible(popup.port.as_mut(), at), Update::Requested);
        let idle = Some(HostInput::Idle);
        assert_eq!(
            sidebar.admit_request(&mut sessions, old, slot, idle),
            Err(CollapseRefusal::Stale)
        );
        assert_eq!(
            sidebar.admit_request(&mut sessions, epoch, slot, idle),
            Ok((Item::Sort(SortAction::Show), None))
        );
        assert_eq!(
            sidebar.admit_request(&mut sessions, epoch, slot, idle),
            Err(CollapseRefusal::Stale)
        );
        let popup = sidebar.popup.as_mut().expect("pending");
        assert!(popup.resize.is_none() && popup.options.is_none());
        assert_eq!(
            popup.kind.check_offer(|o| o.matches(OpenId::new(), &path)),
            Err(CollapseRefusal::Stale)
        );
        assert_eq!(
            popup
                .kind
                .check_offer(|o| o.matches(document, &root.join("Bay/Tide.md"))),
            Err(CollapseRefusal::Stale)
        );
        assert_eq!(
            popup.kind.check_offer(|o| o.matches(document, &path)),
            Ok(())
        );
        assert_eq!(popup.port.settle(Settlement::Accepted), Update::Dismiss);
        let popup = sidebar.popup.take().expect("dismissed");
        assert_eq!(popup.kind.trigger(), Some(SORT));
        let Kind::Sort {
            show: Some(captured),
            ..
        } = popup.kind
        else {
            panic!("missing offer")
        };
        assert!(captured.matches(document, &path));
        assert!(!captured.matches(OpenId::new(), &path));
        for (offset, input, refusal) in [
            (1, idle, CollapseRefusal::Stale),
            (0, None, CollapseRefusal::Busy),
            (0, Some(HostInput::Held), CollapseRefusal::Busy),
        ] {
            let epoch = mount(&mut sidebar, &mut sessions);
            let popup = sidebar.popup.as_mut().expect("mounted");
            let frame = popup.port.frame().id;
            assert_eq!(
                menu::activate(popup.port.as_mut(), frame, "files.show"),
                Update::Requested
            );
            assert_eq!(
                sidebar.admit_request(&mut sessions, epoch, slot + offset, input),
                Err(refusal)
            );
            let popup = sidebar.popup.as_mut().expect("retire");
            assert_eq!(popup.port.settle(Settlement::Retired), Update::Dismiss);
        }
        assert!(sessions.browser_mut().next_work().is_none());

        // Both existing commands must still invoke their own binding after
        // the additional row shifts the slots.
        for (id, offset, action) in [
            ("files.collapse_all", 2, OptionAction::CollapseAll),
            ("files.refresh", 1, OptionAction::Refresh),
        ] {
            let epoch = mount(&mut sidebar, &mut sessions);
            let popup = sidebar.popup.as_mut().expect("mounted");
            let frame = popup.port.frame().id;
            assert_eq!(
                menu::activate(popup.port.as_mut(), frame, id),
                Update::Requested
            );
            let (item, summary) = sidebar
                .admit_request(&mut sessions, epoch, slot + offset, idle)
                .expect("shifted option");
            assert_eq!(item, Item::Sort(SortAction::Option(action)));
            assert_eq!(summary.is_some(), action == OptionAction::CollapseAll);
            assert_eq!(resumes_show(Some(item)), action == OptionAction::Refresh);
            let popup = sidebar.popup.as_mut().expect("pending");
            assert_eq!(popup.port.settle(Settlement::Accepted), Update::Dismiss);
        }
        let read = sessions.browser_mut().next_work().expect("refresh");
        sessions.browser_mut().deliver(read.run());
        drop(sessions);
        std::fs::remove_dir(root)
    }

    #[test]
    fn only_accepted_refresh_resumes_a_suspended_show() {
        assert!(resumes_show(Some(Item::Option(OptionAction::Refresh))));
        assert!(resumes_show(Some(Item::Sort(SortAction::Option(
            OptionAction::Refresh
        )))));
        assert!(!resumes_show(None));
        for item in [
            Item::Option(OptionAction::CollapseAll),
            Item::Sort(SortAction::Option(OptionAction::CollapseAll)),
            Item::Sort(SortAction::Show),
            Item::Sort(SortAction::Browse),
            Item::Sort(SortAction::Resize(SidebarAction::Full)),
            Item::Sort(SortAction::Name),
        ] {
            assert!(!resumes_show(Some(item)));
        }
    }

    #[test]
    fn sort_size_uses_the_mounted_request_and_restores_to_live_fit() {
        let mut sessions = WindowSessions::empty();
        for fits in [false, true] {
            let mut sidebar = Sidebar {
                width: 300.,
                ..Sidebar::default()
            };
            sidebar.settle(fits, false);
            sidebar.show();
            for action in [SidebarAction::Full, SidebarAction::Restore] {
                let kind = Kind::sort(sidebar.mode(), sessions.browser());
                let popup = Popup::new(kind, Popup::at_origin().anchor, Size::default(), true);
                sidebar.mount_popup(popup, &mut sessions);
                let epoch = sidebar.epoch();
                if action == SidebarAction::Restore {
                    assert!(!sidebar.settle(!fits, false));
                    assert_eq!(sidebar.epoch(), epoch);
                }
                let popup = sidebar.popup.as_mut().expect("mounted");
                assert!(popup.options.is_none());
                let frame = popup.port.frame();
                let id = action.command().definition().id;
                let slot = FIRST_ITEM + frame.index(id).expect("size action");
                let name = frame.index("files.order.name").expect("order");
                assert_eq!(frame.rows[name].role, Meaning::Radio(true));
                let frame = frame.id;
                let update = match action {
                    SidebarAction::Full => menu::activate(popup.port.as_mut(), frame, id),
                    SidebarAction::Restore => menu::accessible(popup.port.as_mut(), frame, id),
                };
                assert_eq!(update, Update::Requested);
                let idle = Some(HostInput::Idle);
                let before = sidebar.mode();
                let (Item::Sort(SortAction::Resize(accepted)), None) = sidebar
                    .admit_request(&mut sessions, epoch, slot, idle)
                    .expect("admitted")
                else {
                    panic!("expected resize")
                };
                assert_eq!((accepted, sidebar.mode()), (action, before));
                assert_eq!(
                    sidebar.admit_request(&mut sessions, epoch, slot, idle),
                    Err(CollapseRefusal::Stale)
                );
                let popup = sidebar.popup.as_mut().expect("mounted");
                assert_eq!(popup.port.settle(Settlement::Accepted), Update::Dismiss);
                let popup = sidebar.popup.take().expect("dismissed menu");
                assert_eq!(popup.kind.trigger(), Some(SORT));
                sidebar.apply_size(accepted);
                let expected = match action {
                    SidebarAction::Full => Mode::Full,
                    SidebarAction::Restore if fits => Mode::Sheet,
                    SidebarAction::Restore => Mode::Dock,
                };
                assert_eq!((sidebar.mode(), sidebar.width), (expected, 300.));
                assert_ne!(sidebar.epoch(), epoch);
            }
        }
        assert!(sessions.browser().state().is_none());
        assert!(sessions.browser_mut().next_work().is_none());
    }

    #[test]
    fn sort_size_rejects_replaced_wrong_slot_and_held_presses() {
        let mut sessions = WindowSessions::empty();
        let mut sidebar = Sidebar::default();
        sidebar.show();
        let mount = |sidebar: &mut Sidebar, sessions: &mut WindowSessions| {
            let kind = Kind::sort(sidebar.mode(), sessions.browser());
            let popup = Popup::new(kind, Popup::at_origin().anchor, Size::default(), true);
            sidebar.mount_popup(popup, sessions);
            sidebar.epoch()
        };
        let old = mount(&mut sidebar, &mut sessions);
        for wrong_slot in [true, false] {
            let epoch = mount(&mut sidebar, &mut sessions);
            let popup = sidebar.popup.as_mut().expect("mounted");
            let frame = popup.port.frame();
            let size = FIRST_ITEM + frame.index("files.full").expect("full");
            let name = FIRST_ITEM + frame.index("files.order.name").expect("name");
            let frame = frame.id;
            assert_eq!(
                menu::activate(popup.port.as_mut(), frame, "files.full"),
                Update::Requested
            );
            let idle = Some(HostInput::Idle);
            assert_eq!(
                sidebar.admit_request(&mut sessions, old, size, idle),
                Err(CollapseRefusal::Stale)
            );
            let (slot, input, refusal) = if wrong_slot {
                (name, idle, CollapseRefusal::Stale)
            } else {
                (size, Some(HostInput::Held), CollapseRefusal::Busy)
            };
            assert_eq!(
                sidebar.admit_request(&mut sessions, epoch, slot, input),
                Err(refusal)
            );
            let popup = sidebar.popup.as_mut().expect("still mounted");
            assert_eq!(popup.port.settle(Settlement::Retired), Update::Dismiss);
            assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Sheet, epoch));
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
        sidebar.settle(true, false);
        sidebar.show();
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
                    Kind::sort(sidebar.mode(), browser)
                };
                let popup = Popup::new(kind, Popup::at_origin().anchor, Size::default(), true);
                let slot = FIRST_ITEM
                    + popup
                        .bindings
                        .iter()
                        .copied()
                        .position(|i| i.option() == Some(OptionAction::CollapseAll))
                        .expect("option");
                sidebar.mount_popup(popup, sessions);
                (sidebar.epoch(), slot)
            };
            let (old, slot) = mount(&mut sidebar, &mut sessions);
            let (epoch, current) = mount(&mut sidebar, &mut sessions);
            assert_eq!(slot, current);
            for (mount, wrong) in [(old, slot), (epoch, FIRST_ITEM)] {
                assert_eq!(
                    sidebar.folder_option(
                        &mut sessions,
                        mount,
                        wrong,
                        OptionAction::CollapseAll,
                        idle
                    ),
                    Err(CollapseRefusal::Stale)
                );
            }
            let popup = sidebar.popup.as_mut().expect("menu");
            let frame = popup.port.frame().id;
            let id = popup.port.frame().rows[slot - FIRST_ITEM].id;
            let update = if location {
                menu::accessible(popup.port.as_mut(), frame, id)
            } else {
                menu::activate(popup.port.as_mut(), frame, id)
            };
            assert_eq!(update, Update::Requested);
            let (item, summary) = sidebar
                .admit_request(&mut sessions, epoch, slot, idle)
                .expect("host request");
            assert_eq!(item.option(), Some(OptionAction::CollapseAll));
            assert_eq!(summary, Some(expected));
            assert_eq!(sessions.browser().count(), 1);
            assert_eq!(
                sidebar.folder_option(&mut sessions, epoch, slot, OptionAction::CollapseAll, idle),
                Err(CollapseRefusal::Denied)
            );

            let (epoch, _) = mount(&mut sidebar, &mut sessions);
            let popup = sidebar.popup.as_mut().expect("menu");
            let frame = popup.port.frame();
            let slot = FIRST_ITEM + frame.index("files.refresh").expect("refresh");
            let screen = pell_trace_renderer::Screen::paint(
                frame,
                224,
                240,
                &vec![28.; frame.rows.len()],
                17.,
            )
            .expect("frame");
            let area = screen.nodes[slot - FIRST_ITEM].bounds;
            assert_eq!(
                screen.click(popup.port.as_mut(), area.left as usize, area.top as usize),
                Update::Requested
            );
            let (item, summary) = sidebar
                .admit_request(&mut sessions, epoch, slot, idle)
                .expect("refresh request");
            assert_eq!(item.option(), Some(OptionAction::Refresh));
            assert_eq!(summary, None);
            let read = sessions.browser_mut().next_work().expect("fresh listing");
            sessions.browser_mut().deliver(read.run());
            finish(sessions.browser_mut());
        }
        std::fs::remove_dir_all(root).expect("remove tree");
    }

    #[test]
    fn whitespace_only_names_keep_row_location_and_browse_targets() {
        use pell_views::presentation::CloseRequest;
        use std::ffi::OsStr;

        // Use portable paths and supply the native display names separately.
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-space-menu-{}", std::process::id()));
        std::fs::create_dir(&root).expect("new test folder");
        std::fs::create_dir(root.join("child")).expect("new child folder");
        let mut browser = Browser::default();
        let choice = browser.begin_choice();
        assert!(browser.finish_choice(choice, Some(root.clone())));
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
        let entry = browser.row(0).expect("folder").target;
        let child = browser
            .path_target(Destination::Entry(entry))
            .expect("child");
        let current = browser.path_target(Destination::Current).expect("current");
        let mut place = browser.places().pop().expect("place");
        let anchor = Popup::at_origin().anchor;
        let mount = |kind| Popup::new(kind, anchor, Size::default(), true);
        for (raw, visible) in [(" ", r"\!\u{20}"), ("  ", r"\!\u{20}\u{20}")] {
            place.location.label = CloseRequest::native_label(OsStr::new(raw));
            let literal = CloseRequest::native_label(OsStr::new(visible));
            assert_ne!(menu_name(&literal), visible);
            let row = mount(Kind::Row {
                target: child,
                kind: EntryKind::Folder,
                name: place.location.label.clone(),
            });
            let location = mount(Kind::Location {
                place: place.clone(),
                from: LocationOrigin::Button,
                target: current,
            });
            for (popup, target) in [(row, child), (location, current)] {
                assert_eq!(popup.port.frame().caption.as_deref(), Some(visible));
                assert_eq!(popup.kind.path_target(), Some((target, EntryKind::Folder)));
            }
            let browse = mount(Kind::Browse {
                from: Origin::Sort,
                places: vec![place.clone()],
            });
            let picked = &browse.port.frame().rows[0];
            assert_eq!(picked.name, visible);
            assert_eq!(picked.description.as_ref(), Some(&place.location.full_path));
            assert_eq!(browse.kind.place(Item::Picked), Some(&place));
        }
        std::fs::remove_dir(root.join("child")).expect("remove empty child");
        std::fs::remove_dir(root).expect("remove empty test folder");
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
                Some(Item::Sort(SortAction::Resize(
                    mode.size_action().expect("visible")
                )))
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
        assert_eq!(
            face(&picked, Item::Open),
            ("Open folder…".to_owned(), Some(Icon::FolderBrowse))
        );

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
                    Part::Item(Item::Option(OptionAction::Refresh)),
                    Part::Item(Item::Option(OptionAction::CollapseAll))
                ]
            );
            let bound = bind(kind.declarations(), pell_host::mount).expect("location");
            assert_eq!(bound.port.frame().caption.as_deref(), Some("same"));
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
        assert_eq!(face(&nested, Item::Picked).1, Some(outer.icon()));
        assert_eq!(face(&nested, Item::Current).1, Some(current.icon()));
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
        let mut expected = vec![
            Item::Option(OptionAction::Refresh),
            Item::Option(OptionAction::CollapseAll),
            copy,
        ];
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
        for mode in [Mode::Dock, Mode::Full] {
            let parts = Kind::Sort {
                mode,
                picked: false,
                show: None,
            }
            .parts();
            let areas = layout(&parts, &[MENU_ROW_HEIGHT; SORT_ITEMS], CAPTION_LINE, 294.);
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
        for (client, mode, trigger, left) in [
            ((740., 510.), Mode::Dock, 236., 236.),
            // In the full sidebar it ends with the button.
            ((740., 510.), Mode::Full, 688., 422.),
            ((1080., 720.), Mode::Full, 1028., 762.),
            ((430., 390.), Mode::Full, 378., 112.),
            // Past the middle of the smallest window, the left margin comes
            // before the button's edge. Before the middle, the right one does.
            ((430., 390.), Mode::Dock, 236., 8.),
            ((430., 390.), Mode::Dock, 204., 128.),
        ] {
            let tall = height(
                &Kind::Sort {
                    mode,
                    picked: false,
                    show: None,
                }
                .parts(),
                &[MENU_ROW_HEIGHT; SORT_ITEMS],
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
            &Kind::Sort {
                mode: Mode::Dock,
                picked: false,
                show: None,
            }
            .parts(),
        ] {
            for row in [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT] {
                let tall = height(parts, &[row; SORT_ITEMS], CAPTION_LINE);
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
