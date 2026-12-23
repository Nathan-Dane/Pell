//! Files state and the temporary menus for synthetic workspace documents.

use super::{
    Action, Destination, DocumentId, Key, PanelMode, Scene, Workspace, docs, library, sidebar::Spot,
};
use crate::{
    ButtonKind, Host, controls,
    field::TextField,
    icon::{Icon, LEAD, text_lead, text_slot},
    modal, surfaces,
};
use docs::Space;
use gpui::{
    Context, Div, Entity, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Role, ScrollHandle, SharedString, Stateful, Window, canvas, div, point, prelude::*, px,
};
use library::{
    Command, Effect, OpenRequest, OpenResult, Target, en,
    git::{self, Repository},
    tree::{Move, Node, Tree, en as tree_text},
};
use pell_design::placement::browser::Area;
use pell_views::{
    presentation::{field::Field, files::labels as file},
    tool::Tool,
};
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

/// The menus that open from the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeaderMenu {
    Start,
    Spaces,
    More,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum HeaderItem {
    New,
    Open,
    File,
    Overview,
    Spaces,
    Space(Space),
}

impl HeaderItem {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        [
            Self::New,
            Self::Open,
            Self::File,
            Self::Overview,
            Self::Spaces,
        ]
        .into_iter()
        .chain(Space::ALL.into_iter().map(Self::Space))
    }

    fn tool(self) -> Tool {
        match self {
            Self::New => Tool::New,
            Self::Open => Tool::Open,
            Self::File => Tool::FileOptions,
            Self::Overview => Tool::Outline,
            Self::Spaces | Self::Space(_) => Tool::SwitchSpace,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Space(space) => space.label(),
            item => item.tool().label(),
        }
    }
}

#[derive(Clone)]
pub(super) enum FilesCommand {
    OpenMenu(HeaderMenu),
    Item(HeaderItem),
    FileMenu,
    NewNote,
    /// Choose among the sample files. No real file is read.
    OpenFile,
    /// Open the row's file, or open or close its folder.
    Press(Node),
    FocusRow(Node),
    Step(Move),
    EnterTree,
    ClearFilter,
    /// Offer to repair a missing reference.
    Missing(Node, Spot),
    Reconnect,
    Choose(DocumentId),
    GitPanel,
    Git(git::Intent),
    Context(Target, Point<Pixels>, Option<Pixels>),
    /// Focus a row in the tree and open its menu.
    RowContext(Node, Target, Spot),
    Run(Target, Command),
    Dismiss,
    Close,
    Scenario(bool),
    Retry,
}

enum Work {
    Open(OpenRequest),
    Listing(Arc<()>, bool),
}

#[derive(Default)]
enum ListingState {
    #[default]
    Ready,
    Pending(Arc<()>),
    Failed,
}

enum PopupKind {
    Row(library::Menu),
    File(library::Menu),
    Missing(Node),
    /// Choose the file a missing reference should point at.
    Choose(Node),
    /// Choose a file to open in this space.
    Open,
    /// The headings of the document on screen.
    Overview,
    Header(HeaderMenu),
}

/// Where this frame's menus can line up.
pub(super) struct Anchors<'a> {
    pub(super) strip: Point<Pixels>,
    /// The space button inside a compact sheet.
    pub(super) space: Option<Area>,
    pub(super) header: &'a super::strip::Strip,
}

pub(super) struct Popup {
    origin: Key,
    invoker_top: Option<Pixels>,
    anchor: Point<Pixels>,
    kind: PopupKind,
}

impl Popup {
    /// Header menus follow their button as the window changes.
    fn anchor(&self, anchors: &Anchors<'_>) -> (Point<Pixels>, Option<Pixels>) {
        let below = px(pell_design::placement::TOP + pell_design::placement::GROUP + 6.);
        if self.origin == Key::Space
            && let Some(area) = anchors.space
        {
            return (point(px(area.left), px(area.bottom() + 4.)), None);
        }
        anchors.header.menu_left(self.origin).map_or_else(
            || self.placement_anchor(anchors.strip),
            |left| (point(px(left), below), None),
        )
    }

    fn placement_anchor(&self, strip: Point<Pixels>) -> (Point<Pixels>, Option<Pixels>) {
        if self.origin == Key::Files && matches!(self.kind, PopupKind::File(_)) {
            (strip + point(px(0.), px(6.)), None)
        } else {
            let mut below = self.anchor;
            if self.invoker_top.is_some() {
                below.y = match self.origin {
                    Key::Tab(_) => (below.y + px(8.)).max(strip.y),
                    Key::Tree => below.y + px(6.),
                    _ => below.y,
                };
            }
            (below, self.invoker_top)
        }
    }
}

#[derive(Default)]
pub(super) struct FilesState {
    pub(super) library: library::Library,
    pub(super) tree: Tree,
    pub(super) repository: Repository,
    pub(super) git_open: bool,
    /// Whether the open repository covers the search and tree in this window.
    pub(super) git_full: bool,
    /// The last result to announce, until the next command.
    pub(super) notice: Option<String>,
    pub(super) popup: Option<Popup>,
    pub(super) field: Option<Entity<TextField>>,
    pub(super) message: Option<Entity<TextField>>,
    listing: ListingState,
    work: Option<Work>,
    deferred: Vec<OpenRequest>,
    scroll: ScrollHandle,
    reset_field: bool,
    reset_message: bool,
}

impl FilesState {
    pub(super) fn reset_library(&mut self) {
        self.library = library::Library::default();
        self.tree = Tree::default();
        self.repository = Repository::default();
        self.git_open = false;
        self.notice = None;
        self.popup = None;
        self.listing = ListingState::Ready;
        self.work = None;
        self.deferred.clear();
        self.reset_field = true;
        self.reset_message = true;
    }

    /// The height an open repository asks for.
    pub(super) fn git_height(&self) -> Option<f32> {
        (self.git_open && self.tree.in_repository())
            .then(|| super::sidebar::git_height(self.repository.changes().len()))
    }

    pub(super) fn status(&self) -> Option<(&'static str, bool)> {
        match self.listing {
            ListingState::Ready => None,
            ListingState::Pending(_) => Some((en::FILES_LOADING, false)),
            ListingState::Failed => Some((en::FILES_FAILED, true)),
        }
    }

    fn load_listing(&mut self, fail: bool) {
        let token = Arc::new(());
        self.listing = ListingState::Pending(token.clone());
        self.work = Some(Work::Listing(token, fail));
    }

    fn complete_listing(&mut self, token: &Arc<()>, fail: bool) -> bool {
        if !matches!(&self.listing, ListingState::Pending(current) if Arc::ptr_eq(current, token)) {
            return false;
        }
        self.listing = if fail {
            ListingState::Failed
        } else {
            ListingState::Ready
        };
        true
    }
}

impl Workspace {
    pub(super) fn invalidate_file_targets(&mut self) {
        self.file_state
            .library
            .invalidate_targets(&self.documents.view());
    }

    /// Whether the sidebar shows this control now. Other keys are not its own.
    pub(super) fn file_key_visible(&self, key: Key) -> bool {
        let state = &self.file_state;
        let git = state.tree.in_repository();
        match key {
            Key::FilesFilter => !state.git_full,
            Key::Full => !state.git_full,
            Key::FilesClear => !state.git_full && !state.tree.filter().is_empty(),
            Key::FilesRetry => !state.git_full && matches!(state.listing, ListingState::Failed),
            Key::Tree => !state.git_full && !state.tree.rows().is_empty(),
            Key::TreeRow(node) => {
                !state.git_full && state.tree.rows().iter().any(|row| row.node == node)
            }
            Key::GitPanel => git,
            Key::GitMessage => git && state.git_open && !state.repository.changes().is_empty(),
            Key::Git(action) => git && state.git_open && state.repository.intent(action).is_some(),
            _ => true,
        }
    }

    /// Files follows the active space. What the last one was opening stays shut.
    pub(super) fn browse_space(&mut self, space: Space) {
        let state = &mut self.file_state;
        if state.tree.browse(space) {
            state.library.change_space();
            state.deferred.clear();
            self.files.scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    /// Keep the focused row on screen as focus moves through the tree.
    pub(super) fn reveal_tree_row(&self) {
        let tree = &self.file_state.tree;
        let focused = tree.focused();
        if let Some(index) = tree.rows().iter().position(|row| Some(row.node) == focused) {
            self.files.scroll.scroll_to_item(index);
        }
    }

    /// Where focus goes when the control that holds it leaves the dock, such as
    /// when an open repository takes the whole sidebar.
    pub(super) fn hidden_dock_focus(&self, focused: Key) -> Option<Key> {
        (self.files.mode == PanelMode::Dock
            && super::sidebar_key(focused)
            && !self.file_key_visible(focused))
        .then(|| self.files_focus())
    }

    /// Where focus enters the sidebar, and where it goes when a control leaves.
    pub(super) fn files_focus(&self) -> Key {
        if self.file_state.git_full {
            Key::GitPanel
        } else {
            Key::FilesFilter
        }
    }

    pub(super) fn files_sheet_keys(&self) -> Vec<Key> {
        [
            Key::Space,
            Key::FilesFilter,
            Key::FilesClear,
            Key::Full,
            Key::FilesRetry,
            Key::Tree,
            Key::GitPanel,
        ]
        .into_iter()
        .chain(super::sidebar::git_keys(
            self.file_state.repository.changes(),
        ))
        .filter(|&key| self.file_key_visible(key) && (key != Key::Space || !self.header.space))
        .chain(self.retry_key())
        .collect()
    }

    pub(super) fn file_popup_keys(&self) -> Vec<Key> {
        let Some(popup) = &self.file_state.popup else {
            return Vec::new();
        };
        match &popup.kind {
            PopupKind::Row(menu) => menu
                .items
                .iter()
                .filter_map(|item| match item {
                    library::MenuItem::Action { command, .. } => Some(Key::Context(*command)),
                    library::MenuItem::Rule => None,
                })
                .collect(),
            PopupKind::File(_) => vec![Key::FileClose],
            PopupKind::Missing(_) => vec![Key::Reconnect],
            PopupKind::Header(menu) => self.header_items(*menu).map(Key::Item).collect(),
            PopupKind::Overview => {
                let headings = self.search.view().outline().count();
                (0..headings)
                    .map(Key::Heading)
                    .chain([Key::ChoiceCancel])
                    .collect()
            }
            PopupKind::Choose(_) | PopupKind::Open => self
                .file_state
                .library
                .catalog()
                .iter()
                .map(|row| Key::Choice(row.id))
                .chain([Key::ChoiceCancel])
                .collect(),
        }
    }

    /// More repeats every header command, so none depends on the window's width.
    fn header_items(&self, menu: HeaderMenu) -> impl Iterator<Item = HeaderItem> {
        let file = self.documents.view().active().is_some();
        HeaderItem::all().filter(move |item| match menu {
            HeaderMenu::Start => matches!(item, HeaderItem::New | HeaderItem::Open),
            HeaderMenu::Spaces => matches!(item, HeaderItem::Space(_)),
            HeaderMenu::More => match item {
                HeaderItem::Space(_) => false,
                HeaderItem::File | HeaderItem::Overview => file,
                _ => true,
            },
        })
    }

    fn open_popup(&mut self, origin: Key, kind: PopupKind) {
        self.file_state.library.retain_focus();
        self.file_state.popup = Some(Popup {
            origin,
            invoker_top: None,
            anchor: point(px(0.), px(0.)),
            kind,
        });
        self.file_state.scroll.set_offset(point(px(0.), px(0.)));
        let first = self.file_popup_keys().first().copied();
        self.pending = first.map(Destination::Control);
    }

    fn new_note(&mut self, origin: Key) -> bool {
        let Some(focus) = self.documents.new_note() else {
            return false;
        };
        // A file still opening keeps its tab but not its claim on focus.
        self.file_state.library.retain_focus();
        self.invalidate_file_targets();
        self.files_full = false;
        self.pending = Some(Destination::Document(focus, origin));
        true
    }

    fn open_file_menu(&mut self, origin: Key) -> bool {
        let view = self.documents.view();
        let menu = view
            .active()
            .and_then(|id| self.file_state.library.menu(&view, id));
        let Some(menu) = menu else {
            return false;
        };
        self.open_popup(origin, PopupKind::File(menu));
        true
    }

    pub(super) fn change_files(&mut self, action: FilesCommand, origin: Key) -> bool {
        self.file_state.notice = None;
        match action {
            FilesCommand::OpenMenu(menu) => self.open_popup(origin, PopupKind::Header(menu)),
            FilesCommand::NewNote => return self.new_note(origin),
            FilesCommand::OpenFile => self.open_popup(origin, PopupKind::Open),
            FilesCommand::FileMenu => return self.open_file_menu(origin),
            FilesCommand::Item(item) => {
                let Some(popup) = self.file_state.popup.take() else {
                    return false;
                };
                let origin = popup.origin;
                match item {
                    HeaderItem::New => return self.new_note(origin),
                    HeaderItem::Open => self.open_popup(origin, PopupKind::Open),
                    HeaderItem::File => return self.open_file_menu(origin),
                    HeaderItem::Overview => self.open_popup(origin, PopupKind::Overview),
                    HeaderItem::Spaces => {
                        self.open_popup(origin, PopupKind::Header(HeaderMenu::Spaces));
                    }
                    HeaderItem::Space(space) => {
                        // Choosing the current space only closes the menu.
                        if let Some(switch) = self.documents.view().switch_space(space)
                            && !self.change(Action::Decide(switch), origin)
                        {
                            return false;
                        }
                        self.pending = Some(Destination::Control(origin));
                    }
                }
            }
            FilesCommand::Press(node) => {
                if !self.file_state.tree.focus(node) {
                    return false;
                }
                self.pending = Some(Destination::Control(Key::Tree));
                let item = self.file_state.tree.item(node);
                if let Some(id) = item.and_then(library::tree::Item::document) {
                    let view = self.documents.view();
                    let Some(file) = self.file_state.library.file(&view, id) else {
                        return false;
                    };
                    // A second press while the file loads only claims its focus.
                    self.change_files(FilesCommand::Run(file.target, Command::Open), Key::Tree);
                } else {
                    self.file_state.tree.toggle(node);
                }
            }
            FilesCommand::FocusRow(node) => {
                if !self.file_state.tree.focus(node) {
                    return false;
                }
                self.pending = Some(Destination::Control(Key::Tree));
            }
            FilesCommand::Step(step) => {
                if self.file_state.tree.step(step).is_none() {
                    return false;
                }
                self.pending = Some(Destination::Control(Key::Tree));
            }
            FilesCommand::EnterTree => {
                let tree = &mut self.file_state.tree;
                if tree.focused().is_none() && tree.step(Move::First).is_none() {
                    return false;
                }
                self.pending = Some(Destination::Control(Key::Tree));
            }
            FilesCommand::ClearFilter => {
                self.file_state.tree.set_filter("");
                self.pending = Some(Destination::Control(Key::FilesFilter));
            }
            FilesCommand::Missing(node, spot) => {
                let tree = &mut self.file_state.tree;
                if tree.item(node) != Some(library::tree::Item::Missing) || !tree.focus(node) {
                    return false;
                }
                let Some(anchor) = self.row_anchor(node, spot) else {
                    return false;
                };
                self.show_anchor(&anchor);
                self.file_state.library.retain_focus();
                self.file_state.popup = Some(Popup {
                    origin: Key::Tree,
                    invoker_top: Some(anchor.top),
                    anchor: anchor.below,
                    kind: PopupKind::Missing(node),
                });
                self.pending = Some(Destination::Control(Key::Reconnect));
            }
            FilesCommand::Reconnect => {
                let Some(popup) = &mut self.file_state.popup else {
                    return false;
                };
                let PopupKind::Missing(node) = popup.kind else {
                    return false;
                };
                popup.kind = PopupKind::Choose(node);
                self.file_state.scroll.set_offset(point(px(0.), px(0.)));
                self.pending = self
                    .file_popup_keys()
                    .first()
                    .map(|&key| Destination::Control(key));
            }
            FilesCommand::Choose(id)
                if matches!(
                    self.file_state.popup,
                    Some(Popup {
                        kind: PopupKind::Open,
                        ..
                    })
                ) =>
            {
                let view = self.documents.view();
                let Some(file) = self.file_state.library.file(&view, id) else {
                    return false;
                };
                return self.change_files(FilesCommand::Run(file.target, Command::Open), origin);
            }
            FilesCommand::Choose(id) => {
                let Some(Popup {
                    kind: PopupKind::Choose(node),
                    ..
                }) = self.file_state.popup
                else {
                    return false;
                };
                if !self.file_state.tree.reconnect(node, id) {
                    return false;
                }
                self.file_state.popup = None;
                self.file_state.notice = Some(tree_text::RECONNECTED.to_owned());
                self.pending = Some(Destination::Control(Key::Tree));
            }
            FilesCommand::GitPanel => {
                self.file_state.git_open = !self.file_state.git_open;
                self.pending = Some(Destination::Control(Key::GitPanel));
            }
            FilesCommand::Git(intent) => {
                if !self.file_state.repository.activate(&intent) {
                    return false;
                }
                if origin == Key::Git(git::Action::Commit) {
                    // A late edit must not bring the committed message back.
                    self.file_state.reset_message = true;
                    self.file_state.notice = self.file_state.repository.notice();
                }
                self.pending = Some(Destination::Control(if self.file_key_visible(origin) {
                    origin
                } else {
                    Key::GitPanel
                }));
            }
            FilesCommand::RowContext(node, target, spot) => {
                // The menu returns to the row it belongs to, wherever focus was.
                let item = self.file_state.tree.item(node);
                if item.and_then(library::tree::Item::document) != Some(target.id())
                    || !self.file_state.tree.focus(node)
                {
                    return false;
                }
                let Some(anchor) = self.row_anchor(node, spot) else {
                    return false;
                };
                let open = FilesCommand::Context(target, anchor.below, Some(anchor.top));
                if !self.change_files(open, origin) {
                    return false;
                }
                self.show_anchor(&anchor);
            }
            FilesCommand::Context(target, anchor, invoker_top) => {
                if !matches!(origin, Key::Tab(_) | Key::Tree)
                    || self.overflow
                    || !self.file_key_visible(origin)
                {
                    return false;
                }
                let view = self.documents.view();
                let Some(row) = self.file_state.library.current_row(&view, &target) else {
                    return false;
                };
                let id = row.id;
                if matches!(origin, Key::Tab(tab) if tab != id) {
                    return false;
                }
                let Some(menu) = self.file_state.library.menu(&view, id) else {
                    return false;
                };
                self.file_state.library.retain_focus();
                self.file_state.popup = Some(Popup {
                    origin,
                    invoker_top,
                    anchor,
                    kind: PopupKind::Row(menu),
                });
                self.file_state.scroll.set_offset(point(px(0.), px(0.)));
                self.pending = Some(Destination::Control(Key::Context(Command::Open)));
            }
            FilesCommand::Dismiss => {
                let Some(popup) = self.file_state.popup.take() else {
                    return false;
                };
                self.pending = Some(if popup.origin == Key::Files {
                    Destination::AfterFiles
                } else {
                    Destination::Control(popup.origin)
                });
            }
            FilesCommand::Close => {
                let Some(Popup {
                    kind: PopupKind::File(menu),
                    ..
                }) = &self.file_state.popup
                else {
                    return false;
                };
                return self.change_files(
                    FilesCommand::Run(menu.target.clone(), Command::Close),
                    origin,
                );
            }
            FilesCommand::Run(target, command) => {
                let popup = self.file_state.popup.take();
                let invoker = popup.as_ref().map_or(origin, |popup| popup.origin);
                let effect =
                    self.file_state
                        .library
                        .apply(&self.documents.view(), &target, command);
                if effect.is_none() && popup.is_none() {
                    return false;
                }
                self.pending = Some(Destination::Control(invoker));
                match effect {
                    Some(Effect::Load(request)) => self.file_state.work = Some(Work::Open(request)),
                    Some(Effect::Open { .. }) => {
                        unreachable!("only a load completion opens a sample")
                    }
                    Some(Effect::Activate { id, decision }) => {
                        self.files_full = false;
                        if self.files.mode == PanelMode::Sheet {
                            self.files_open = false;
                            self.pending = Some(Destination::AfterFiles);
                        }
                        if let Some(decision) = decision {
                            if !self.documents.activate(decision) {
                                return false;
                            }
                            self.invalidate_file_targets();
                        }
                        if self.files_open || invoker != Key::Tree {
                            self.pending =
                                Some(Destination::Document(super::Focus::Row(id), invoker));
                        }
                    }
                    Some(Effect::Close(decision)) => {
                        self.pending = None;
                        return self.change(Action::Decide(decision), invoker);
                    }
                    Some(Effect::FileOptions { id }) => {
                        let view = self.documents.view();
                        let is_open = view.rows().iter().any(|row| row.id == id);
                        if is_open {
                            if let Some(switch) = view.switch(id)
                                && !self.documents.activate(switch)
                            {
                                return false;
                            }
                        } else if !self.documents.open_sample(id, true) {
                            return false;
                        }
                        self.files_full = false;
                        self.invalidate_file_targets();
                        let view = self.documents.view();
                        if view.active() != Some(id) {
                            return false;
                        }
                        let Some(menu) = self.file_state.library.menu(&view, id) else {
                            return false;
                        };
                        let invoker = if self.files.mode == PanelMode::Sheet {
                            self.files_open = false;
                            Key::Files
                        } else {
                            invoker
                        };
                        let (anchor, invoker_top) = popup
                            .map_or((point(px(10.), px(100.)), None), |popup| {
                                (popup.anchor, popup.invoker_top)
                            });
                        self.file_state.popup = Some(Popup {
                            origin: invoker,
                            invoker_top,
                            anchor,
                            kind: PopupKind::File(menu),
                        });
                        self.file_state.scroll.set_offset(point(px(0.), px(0.)));
                        self.pending = Some(Destination::Control(Key::FileClose));
                    }
                    Some(Effect::Pin(decision)) => {
                        if !self.documents.activate(decision) {
                            return false;
                        }
                        self.invalidate_file_targets();
                    }
                    None => {}
                }
            }
            FilesCommand::Scenario(fail) => {
                self.sample_commands = false;
                self.show_files();
                self.file_state.library.retain_focus();
                self.file_state.library.retarget();
                self.file_state.load_listing(fail);
                self.pending = Some(Destination::Files);
            }
            FilesCommand::Retry => {
                if !matches!(self.file_state.listing, ListingState::Failed) {
                    return false;
                }
                self.file_state.load_listing(false);
                self.pending = Some(Destination::Files);
            }
        }
        true
    }

    pub(super) fn complete_file_open(&mut self, request: &OpenRequest, result: OpenResult) -> bool {
        let Some(Effect::Open { row, activate }) =
            self.file_state
                .library
                .complete_open(&self.documents.view(), request, result)
        else {
            return false;
        };
        if !self.documents.open_sample(row.id, activate) {
            return false;
        }
        self.invalidate_file_targets();
        if activate {
            self.files_full = false;
            if self.files.mode == PanelMode::Sheet {
                self.files_open = false;
                self.pending = Some(Destination::AfterFiles);
            } else {
                self.pending = Some(Destination::Document(
                    super::Focus::Row(row.id),
                    // Opening from the header leaves the tree alone.
                    if self.files_open && self.preferred == Key::Tree {
                        Key::Tree
                    } else {
                        Key::Tab(row.id)
                    },
                ));
            }
        }
        true
    }

    fn file_open_blocked(&self) -> bool {
        self.recovery_open
            || self.file_state.popup.is_some()
            || self.documents.view().close_confirmation().is_some()
    }

    fn deliver_file_open(&mut self, request: OpenRequest) -> bool {
        if self.file_open_blocked() {
            self.file_state.deferred.push(request);
            return false;
        }
        self.complete_file_open(&request, OpenResult::Ready)
    }

    pub(super) fn resume_file_opens(&mut self) {
        if self.file_open_blocked() {
            return;
        }
        for request in std::mem::take(&mut self.file_state.deferred) {
            self.complete_file_open(&request, OpenResult::Ready);
        }
    }

    pub(super) fn scroll_file_popup(&self, key: Key) {
        let Some(popup) = &self.file_state.popup else {
            return;
        };
        let index = match &popup.kind {
            PopupKind::Row(menu) => menu.items.iter().position(|item| {
                matches!(item, library::MenuItem::Action { command, .. } if Key::Context(*command) == key)
            }).map(|index| 2 + index),
            PopupKind::File(_) => Some(3),
            PopupKind::Missing(_) => None,
            // Any title comes first.
            PopupKind::Header(menu) => self
                .file_popup_keys()
                .iter()
                .position(|&item| item == key)
                .map(|index| usize::from(menu_title(*menu).is_some()) + index),
            PopupKind::Choose(_) | PopupKind::Open | PopupKind::Overview => self
                .file_popup_keys()
                .iter()
                .position(|&item| item == key)
                .map(|index| 1 + index),
        };
        if let Some(index) = index {
            self.file_state.scroll.scroll_to_item(index);
        }
    }

    pub(super) fn schedule_files_work(&mut self, window: &Window, cx: &Context<Host>) {
        let Some(work) = self.file_state.work.take() else {
            return;
        };
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            let delay = match &work {
                Work::Open(_) => 250,
                Work::Listing(_, _) => 1500,
            };
            executor.timer(Duration::from_millis(delay)).await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(scene) = host.workspace.as_mut() else {
                    return;
                };
                match work {
                    Work::Open(request) => {
                        if !scene.deliver_file_open(request) {
                            return;
                        }
                        scene.sync_row_focus(cx);
                        scene.bind_finder(false, window, cx);
                        scene.sync_files_field(window, cx);
                    }
                    Work::Listing(token, fail) => {
                        if !scene.file_state.complete_listing(&token, fail) {
                            return;
                        }
                    }
                }
                scene.epoch += 1;
                scene.interrupt_drag(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sync_files_field(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.sync_message_field(window, cx);
        let reset = std::mem::take(&mut self.file_state.reset_field);
        if (!self.files_open || reset)
            && let Some(field) = self.file_state.field.take()
        {
            field.update(cx, |field, cx| field.retire(window, cx));
            self.focus.remove(&Key::FilesFilter);
        }
        if !self.files_open {
            return;
        }
        if let Some(field) = &self.file_state.field {
            // Clear and another space empty the filter behind the field.
            if field.read(cx).value() != self.file_state.tree.filter() {
                field.update(cx, |field, cx| field.clear(window, cx));
            }
            return;
        }
        let Ok(model) = Field::new(self.file_state.tree.filter(), 256) else {
            return;
        };
        let entity = cx.new(|cx| crate::field::search::input(model, window, cx));
        cx.subscribe_in(&entity, window, |host, emitter, event, window, cx| {
            use crate::field::Event;
            if !host.showing_workspace() {
                return;
            }
            let Some(scene) = host.workspace.as_mut() else {
                return;
            };
            let epoch = scene.epoch;
            if scene.file_state.field.as_ref() != Some(emitter)
                || !scene.accepts(epoch, Key::FilesFilter)
            {
                return;
            }
            match event {
                Event::Change(value) if emitter.read(cx).submittable() == Some(value.as_str()) => {
                    scene.file_state.tree.set_filter(value);
                    scene.file_state.notice = None;
                    scene.files.scroll.set_offset(point(px(0.), px(0.)));
                    scene.epoch += 1;
                    scene.clear_press();
                    cx.notify();
                }
                // As on the desktop, Escape empties the search and stays there.
                Event::Escape => host.workspace_action(
                    epoch,
                    Key::FilesFilter,
                    Action::Files(FilesCommand::ClearFilter),
                    window,
                    cx,
                ),
                _ => {}
            }
        })
        .detach();
        self.focus
            .insert(Key::FilesFilter, entity.read(cx).focus().clone());
        self.file_state.field = Some(entity);
    }

    /// The commit message has a field only while the repository is open. A
    /// commit retires it, so nothing can write the old message back.
    fn sync_message_field(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        let shown = self.files_open && self.file_key_visible(Key::GitMessage);
        let reset = std::mem::take(&mut self.file_state.reset_message);
        if (!shown || reset)
            && let Some(field) = self.file_state.message.take()
        {
            field.update(cx, |field, cx| field.retire(window, cx));
            self.focus.remove(&Key::GitMessage);
        }
        if !shown || self.file_state.message.is_some() {
            return;
        }
        let message = self.file_state.repository.message();
        let Ok(model) = Field::new(message, git::MESSAGE_BYTES) else {
            return;
        };
        let entity = cx.new(|cx| TextField::new(model, window, cx));
        cx.subscribe_in(&entity, window, |host, emitter, event, window, cx| {
            use crate::field::Event;
            if !host.showing_workspace() {
                return;
            }
            let Some(scene) = host.workspace.as_mut() else {
                return;
            };
            let epoch = scene.epoch;
            if scene.file_state.message.as_ref() != Some(emitter)
                || !scene.accepts(epoch, Key::GitMessage)
            {
                return;
            }
            match event {
                Event::Change(value) if emitter.read(cx).submittable() == Some(value.as_str()) => {
                    scene.file_state.repository.set_message(value);
                    scene.epoch += 1;
                    scene.clear_press();
                    cx.notify();
                }
                Event::Escape => {
                    host.workspace_action(epoch, Key::GitMessage, Action::DismissFiles, window, cx)
                }
                _ => {}
            }
        })
        .detach();
        self.focus
            .insert(Key::GitMessage, entity.read(cx).focus().clone());
        self.file_state.message = Some(entity);
    }
}

impl Host {
    fn file_menu_arrow(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = self
            .workspace
            .as_ref()
            .filter(|scene| scene.file_state.popup.is_some())
        else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let keys = scene.file_popup_keys();
        let key = match event.keystroke.key.as_str() {
            "up" => super::cycle_focus(&keys, scene.focused_key(window), true),
            "down" => super::cycle_focus(&keys, scene.focused_key(window), false),
            "home" => keys[0],
            "end" => keys[keys.len() - 1],
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        self.tab_navigation = true;
        scene.scroll_file_popup(key);
        window.focus(&scene.focus[&key], cx);
        cx.notify();
    }
}

fn menu_title(menu: HeaderMenu) -> Option<&'static str> {
    (menu == HeaderMenu::Spaces).then_some(docs::SWITCH_SPACE)
}

const HEADING_INDENT: f32 = 14.;

/// One row of a list menu. A row with a detail takes two lines.
struct Choice {
    key: Key,
    icon: Div,
    label: &'static str,
    detail: Option<&'static str>,
    selected: bool,
    /// How far a lower heading stands in.
    indent: f32,
    action: Action,
}

fn menu_text_height(
    window: &Window,
    text: &str,
    width: Pixels,
    line_height: Pixels,
    size: f32,
    weight: FontWeight,
) -> Pixels {
    let mut run = window.text_style().to_run(text.len());
    run.font.weight = weight;
    window
        .text_system()
        .shape_text(text.to_owned().into(), px(size), &[run], Some(width), None)
        .map_or(line_height, |lines| {
            lines.iter().map(|line| line.size(line_height).height).sum()
        })
}

fn menu_top(
    below: Pixels,
    invoker_top: Option<Pixels>,
    top: Pixels,
    bottom: Pixels,
    height: Pixels,
) -> Pixels {
    let last_top = (bottom - height).max(top);
    if below <= last_top {
        below.max(top)
    } else if let Some(above) = invoker_top
        .map(|row_top| row_top - px(4.) - height)
        .filter(|above| *above >= top)
    {
        above
    } else {
        last_top
    }
}

impl Scene<'_, '_> {
    pub(super) fn context_label(
        &self,
        label: Stateful<Div>,
        key: Key,
        id: DocumentId,
    ) -> Stateful<Div> {
        if self.passive || self.scene.overflow || !self.scene.accepts(self.scene.epoch, key) {
            return label;
        }
        let Some(menu) = self
            .scene
            .file_state
            .library
            .menu(&self.scene.documents.view(), id)
        else {
            return label;
        };
        let epoch = self.scene.epoch;
        let pointer_target = menu.target.clone();
        let focus = self.scene.focus[&key].clone();
        let anchor = Rc::new(Cell::new((point(px(10.), px(100.)), px(100.))));
        let layout_anchor = anchor.clone();
        let pointer_anchor = anchor.clone();
        label
            .aria_keyshortcuts(if matches!(key, Key::Tab(_)) {
                "ContextMenu Shift+F10 Alt+ArrowLeft Alt+ArrowRight Delete"
            } else {
                "ContextMenu Shift+F10"
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        layout_anchor.set((
                            bounds.origin + point(px(0.), bounds.size.height),
                            bounds.top(),
                        ))
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Right,
                self.cx
                    .listener(move |host, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        controls::clear_focus_cues(host, event, window, cx);
                        let (bottom, top) = pointer_anchor.get();
                        host.workspace_action(
                            epoch,
                            key,
                            Action::Files(FilesCommand::Context(
                                pointer_target.clone(),
                                point(event.position.x, bottom.y),
                                Some(top),
                            )),
                            window,
                            cx,
                        );
                    }),
            )
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        let m = event.keystroke.modifiers;
                        let context_key = match event.keystroke.key.as_str() {
                            "contextmenu" | "menu" | "apps" => !m.modified(),
                            "f10" => m.shift && !m.alt && !m.control && !m.platform,
                            _ => false,
                        };
                        if !context_key || !focus.is_focused(window) {
                            return;
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            host.tab_navigation = true;
                            let (bottom, top) = anchor.get();
                            host.workspace_action(
                                epoch,
                                key,
                                Action::Files(FilesCommand::Context(
                                    menu.target.clone(),
                                    bottom,
                                    Some(top),
                                )),
                                window,
                                cx,
                            );
                        }
                    }),
            )
    }

    pub(super) fn file_popup(
        &self,
        root: Stateful<Div>,
        top: Pixels,
        anchors: &Anchors<'_>,
        window: &Window,
    ) -> Stateful<Div> {
        let Some(popup) = self
            .scene
            .file_state
            .popup
            .as_ref()
            .filter(|_| !self.passive)
        else {
            return root;
        };
        if !matches!(popup.kind, PopupKind::Row(_) | PopupKind::File(_)) {
            return self.choice_popup(root, popup, anchors, window);
        }
        let style = self.menu_style;
        let viewport = window.viewport_size();
        let edge = px(10.);
        let width = px(if matches!(popup.kind, PopupKind::Row(_)) {
            220.
        } else {
            248.
        })
        .min((viewport.width - 2. * edge).max(px(0.)));
        let (menu, file) = match &popup.kind {
            PopupKind::Row(menu) => (menu, false),
            PopupKind::File(menu) => (menu, true),
            _ => return root,
        };
        let view = self.scene.documents.view();
        let document = self
            .scene
            .file_state
            .library
            .current_row(&view, &menu.target);
        let recovered = document.is_some_and(|row| row.recovery().is_some());
        let origin = document
            .filter(|row| {
                recovered || file || self.scene.file_state.library.has_duplicate(&view, *row)
            })
            .map(|row| {
                if recovered {
                    row.details()
                } else {
                    row.parent.to_owned()
                }
            });
        let state = document.filter(|_| file && !recovered).map(|row| {
            if row.modified {
                en::MODIFIED
            } else {
                en::OPEN_STATE
            }
        });
        let inset = px(
            surfaces::recipe(self.p, pell_design::appearance::SurfaceRole::Menu)
                .geometry
                .inset,
        );
        let label_width = (width - 2. * inset - px(16.)).max(px(1.));
        let title = if file {
            menu.filename.clone()
        } else {
            let (stem, extension) = super::strip::filename_parts(&menu.filename);
            modal::filename::fit_middle(stem, extension, f32::from(label_width), |text| {
                modal::filename::measure_at(window, text, 12., true)
            })
        };
        let title_height = if file {
            menu_text_height(
                window,
                &title,
                label_width,
                px(16.),
                12.,
                FontWeight::SEMIBOLD,
            )
        } else {
            px(16.)
        };
        let metadata = [
            origin,
            (file && !recovered).then(|| en::SAMPLE_ORIGIN.to_owned()),
            state.map(str::to_owned),
        ];
        let metadata_height = metadata
            .iter()
            .flatten()
            .map(|line| {
                menu_text_height(window, line, label_width, px(16.), 12., FontWeight::NORMAL)
            })
            .sum::<Pixels>();
        let action_height = |label| {
            let width = (label_width - px(LEAD) - px(pell_design::appearance::MENU_ROW_PADDING))
                .max(px(1.));
            style.row_height.max(
                menu_text_height(
                    window,
                    label,
                    width,
                    px(controls::MENU_LINE_HEIGHT),
                    pell_design::LABEL_SIZE,
                    FontWeight::NORMAL,
                ) + px(8.),
            )
        };
        let rule = px(pell_design::appearance::MENU_GROUP_GAP);
        let actions = if file {
            rule + action_height(en::CLOSE)
        } else {
            menu.items
                .iter()
                .map(|item| match item {
                    library::MenuItem::Action { label, .. } => action_height(label),
                    library::MenuItem::Rule => rule,
                })
                .sum()
        };
        let required = 2. * inset
            + px(8.)
            + title_height
            + metadata_height
            + if metadata_height > px(0.) {
                px(4.)
            } else {
                px(0.)
            }
            + actions
            + px(2.);
        let (anchor, invoker_top) = popup.anchor(anchors);
        // The row popup can flip into the space alongside the header. The
        // document popup stays under the strip after a sheet goes away.
        let top = if file { top + edge } else { edge };
        let bottom = viewport.height - edge;
        let clearance = required.min((bottom - top).max(px(0.)));
        let x = anchor
            .x
            .max(edge)
            .min((viewport.width - edge - width).max(edge));
        let y = menu_top(anchor.y, invoker_top, top, bottom, clearance);
        let row = |key, tool: Tool, label: &'static str, command| {
            self.action(
                controls::styled_menu_row(
                    self.keyboard,
                    self.cx,
                    style,
                    label,
                    label,
                    ButtonKind::Quiet,
                    &self.scene.focus[&key],
                )
                .role(Role::MenuItem)
                .child(text_lead(tool.icon()))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(gpui::Text::new_inaccessible(label.into())),
                ),
                key,
                Action::Files(command),
            )
        };
        let card = modal::menu_card("workspace-file-menu", self.p)
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .max_h(clearance)
            .when(required > clearance, |card| {
                card.track_scroll(&self.scene.file_state.scroll)
            })
            .occlude()
            .role(Role::Dialog)
            .capture_key_down(self.cx.listener(|host, event: &KeyDownEvent, window, cx| {
                host.file_menu_arrow(event, window, cx);
            }))
            .aria_label(if file {
                en::file_menu_name(&menu.accessible_name)
            } else {
                menu.accessible_name.clone()
            })
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::rgb(self.p.quiet))
                    .when(file, |title| title.whitespace_normal())
                    .when(!file, |title| title.whitespace_nowrap())
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .when(metadata_height > px(0.), |header| header.pb(px(4.)))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .whitespace_normal()
                    .text_color(gpui::rgb(self.p.quiet))
                    .children(metadata.into_iter().flatten().map(|line| div().child(line))),
            );
        let card = if file {
            card.child(modal::menu_rule(self.p)).child(row(
                Key::FileClose,
                Tool::CloseTab,
                en::CLOSE,
                FilesCommand::Close,
            ))
        } else {
            card.children(menu.items.iter().map(|item| {
                match item {
                    library::MenuItem::Action {
                        label,
                        tool,
                        command,
                    } => row(
                        Key::Context(*command),
                        *tool,
                        label,
                        FilesCommand::Run(menu.target.clone(), *command),
                    )
                    .into_any_element(),
                    library::MenuItem::Rule => modal::menu_rule(self.p).into_any_element(),
                }
            }))
        };
        let dismiss = Action::Files(FilesCommand::Dismiss);
        self.with_escape(
            root.child(self.popup_backdrop(px(0.), Key::ContextDismiss, dismiss.clone()))
                .child(card),
            Key::ContextDismiss,
            dismiss,
        )
    }

    fn choices(&self, kind: &PopupKind) -> Vec<Choice> {
        let choice = |key, tool: Tool, label, command| Choice {
            key,
            icon: text_lead(tool.icon()),
            label,
            detail: None,
            selected: false,
            indent: 0.,
            action: Action::Files(command),
        };
        let cancel = || Choice {
            icon: text_slot(None),
            ..choice(
                Key::ChoiceCancel,
                Tool::More,
                pell_views::presentation::CloseRequest::CANCEL,
                FilesCommand::Dismiss,
            )
        };
        match kind {
            PopupKind::Missing(_) => vec![choice(
                Key::Reconnect,
                Tool::Reconnect,
                tree_text::RECONNECT,
                FilesCommand::Reconnect,
            )],
            PopupKind::Header(menu) => {
                let space = self.scene.documents.view().space();
                self.scene
                    .header_items(*menu)
                    .map(|item| {
                        let mut row = choice(
                            Key::Item(item),
                            item.tool(),
                            item.label(),
                            FilesCommand::Item(item),
                        );
                        if let HeaderItem::Space(other) = item {
                            row.selected = other == space;
                            row.icon = text_slot(row.selected.then_some(Icon::Check));
                        }
                        row
                    })
                    .collect()
            }
            PopupKind::Choose(_) | PopupKind::Open => {
                let catalog = self.scene.file_state.library.catalog();
                let files = catalog.iter().map(|&row| Choice {
                    key: Key::Choice(row.id),
                    icon: super::strip::document_icon(row),
                    label: row.title,
                    detail: Some(row.parent),
                    selected: false,
                    indent: 0.,
                    action: Action::Files(FilesCommand::Choose(row.id)),
                });
                files.chain([cancel()]).collect()
            }
            PopupKind::Overview => {
                let view = self.scene.search.view();
                let headings = view.outline().enumerate().map(|(row, heading)| Choice {
                    key: Key::Heading(row),
                    icon: text_lead(Tool::Outline.icon()),
                    label: heading.landmark.label,
                    detail: None,
                    selected: false,
                    indent: heading.landmark.depth.saturating_sub(1) as f32 * HEADING_INDENT,
                    action: Action::Find(heading.jump),
                });
                headings.chain([cancel()]).collect()
            }
            PopupKind::Row(_) | PopupKind::File(_) => Vec::new(),
        }
    }

    /// The header's menus, the menu of a missing reference and the list of
    /// sample files. Nothing here reads or changes a real file.
    fn choice_popup(
        &self,
        root: Stateful<Div>,
        popup: &Popup,
        anchors: &Anchors<'_>,
        window: &Window,
    ) -> Stateful<Div> {
        const TITLE_LINE: f32 = 16.;
        const TITLE_PADDING: f32 = 8.;
        const TWO_LINES: f32 = 40.;
        let viewport = window.viewport_size();
        let edge = px(10.);
        let (label, title, detail, width) = match popup.kind {
            PopupKind::Choose(_) => (
                tree_text::RECONNECT_TITLE,
                Some(tree_text::RECONNECT_TITLE),
                Some(tree_text::CHOOSE_FILE),
                300.,
            ),
            PopupKind::Open => (
                docs::OPEN_SAMPLE,
                Some(docs::OPEN_SAMPLE),
                Some(docs::OPEN_SAMPLE_DETAIL),
                300.,
            ),
            PopupKind::Overview => (
                file::DOCUMENT_OVERVIEW,
                Some(file::DOCUMENT_OVERVIEW),
                None,
                300.,
            ),
            PopupKind::Header(menu) => {
                let label = match menu {
                    HeaderMenu::Start => Tool::Start.label(),
                    HeaderMenu::Spaces => docs::SWITCH_SPACE,
                    HeaderMenu::More => Tool::More.label(),
                };
                (label, menu_title(menu), None, 220.)
            }
            _ => (
                tree_text::MISSING_FILE,
                Some(tree_text::MISSING_FILE),
                Some(tree_text::MISSING),
                220.,
            ),
        };
        let detail = if matches!(popup.kind, PopupKind::Overview) {
            let count = self.scene.search.view().outline().count();
            Some(SharedString::from(file::listed_headings(count, false)))
        } else {
            detail.map(SharedString::from)
        };
        let width = px(width).min((viewport.width - 2. * edge).max(px(0.)));
        let inset = surfaces::recipe(self.p, pell_design::appearance::SurfaceRole::Menu)
            .geometry
            .inset;
        let choices = self.choices(&popup.kind);
        let height = |choice: &Choice| {
            if choice.detail.is_some() {
                TWO_LINES
            } else {
                pell_design::CONTROL_HEIGHT
            }
        };
        let lines = usize::from(title.is_some()) + usize::from(detail.is_some());
        let heading_height = if lines > 0 {
            TITLE_PADDING + lines as f32 * TITLE_LINE
        } else {
            0.
        };
        let rows: f32 = choices.iter().map(height).sum();
        let required = px(2. * inset + heading_height + rows + 2.);
        let bottom = viewport.height - edge;
        let clearance = required.min((bottom - edge).max(px(0.)));
        // Choosing a file stands alone, since its button may have gone.
        let (anchor, invoker_top) = if matches!(popup.kind, PopupKind::Open) {
            let left = (viewport.width - width) / 2.;
            (point(left, px(96.)), None)
        } else {
            popup.anchor(anchors)
        };
        let x = anchor
            .x
            .max(edge)
            .min((viewport.width - edge - width).max(edge));
        let y = menu_top(anchor.y, invoker_top, edge, bottom, clearance);
        let quiet = gpui::rgb(self.p.quiet);
        let heading = title.map(|title| {
            div()
                .flex_none()
                .h(px(heading_height))
                .px(px(8.))
                .py(px(TITLE_PADDING / 2.))
                .text_size(px(12.))
                .line_height(px(TITLE_LINE))
                .text_color(quiet)
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(detail.clone().map(|detail| div().truncate().child(detail)))
        });
        let menu = matches!(popup.kind, PopupKind::Header(_));
        let rows = choices.into_iter().map(|choice| {
            let height = px(height(&choice));
            let name = choice.detail.map_or_else(
                || choice.label.to_owned(),
                |detail| format!("{}, {detail}", choice.label),
            );
            self.button(choice.key, choice.label, ButtonKind::Quiet, choice.action)
                .role(if matches!(choice.key, Key::Item(HeaderItem::Space(_))) {
                    Role::MenuItemRadio
                } else {
                    Role::MenuItem
                })
                .aria_label(name)
                .when(
                    matches!(choice.key, Key::Item(HeaderItem::Space(_))),
                    |row| {
                        row.aria_toggled(if choice.selected {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                    },
                )
                .w_full()
                .h(height)
                .min_h(height)
                .flex_none()
                .px(px(6.))
                .pl(px(6. + choice.indent))
                .justify_start()
                .child(choice.icon)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .line_height(px(TITLE_LINE))
                        .child(super::strip::filename(choice.label))
                        .children(choice.detail.map(|detail| {
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(quiet)
                                .child(detail)
                        })),
                )
        });
        let dismiss = Action::Files(FilesCommand::Dismiss);
        let card = modal::menu_card("workspace-choice-menu", self.p)
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .max_h(clearance)
            .when(required > clearance, |card| {
                card.track_scroll(&self.scene.file_state.scroll)
            })
            .occlude()
            .role(if menu { Role::Menu } else { Role::Dialog })
            .aria_label(label)
            .when_some(detail, |card, detail| card.aria_description(detail))
            .capture_key_down(self.cx.listener(|host, event: &KeyDownEvent, window, cx| {
                host.file_menu_arrow(event, window, cx);
            }))
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .children(heading)
            .children(rows);
        self.with_escape(
            root.child(self.popup_backdrop(px(0.), Key::ContextDismiss, dismiss.clone()))
                .child(card),
            Key::ContextDismiss,
            dismiss,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Collection, Sample};
    use super::*;
    use DocumentId::{HarborNotes, IslandNotes, Survey};

    fn intent(scene: &Workspace, id: DocumentId, command: Command) -> Action {
        let target = scene
            .file_state
            .library
            .menu(&scene.documents.view(), id)
            .expect("sample row")
            .target;
        Action::Files(FilesCommand::Run(target, command))
    }

    fn queued_open(scene: &mut Workspace, id: DocumentId) -> OpenRequest {
        assert!(scene.change(intent(scene, id, Command::Open), Key::Tree));
        let Some(Work::Open(request)) = scene.file_state.work.take() else {
            panic!("expected pending sample open");
        };
        request
    }

    #[test]
    fn late_open_inserts_once_without_replacing_navigation_focus() {
        let mut scene = Workspace::with_focus(Default::default());
        let first = queued_open(&mut scene, IslandNotes);
        let second = queued_open(&mut scene, Survey);

        assert!(scene.complete_file_open(&second, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(Survey));
        let close = intent(&scene, HarborNotes, Command::Close);
        assert!(scene.change(close, Key::Tab(HarborNotes)));
        scene.pending = None;

        assert!(scene.complete_file_open(&first, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(Survey));
        assert!(scene.pending.is_none());
        assert!(!scene.complete_file_open(&first, OpenResult::Ready));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes && !row.modified)
        );
    }

    #[test]
    fn pending_file_open_cannot_take_focus_from_a_copy_restored_during_recovery() {
        use pell_views::patterns::{Action as RecoveryAction, DraftId, Example, Sample};

        let mut scene = Workspace::with_focus(Default::default());
        let request = queued_open(&mut scene, IslandNotes);
        scene.begin_recovery();
        assert!(!scene.deliver_file_open(request.clone()));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        let mut example = Example::new(Sample::Recovery);
        let restore = example
            .view()
            .expect("Recovery choices")
            .choices
            .into_iter()
            .find(|choice| choice.decision.id() == RecoveryAction::RestoreCopy(DraftId::Harbor))
            .expect("Harbor restore choice")
            .decision;
        let Some(super::super::Focus::Row(copy)) = scene.restore_draft(0, &mut example, &restore)
        else {
            panic!("restored copy");
        };
        scene.end_recovery(Some(copy));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes)
        );
        assert_eq!(scene.documents.view().active(), Some(copy));
        assert!(
            matches!(scene.pending, Some(Destination::Document(super::super::Focus::Row(id), Key::Tab(tab))) if id == copy && tab == copy)
        );
        assert!(!scene.deliver_file_open(request));
    }

    #[test]
    fn opening_context_is_quiet_and_file_options_switches_before_the_dirty_guard() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.documents = Collection::new(Sample::Many);
        scene.files_open = true;
        scene.files.mode = PanelMode::Sheet;
        let view = scene.documents.view();
        let target = scene
            .file_state
            .library
            .menu(&view, IslandNotes)
            .expect("dirty duplicate")
            .target;
        let origin = Key::Tree;
        assert!(scene.change(
            Action::Files(FilesCommand::Context(
                target,
                point(px(0.), px(0.)),
                Some(px(0.))
            )),
            origin
        ));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(!scene.accepts(scene.epoch, Key::DismissFiles));
        assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
        assert!(matches!(scene.pending, Some(Destination::Control(key)) if key == origin));

        assert!(scene.change(intent(&scene, IslandNotes, Command::FileOptions), origin));
        assert_eq!(scene.documents.view().active(), Some(IslandNotes));
        assert!(!scene.files_open);
        assert_eq!(scene.file_popup_keys(), [Key::FileClose]);
        let popup = scene.file_state.popup.as_ref().expect("File options popup");
        let strip = point(px(88.), px(48.));
        let (anchor, invoker_top) = popup.placement_anchor(strip);
        assert_eq!(anchor, point(px(88.), px(54.)));
        assert_eq!(invoker_top, None);
        assert_eq!(
            menu_top(anchor.y, invoker_top, px(10.), px(410.), px(140.)),
            px(54.)
        );
        assert!(scene.change(Action::Files(FilesCommand::Close), Key::FileClose));
        assert_eq!(
            scene
                .documents
                .view()
                .close_confirmation()
                .expect("dirty guard")
                .row
                .id,
            IslandNotes
        );
    }

    fn harbor_context(scene: &mut Workspace) {
        let target = scene
            .file_state
            .library
            .menu(&scene.documents.view(), HarborNotes)
            .expect("Harbor row")
            .target;
        assert!(scene.change(
            Action::Files(FilesCommand::Context(
                target,
                point(px(0.), px(130.)),
                Some(px(96.))
            )),
            Key::Tree,
        ));
    }

    fn popup_target(scene: &Workspace) -> Target {
        let popup = scene.file_state.popup.as_ref().expect("open popup");
        match &popup.kind {
            PopupKind::Row(menu) | PopupKind::File(menu) => menu.target.clone(),
            _ => panic!("a file menu"),
        }
    }

    #[test]
    fn delayed_open_waits_for_row_menu_pin_or_dismiss_and_keeps_its_invoker() {
        for pin in [false, true] {
            let mut scene = Workspace::with_focus(Default::default());
            scene.files_open = true;
            scene.files.mode = PanelMode::Dock;
            let pending = queued_open(&mut scene, IslandNotes);
            harbor_context(&mut scene);
            let captured = popup_target(&scene);

            assert!(!scene.deliver_file_open(pending));
            scene.resume_file_opens();
            assert_eq!(scene.documents.view().rows().len(), 1);
            assert!(
                scene
                    .file_state
                    .library
                    .current_row(&scene.documents.view(), &captured)
                    .is_some()
            );
            if pin {
                assert!(scene.change(
                    Action::Files(FilesCommand::Run(captured, Command::TogglePin)),
                    Key::Context(Command::TogglePin)
                ));
                assert!(scene.documents.view().pinned(HarborNotes));
            } else {
                assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
            }
            scene.resume_file_opens();
            assert!(scene.file_state.popup.is_none());
            assert!(matches!(
                scene.pending,
                Some(Destination::Control(Key::Tree))
            ));
            assert_eq!(scene.documents.view().active(), Some(HarborNotes));
            assert!(
                scene
                    .documents
                    .view()
                    .rows()
                    .iter()
                    .any(|row| row.id == IslandNotes)
            );
        }
    }

    #[test]
    fn delayed_open_waits_through_file_options_and_its_dirty_close() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        scene
            .documents
            .update_harbor_modified("Changed Harbor sample");
        let pending = queued_open(&mut scene, IslandNotes);
        harbor_context(&mut scene);
        assert!(scene.change(
            Action::Files(FilesCommand::Run(
                popup_target(&scene),
                Command::FileOptions
            )),
            Key::Context(Command::FileOptions),
        ));
        assert!(!scene.deliver_file_open(pending));
        scene.resume_file_opens();
        let harbor = scene
            .file_state
            .library
            .current_row(&scene.documents.view(), &popup_target(&scene))
            .expect("current File metadata");
        assert!(harbor.modified);
        assert_eq!(harbor.id, HarborNotes);
        assert!(scene.change(Action::Files(FilesCommand::Close), Key::FileClose));
        scene.resume_file_opens();
        assert_eq!(scene.documents.view().rows().len(), 1);
        let cancel = scene
            .documents
            .view()
            .close_confirmation()
            .expect("guarded Harbor close")
            .cancel;
        assert!(scene.change(Action::Decide(cancel), Key::Cancel));
        scene.resume_file_opens();
        assert!(matches!(
            scene.pending,
            Some(Destination::Document(
                super::super::Focus::Row(HarborNotes),
                Key::Tree
            ))
        ));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes)
        );
    }

    #[test]
    fn keyboard_menu_leaves_clearance_below_or_above_the_invoking_row() {
        let top = px(10.);
        let bottom = px(390.);
        let height = px(142.);
        assert_eq!(
            menu_top(px(134.), Some(px(96.)), top, bottom, height),
            px(134.)
        );
        assert_eq!(
            menu_top(px(336.), Some(px(296.)), top, bottom, height),
            px(150.)
        );
    }

    #[test]
    fn roomy_menus_clear_the_tab_strip_and_files_rows() {
        let scene = Workspace::with_focus(Default::default());
        let view = scene.documents.view();
        let tile = |origin, bottom, top, file| {
            let menu = scene
                .file_state
                .library
                .menu(&view, HarborNotes)
                .expect("sample menu");
            Popup {
                origin,
                anchor: point(px(16.), bottom),
                invoker_top: Some(top),
                kind: if file {
                    PopupKind::File(menu)
                } else {
                    PopupKind::Row(menu)
                },
            }
        };
        let physical = |value: f32| px(value * 96. / 110.);
        let strip = point(px(88.), physical(61.));
        let tab = tile(Key::Tab(HarborNotes), physical(52.5), physical(17.), false);
        let (below, top) = tab.placement_anchor(strip);
        let y = menu_top(below.y, top, px(10.), physical(610.), physical(200.));
        assert!(y >= physical(61.));

        for file in [false, true] {
            let row = tile(Key::Tree, physical(288.), physical(251.), file);
            let (below, top) = row.placement_anchor(strip);
            let y = menu_top(below.y, top, px(10.), physical(610.), physical(160.));
            assert!(y >= physical(294.));
        }
    }

    #[test]
    fn minimum_window_row_menu_fits_above_its_row_alongside_the_header() {
        // Logical sizes for the minimum capture at 110 DPI.
        let physical = |value: f32| px(value * 96. / 110.);
        let y = menu_top(
            physical(290.) + px(6.),
            Some(physical(251.)),
            px(10.),
            physical(470.),
            physical(200.),
        );
        assert!(y > physical(45.) && y < physical(48.));
        assert!(y + physical(200.) < physical(251.));
    }

    #[test]
    fn listing_retry_preserves_scope_query_rows_and_active_identity() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.file_state.tree.set_filter("Island station");
        let filtered_ids = |scene: &Workspace| {
            let rows = scene.file_state.tree.rows();
            rows.iter().map(|row| row.node).collect::<Vec<_>>()
        };
        let before = filtered_ids(&scene);
        assert!(scene.change(
            Action::Files(FilesCommand::Scenario(true)),
            Key::FilesScenario(true)
        ));
        let Some(Work::Listing(failure, true)) = scene.file_state.work.take() else {
            panic!("expected failed scenario request");
        };
        assert_eq!(scene.file_state.status(), Some((en::FILES_LOADING, false)));
        assert!(scene.file_state.complete_listing(&failure, true));
        assert_eq!(scene.file_state.status(), Some((en::FILES_FAILED, true)));
        assert_eq!(filtered_ids(&scene), before);

        assert!(scene.change(Action::Files(FilesCommand::Retry), Key::FilesRetry));
        let Some(Work::Listing(retry, false)) = scene.file_state.work.take() else {
            panic!("expected retry request");
        };
        assert!(!scene.file_state.complete_listing(&failure, true));
        assert_eq!(scene.file_state.status(), Some((en::FILES_LOADING, false)));
        assert!(scene.file_state.complete_listing(&retry, false));
        assert_eq!(scene.file_state.status(), None);
        assert_eq!(scene.file_state.tree.filter(), "Island station");
        assert_eq!(filtered_ids(&scene), before);
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
    }

    #[test]
    fn menu_callback_is_retired_by_navigation_even_when_its_load_is_still_pending() {
        let mut scene = Workspace::with_focus(Default::default());
        let open = queued_open(&mut scene, IslandNotes);
        let old_options = intent(&scene, IslandNotes, Command::FileOptions);
        assert!(scene.change(Action::OpenFiles, Key::Files));
        assert!(!scene.change(old_options, Key::Tree));
        scene.pending = None;
        assert!(scene.complete_file_open(&open, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(scene.pending.is_none());
    }

    fn node(scene: &Workspace, item: library::tree::Item) -> Node {
        let rows = scene.file_state.tree.rows();
        rows.iter()
            .find(|row| row.item == item)
            .expect("sample row")
            .node
    }

    /// Where rows sit in the smallest window.
    fn spot() -> Spot {
        use super::super::sidebar::{Frame, Width};

        let width = Width {
            saved: pell_design::placement::browser::DEFAULT_WIDTH,
            docked: None,
            full: false,
        };
        Frame::new((430., 390.), 46., width, false, None, false).spot(0., 1)
    }

    #[test]
    fn a_missing_reference_is_repaired_or_left_alone() {
        use library::tree::Item;

        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        let missing = node(&scene, Item::Missing);
        let offer = || Action::Files(FilesCommand::Missing(missing, spot()));
        assert!(scene.change(offer(), Key::Tree));
        assert_eq!(scene.file_popup_keys(), [Key::Reconnect]);
        assert!(scene.change(Action::Files(FilesCommand::Reconnect), Key::Reconnect));
        let keys = scene.file_popup_keys();
        assert_eq!(keys.first(), Some(&Key::Choice(HarborNotes)));
        assert_eq!(keys.last(), Some(&Key::ChoiceCancel));

        assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ChoiceCancel));
        assert_eq!(scene.file_state.tree.item(missing), Some(Item::Missing));
        assert_eq!(scene.file_state.notice, None);
        assert!(matches!(
            scene.pending,
            Some(Destination::Control(Key::Tree))
        ));

        assert!(scene.change(offer(), Key::Tree));
        assert!(scene.change(Action::Files(FilesCommand::Reconnect), Key::Reconnect));
        assert!(scene.change(
            Action::Files(FilesCommand::Choose(Survey)),
            Key::Choice(Survey)
        ));
        assert_eq!(
            scene.file_state.tree.item(missing),
            Some(Item::Reference(Survey))
        );
        assert_eq!(
            scene.file_state.notice.as_deref(),
            Some(tree_text::RECONNECTED)
        );
        assert!(!scene.change(offer(), Key::Tree));
        assert_eq!(scene.documents.view().rows().len(), 1);
    }

    #[test]
    fn pressing_a_row_opens_its_file_or_folder_and_nothing_offline() {
        use library::tree::{Item, Place};

        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        let press = |scene: &mut Workspace, node| {
            scene.change(Action::Files(FilesCommand::Press(node)), Key::Tree)
        };
        let island = node(&scene, Item::Place(Place::Island));
        assert!(press(&mut scene, island));
        assert_eq!(scene.file_state.tree.focused(), Some(island));
        let file = node(&scene, Item::File(IslandNotes));
        assert!(press(&mut scene, file));
        assert!(matches!(scene.file_state.work, Some(Work::Open(_))));

        let offline = node(&scene, Item::Place(Place::Archive));
        let before = scene.file_state.tree.rows();
        assert!(press(&mut scene, offline));
        assert_eq!(scene.file_state.tree.rows(), before);
        assert_eq!(scene.file_state.tree.focused(), Some(offline));
    }

    #[test]
    fn a_commit_retires_its_message_and_leaves_focus_on_git() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        scene.file_state.tree.browse(Space::Survey);
        assert!(scene.change(Action::Files(FilesCommand::GitPanel), Key::GitPanel));
        let run = |scene: &mut Workspace, action| {
            let intent = scene.file_state.repository.intent(action);
            let intent = intent.expect("available command");
            scene.change(Action::Files(FilesCommand::Git(intent)), Key::Git(action))
        };
        let stage = Key::Git(git::Action::StageAll);
        assert!(scene.accepts(scene.epoch, stage));
        assert!(run(&mut scene, git::Action::StageAll));
        // The command that just ran is gone, so Git takes its focus.
        assert!(!scene.accepts(scene.epoch, stage));
        assert!(matches!(
            scene.pending,
            Some(Destination::Control(Key::GitPanel))
        ));

        scene.file_state.reset_message = false;
        assert!(!scene.file_key_visible(Key::Git(git::Action::Commit)));
        scene.file_state.repository.set_message("Log the storm");
        assert!(run(&mut scene, git::Action::Commit));
        assert!(scene.file_state.reset_message);
        assert_eq!(
            scene.file_state.notice,
            scene.file_state.repository.notice()
        );
        assert!(scene.file_state.notice.is_some());
        // The next command, such as clearing a search, retires the result.
        assert!(scene.change(Action::Files(FilesCommand::ClearFilter), Key::FilesClear));
        assert_eq!(scene.file_state.notice, None);
        assert_eq!(scene.file_state.repository.message(), "");
        assert!(!scene.file_key_visible(Key::GitMessage));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .all(|row| !row.modified)
        );
    }

    #[test]
    fn a_row_menu_returns_to_its_own_row() {
        use library::tree::{Item, Place};

        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        let first = node(&scene, Item::Place(Place::Harbor));
        let second = node(&scene, Item::File(HarborNotes));
        assert!(scene.change(Action::Files(FilesCommand::FocusRow(first)), Key::Tree));
        let menu = scene
            .file_state
            .library
            .menu(&scene.documents.view(), HarborNotes)
            .expect("Harbor menu");
        let open = |node, target: &Target| {
            Action::Files(FilesCommand::RowContext(node, target.clone(), spot()))
        };
        // A target from another row is refused and leaves focus alone.
        assert!(!scene.change(open(first, &menu.target), Key::Tree));
        assert_eq!(scene.file_state.tree.focused(), Some(first));
        assert!(scene.change(open(second, &menu.target), Key::Tree));
        assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
        assert_eq!(scene.file_state.tree.focused(), Some(second));
        assert!(matches!(
            scene.pending,
            Some(Destination::Control(Key::Tree))
        ));
    }

    #[test]
    fn every_row_with_a_menu_opens_its_own_and_gets_focus_back() {
        use library::tree::Item;

        for mode in [PanelMode::Dock, PanelMode::Sheet] {
            let mut scene = Workspace::with_focus(Default::default());
            scene.files_open = true;
            scene.files.mode = mode;
            let rows = scene.file_state.tree.rows();
            let mut opened = 0;
            for (index, entry) in rows.iter().enumerate() {
                // The request comes from a row that does not have focus yet.
                let elsewhere = rows[(index + 1) % rows.len()].node;
                assert!(scene.change(Action::Files(FilesCommand::FocusRow(elsewhere)), Key::Tree));
                let Some(options) = scene.row_options(entry, spot()) else {
                    assert!(matches!(entry.item, Item::Place(_)), "{:?}", entry.item);
                    continue;
                };
                opened += 1;
                assert!(scene.change(options, Key::Tree), "{:?}", entry.item);
                let popup = scene.file_state.popup.as_ref().expect("row menu");
                match (&popup.kind, entry.item) {
                    (PopupKind::Missing(node), Item::Missing) => assert_eq!(*node, entry.node),
                    (PopupKind::Row(menu), item) => {
                        assert_eq!(Some(menu.target.id()), item.document());
                    }
                    _ => panic!("another menu opened for {:?}", entry.item),
                }
                assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
                assert!(scene.file_state.popup.is_none());
                assert_eq!(scene.file_state.tree.focused(), Some(entry.node));
                assert!(matches!(
                    scene.pending,
                    Some(Destination::Control(Key::Tree))
                ));
            }
            assert!(opened > 1);
        }
    }

    /// Shift+F10 and assistive technology send the same request as the button,
    /// and both reach rows that the wheel has moved out of view.
    #[test]
    fn a_menu_brings_its_row_into_view_and_lines_up_with_it() {
        use pell_design::placement::browser::{FOCUS_INSIDE, ROW_PITCH};

        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Sheet;
        let rows = scene.file_state.tree.rows();
        let spot = spot();
        let end = rows.len() as f32 * ROW_PITCH - spot.height;
        assert!(end > ROW_PITCH, "the sample must scroll");
        let (mut above, mut inside, mut below) = (0, 0, 0);
        for wheel in [0., end] {
            for (index, entry) in rows.iter().enumerate() {
                assert!(scene.change(Action::Files(FilesCommand::FocusRow(entry.node)), Key::Tree));
                // The request was drawn before the wheel turned.
                let Some(options) = scene.row_options(entry, spot) else {
                    continue;
                };
                scene.files.scroll.set_offset(point(px(0.), px(-wheel)));
                let row = index as f32 * ROW_PITCH;
                let expected = if row < wheel {
                    above += 1;
                    row
                } else if row + ROW_PITCH > wheel + spot.height {
                    below += 1;
                    row + ROW_PITCH - spot.height
                } else {
                    inside += 1;
                    wheel
                };
                assert!(scene.change(options, Key::Tree));
                assert_eq!(scene.files.scroll.offset().y, px(-expected));
                let popup = scene.file_state.popup.as_ref().expect("row menu");
                let top = spot.top + row - expected;
                assert_eq!(popup.invoker_top, Some(px(top)));
                assert_eq!(
                    popup.anchor,
                    point(spot.x, px(top + ROW_PITCH - FOCUS_INSIDE))
                );
                assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
                assert_eq!(scene.file_state.tree.focused(), Some(entry.node));
                assert!(matches!(
                    scene.pending,
                    Some(Destination::Control(Key::Tree))
                ));
                assert_eq!(scene.files.scroll.offset().y, px(-expected));
            }
        }
        assert!(above > 0 && inside > 0 && below > 0);
    }

    #[test]
    fn a_repository_that_fills_the_dock_takes_focus_from_what_it_hides() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.files.mode = PanelMode::Dock;
        scene.file_state.tree.browse(Space::Survey);
        scene.file_state.git_open = true;
        for key in [Key::Tree, Key::FilesFilter] {
            assert_eq!(scene.hidden_dock_focus(key), None);
        }
        scene.file_state.git_full = true;
        for key in [Key::Tree, Key::FilesFilter] {
            assert_eq!(scene.hidden_dock_focus(key), Some(Key::GitPanel));
        }
        for key in [Key::GitPanel, Key::GitMessage, Key::Files] {
            assert_eq!(scene.hidden_dock_focus(key), None);
        }
    }

    fn press_item(scene: &mut Workspace, item: HeaderItem) {
        let key = Key::Item(item);
        assert!(scene.accepts(scene.epoch, key), "{item:?}");
        assert!(scene.change(Action::Files(FilesCommand::Item(item)), key));
    }

    fn open_menu(scene: &mut Workspace, key: Key, menu: HeaderMenu) {
        assert!(scene.accepts(scene.epoch, key), "{key:?}");
        assert!(scene.change(Action::Files(FilesCommand::OpenMenu(menu)), key));
    }

    #[test]
    fn plus_starts_a_note_and_opens_a_sample_in_this_space() {
        let mut scene = Workspace::with_focus(Default::default());
        open_menu(&mut scene, Key::Plus, HeaderMenu::Start);
        assert_eq!(
            scene.file_popup_keys(),
            [HeaderItem::New, HeaderItem::Open].map(Key::Item)
        );
        // Nothing behind the menu acts while it is open.
        assert!(!scene.accepts(scene.epoch, Key::Plus));
        press_item(&mut scene, HeaderItem::New);
        let note = scene.documents.view().active().expect("new note");
        assert!(note.temporary());
        assert!(matches!(
            scene.pending,
            Some(Destination::Document(super::super::Focus::Row(id), Key::Plus)) if id == note
        ));

        open_menu(&mut scene, Key::Plus, HeaderMenu::Start);
        press_item(&mut scene, HeaderItem::Open);
        assert_eq!(scene.file_popup_keys().last(), Some(&Key::ChoiceCancel));
        assert!(scene.change(
            Action::Files(FilesCommand::Choose(Survey)),
            Key::Choice(Survey)
        ));
        assert!(scene.file_state.popup.is_none());
        let Some(Work::Open(request)) = scene.file_state.work.take() else {
            panic!("expected a sample open");
        };
        assert!(scene.complete_file_open(&request, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(Survey));
    }

    #[test]
    fn a_new_note_keeps_focus_when_an_earlier_open_arrives() {
        for menu in [false, true] {
            let mut scene = Workspace::with_focus(Default::default());
            let close = intent(&scene, HarborNotes, Command::Close);
            assert!(scene.change(close, Key::Tab(HarborNotes)));
            let request = queued_open(&mut scene, Survey);
            if menu {
                open_menu(&mut scene, Key::Plus, HeaderMenu::Start);
                press_item(&mut scene, HeaderItem::New);
            } else {
                // Assistive technology can press New without moving focus first,
                // so only the command itself can take over from the open.
                assert!(scene.accepts(scene.epoch, Key::NewNote));
                assert!(scene.change(Action::Files(FilesCommand::NewNote), Key::NewNote));
            }
            let note = scene.documents.view().active().expect("new note");
            assert!(note.temporary());
            assert!(matches!(
                scene.pending,
                Some(Destination::Document(super::super::Focus::Row(id), _)) if id == note
            ));
            scene.pending = None;

            assert!(scene.complete_file_open(&request, OpenResult::Ready));
            let view = scene.documents.view();
            assert_eq!(view.active(), Some(note));
            assert!(view.rows().iter().any(|row| row.id == Survey));
            assert!(scene.pending.is_none());
        }
    }

    #[test]
    fn switching_spaces_keeps_pins_and_returns_to_the_button() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.documents = Collection::new(Sample::Many);
        let pin = scene.documents.view().toggle_pin(Survey).expect("open tab");
        assert!(scene.change(Action::Decide(pin), Key::Tab(Survey)));
        open_menu(&mut scene, Key::Space, HeaderMenu::Spaces);
        press_item(&mut scene, HeaderItem::Space(Space::Journal));
        let view = scene.documents.view();
        assert_eq!(view.space(), Space::Journal);
        // The pin stands in for the tab this space had of its own.
        let ids: Vec<_> = view.rows().iter().map(|row| row.id).collect();
        assert_eq!(ids, [DocumentId::TideLog, Survey]);
        assert!(view.pinned(Survey));
        assert_eq!(scene.file_state.tree.label(), Space::Journal.label());
        assert!(matches!(
            scene.pending,
            Some(Destination::Control(Key::Space))
        ));

        // The current space only closes the menu.
        open_menu(&mut scene, Key::Space, HeaderMenu::Spaces);
        press_item(&mut scene, HeaderItem::Space(Space::Journal));
        assert!(scene.file_state.popup.is_none());
        assert_eq!(scene.documents.view().rows().len(), 2);
    }

    #[test]
    fn more_reaches_every_header_command_at_any_width() {
        let mut scene = Workspace::with_focus(Default::default());
        let every = [
            HeaderItem::New,
            HeaderItem::Open,
            HeaderItem::File,
            HeaderItem::Overview,
            HeaderItem::Spaces,
        ];
        open_menu(&mut scene, Key::More, HeaderMenu::More);
        assert_eq!(scene.file_popup_keys(), every.map(Key::Item));
        press_item(&mut scene, HeaderItem::Spaces);
        press_item(&mut scene, HeaderItem::Space(Space::Survey));
        assert_eq!(scene.documents.view().space(), Space::Survey);
        assert!(matches!(
            scene.pending,
            Some(Destination::Control(Key::More))
        ));
        let tabs = scene.documents.view().rows().to_vec();
        for row in tabs {
            let close = scene.documents.view().close(row.id).expect("clean tab");
            assert!(scene.change(Action::Decide(close), Key::TabClose(row.id)));
        }
        assert_eq!(scene.documents.view().active(), None);
        // Without a document there is no file to describe.
        open_menu(&mut scene, Key::More, HeaderMenu::More);
        for item in [HeaderItem::File, HeaderItem::Overview] {
            assert!(!scene.file_popup_keys().contains(&Key::Item(item)));
        }
    }

    #[test]
    fn overview_keeps_the_heading_in_view_when_files_becomes_a_sheet() {
        for (start, width) in [(735., 735.), (735., 734.), (430., 430.)] {
            let mut scene = Workspace::with_focus(Default::default());
            assert!(scene.documents.open_sample(Survey, true));
            scene.search.bind_document(&scene.documents.view(), false);
            scene.files_open = start == 735.;
            scene.show(scene.shown(start), start);
            assert_eq!(scene.files.mode == PanelMode::Dock, start == 735.);
            open_menu(&mut scene, Key::More, HeaderMenu::More);
            press_item(&mut scene, HeaderItem::Overview);
            scene.show(scene.shown(width), width);
            assert_eq!(scene.files.mode == PanelMode::Sheet, width == 734.);
            let key = Key::Heading(1);
            assert!(scene.accepts(scene.epoch, key));
            let heading = scene.search.view().outline().nth(1).expect("North point");
            let effect = scene.activate_find(key, heading.jump).expect("jump");
            assert_eq!(effect.reveal, Some(heading.landmark.offset));
            assert_eq!(
                effect.focus,
                Some(super::super::finder::copy::Focus::Reading)
            );
            let focus = super::super::FindControl::Reading;
            scene.show(scene.shown(width), width);
            assert!(!scene.covers_document());
            assert_eq!(scene.files.mode == PanelMode::Dock, width == 735.);
            assert_eq!(scene.search.find_focus(focus), focus);
            assert!(scene.accepts(scene.epoch, focus.into()));
        }
    }

    #[test]
    fn choosing_north_point_resumes_checklist_without_leaving_survey() {
        let mut scene = Workspace::with_focus(Default::default());
        assert!(scene.documents.open_sample(Survey, true));
        scene.search.bind_document(&scene.documents.view(), false);
        let pending = queued_open(&mut scene, DocumentId::Checklist);
        open_menu(&mut scene, Key::More, HeaderMenu::More);
        press_item(&mut scene, HeaderItem::Overview);
        assert!(!scene.deliver_file_open(pending.clone()));
        let heading = scene.search.view().outline().nth(1).expect("North point");
        let effect = scene
            .activate_find(Key::Heading(1), heading.jump)
            .expect("jump");
        assert_eq!(effect.reveal, Some(heading.landmark.offset));
        assert_eq!(
            effect.focus,
            Some(super::super::finder::copy::Focus::Reading)
        );
        assert!(scene.file_state.deferred.is_empty());
        assert!(!scene.deliver_file_open(pending));
        assert_eq!(scene.documents.view().active(), Some(Survey));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == DocumentId::Checklist)
        );
    }

    #[test]
    fn document_overview_lists_the_headings_and_goes_to_one() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.documents = Collection::new(Sample::Many);
        for (id, headings) in [(Survey, 7), (DocumentId::Inventory, 0)] {
            let switch = scene.documents.view().switch(id).expect("open tab");
            assert!(scene.documents.activate(switch));
            scene.search.bind_document(&scene.documents.view(), false);
            scene.files_full = true;
            open_menu(&mut scene, Key::More, HeaderMenu::More);
            press_item(&mut scene, HeaderItem::Overview);
            let keys = scene.file_popup_keys();
            assert_eq!(keys.len(), headings + 1);
            assert_eq!(keys.last(), Some(&Key::ChoiceCancel));
            let Some(row) = headings.checked_sub(1) else {
                assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
                continue;
            };
            let key = Key::Heading(row);
            assert!(scene.accepts(scene.epoch, key));
            let heading = scene.search.view().outline().nth(row).expect("heading");
            let effect = scene
                .activate_find(key, heading.jump)
                .expect("go to the heading");
            assert_eq!(effect.reveal, Some(heading.landmark.offset));
            assert_eq!(
                effect.focus,
                Some(super::super::finder::copy::Focus::Reading)
            );
            // Neither the menu nor a full sidebar stays over the text.
            assert!(scene.file_state.popup.is_none());
            assert!(!scene.files_full);
        }
    }
}
