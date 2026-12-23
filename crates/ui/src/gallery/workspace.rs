//! Native gallery binding for one synthetic document collection.
mod context;
mod files;
mod finder;
mod large;
mod reading;
#[cfg(test)]
mod recovery_tests;
mod result_row;
mod ruler;
mod session;
mod sidebar;
mod strip;

use super::super::{
    ButtonKind, Host, Palette, application, button,
    chrome::{Chrome, WorkspaceIslands},
    controls, heading,
    icon::{Icon, IconSize, text_icon, text_lead},
    island, modal, viewport,
};
use context::{FilesCommand, FilesState, HeaderItem, HeaderMenu};
use files::{Asked, Panel, PanelMode, Resize, Shown};
use finder::{Control as FindControl, Search};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, KeyboardButton, MouseButton,
    Pixels, Role, ScrollHandle, Size, Stateful, Window, div, prelude::*, px,
};
use pell_design::placement::{COMPACT_WIDTH, GROUP, TOP, panels, workspace};
use pell_platform::Caption;
use pell_views::patterns::{Action as RecoveryAction, Decision as RecoveryDecision, Example};
use pell_views::presentation::gallery_documents::{
    self as docs, Collection, Decision, DocumentId, Focus, Row, Sample, View,
};
use pell_views::presentation::gallery_library as library;
use pell_views::tool::Tool;
use std::collections::HashMap;
use strip::Strip;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Key {
    Tab(DocumentId),
    TabClose(DocumentId),
    Row(DocumentId),
    Sample(Sample),
    Large,
    LargePresentation,
    Overflow,
    Dismiss,
    Space,
    Plus,
    File,
    More,
    /// A command in the plus, space or More menu.
    Item(HeaderItem),
    /// The two commands on the page without a document.
    NewNote,
    OpenFile,
    Cancel,
    Discard,
    Files,
    DismissFiles,
    /// Fills the window with Files, or goes back.
    Full,
    FilesFilter,
    FilesClear,
    FilesRetry,
    /// The whole tree is one tab stop.
    Tree,
    /// Identifies a press on one row. Its focus belongs to the tree.
    TreeRow(library::tree::Node),
    GitPanel,
    Git(library::git::Action),
    GitMessage,
    Reconnect,
    /// A file that a missing reference can point at.
    Choice(DocumentId),
    /// A heading in Document overview.
    Heading(usize),
    ChoiceCancel,
    Recovery,
    ReturnToControls,
    FilesScenario(bool),
    Context(library::Command),
    ContextDismiss,
    FileClose,
    Splitter,
    SampleCommands,
    QuitSample,
    FailCheckpoint,
    RetryCheckpoint,
    ReadingCommand(reading::Control),
    Find(FindControl),
}

#[derive(Clone)]
enum Action {
    Decide(Decision),
    Switch(DocumentId, Option<Decision>),
    Sample(Sample),
    Large,
    LargePresentation,
    LargeSearch(finder::copy::progress::Phase),
    OpenOverflow,
    DismissOverflow,
    OpenFiles,
    DismissFiles,
    Files(FilesCommand),
    Find(finder::copy::Intent),
    /// Go to a result by its place among the matches in every file.
    Match {
        index: usize,
        wrapped: bool,
    },
    ToggleMatches,
    ShowResults,
    /// List the matches in a section, or go back to the ruler.
    Markers(Option<usize>),
    ToggleFull,
    OpenSampleCommands,
    DismissSampleCommands,
    Checkpoint(Decision),
    Reading(reading::Command),
    OpenRecovery,
    ReturnToControls,
}

fn header_dismissal(overflow: bool, files: PanelMode) -> Option<(Key, Action)> {
    if overflow {
        Some((Key::Dismiss, Action::DismissOverflow))
    } else if files == PanelMode::Sheet {
        Some((Key::DismissFiles, Action::DismissFiles))
    } else {
        None
    }
}

enum Destination {
    Document(Focus, Key),
    AfterOverflow,
    Files,
    AfterFiles,
    Find(FindControl),
    Control(Key),
}

#[derive(Clone, Copy, PartialEq)]
struct Reveal {
    key: Key,
    width: Pixels,
    height: Pixels,
    scale: f32,
    epoch: usize,
}

fn update_reveal(last: &mut Option<Reveal>, next: Option<Reveal>) -> Option<Key> {
    (std::mem::replace(last, next) != next)
        .then_some(next)
        .flatten()
        .map(|reveal| reveal.key)
}

fn surface_accepts(
    confirming: bool,
    overflow: bool,
    files: PanelMode,
    empty: bool,
    key: Key,
) -> bool {
    if confirming {
        return matches!(key, Key::Cancel | Key::Discard);
    }
    if overflow {
        return matches!(key, Key::Dismiss | Key::Row(_));
    }
    if key == Key::DismissFiles {
        return files != PanelMode::Closed;
    }
    match key {
        Key::Cancel
        | Key::Discard
        | Key::Dismiss
        | Key::Row(_)
        | Key::QuitSample
        | Key::FailCheckpoint
        | Key::Item(_)
        | Key::Heading(_)
        | Key::Recovery => false,
        Key::Splitter => files == PanelMode::Dock,
        Key::NewNote | Key::OpenFile => files != PanelMode::Sheet && empty,
        _ => files != PanelMode::Sheet,
    }
}

/// Controls inside the sidebar, which has its own rules for what shows.
fn sidebar_key(key: Key) -> bool {
    matches!(
        key,
        Key::Full
            | Key::FilesFilter
            | Key::FilesClear
            | Key::FilesRetry
            | Key::Tree
            | Key::TreeRow(_)
            | Key::GitPanel
            | Key::Git(_)
            | Key::GitMessage
    )
}

/// What lies under a sidebar that fills the window. The header stays in reach.
fn covered_key(key: Key) -> bool {
    match key {
        Key::Find(control) => control != FindControl::Open,
        _ => matches!(
            key,
            Key::NewNote
                | Key::OpenFile
                | Key::Sample(_)
                | Key::Large
                | Key::LargePresentation
                | Key::SampleCommands
                | Key::ReturnToControls
                | Key::Splitter
        ),
    }
}

fn files_panel_key(key: Key) -> bool {
    sidebar_key(key) || matches!(key, Key::DismissFiles | Key::Splitter)
}

fn overflow_focus(view: &View<'_>, focused: Option<Key>, reverse: bool) -> Key {
    let keys = std::iter::once(Key::Dismiss)
        .chain(view.rows().iter().map(|row| Key::Row(row.id)))
        .collect::<Vec<_>>();
    cycle_focus(&keys, focused, reverse)
}

fn cycle_focus(keys: &[Key], focused: Option<Key>, reverse: bool) -> Key {
    let current = keys.iter().position(|key| Some(*key) == focused);
    let index = if reverse {
        current
            .and_then(|i| i.checked_sub(1))
            .unwrap_or(keys.len() - 1)
    } else {
        current.map_or(0, |i| (i + 1) % keys.len())
    };
    keys[index]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Press {
    epoch: usize,
    key: Key,
    button: Option<KeyboardButton>,
}

/// The header buttons that can fold away in the current window.
#[derive(Clone, Copy)]
struct HeaderShown {
    space: bool,
    plus: bool,
    file: bool,
}

impl HeaderShown {
    /// The control that still offers what a folded button did.
    fn stand_in(self, key: Key) -> Option<Key> {
        match key {
            Key::Space if !self.space => Some(Key::Files),
            Key::Plus if !self.plus => Some(Key::More),
            Key::File if !self.file => Some(Key::More),
            _ => None,
        }
    }
}

pub(crate) struct Workspace {
    documents: Collection,
    files: Panel,
    files_open: bool,
    /// Whether Files fills the window when nothing needs the document.
    files_full: bool,
    /// Whether it does so in this window now.
    full: bool,
    /// Whether this window is too narrow for a dock.
    narrow: bool,
    file_state: FilesState,
    panel_resize: Option<Resize>,
    search: Search,
    editor_bounds: Option<panels::Bounds>,
    header: HeaderShown,
    sample: Option<Sample>,
    overflow: bool,
    epoch: usize,
    drag_epoch: usize,
    focus: HashMap<Key, FocusHandle>,
    preferred: Key,
    pending: Option<Destination>,
    scroll: ScrollHandle,
    invoking: Option<Key>,
    sample_commands: bool,
    sample_scroll: ScrollHandle,
    press: Option<Press>,
    last_reveal: Option<Reveal>,
    warning_result_reveal: Option<Key>,
    geometry: Option<(Size<Pixels>, f32, Caption)>,
    recovery_open: bool,
    controls_return: bool,
    // Each copy remembers the launcher that still holds its draft.
    retained_draft_sources: HashMap<DocumentId, usize>,
}

fn row_keys(id: DocumentId) -> [Key; 3] {
    [Key::Tab(id), Key::TabClose(id), Key::Row(id)]
}

fn row_key_id(key: Key) -> Option<DocumentId> {
    match key {
        Key::Tab(id) | Key::TabClose(id) | Key::Row(id) => Some(id),
        _ => None,
    }
}

impl Workspace {
    fn shows_document_find(&self, passive: bool) -> bool {
        !passive || self.search.id == self.documents.view().active()
    }

    fn reveal_row(&mut self, focused: Option<Key>, results_visible: bool) -> Option<Key> {
        let warning_match = self.warning_result_reveal.take();
        if self.documents.view().close_confirmation().is_some() {
            return None;
        }
        focused
            .filter(|key| {
                matches!(
                    key,
                    Key::Row(_) | Key::Tree | Key::Find(FindControl::Hit(_))
                )
            })
            .or(warning_match.filter(|_| results_visible))
    }

    pub(crate) fn new(cx: &Context<Host>) -> Self {
        let documents = Collection::new(Sample::Many);
        let rows = documents.view();
        let keys = rows
            .rows()
            .iter()
            .flat_map(|row| {
                row_keys(row.id)
                    .into_iter()
                    .chain(sidebar::document_keys(row.id))
            })
            .chain([
                Key::Sample(Sample::Single),
                Key::Sample(Sample::Many),
                Key::Large,
                Key::LargePresentation,
                Key::Overflow,
                Key::Dismiss,
                Key::Space,
                Key::Plus,
                Key::File,
                Key::More,
                Key::NewNote,
                Key::OpenFile,
                Key::Cancel,
                Key::Discard,
                Key::Files,
                Key::DismissFiles,
                Key::Full,
                Key::FilesClear,
                Key::FilesRetry,
                Key::Tree,
                Key::GitPanel,
                Key::Git(library::git::Action::StageAll),
                Key::Git(library::git::Action::UnstageAll),
                Key::Git(library::git::Action::Commit),
                Key::Reconnect,
                Key::ChoiceCancel,
                Key::Recovery,
                Key::ReturnToControls,
                Key::FilesScenario(false),
                Key::FilesScenario(true),
                Key::ContextDismiss,
                Key::FileClose,
                Key::Splitter,
                Key::SampleCommands,
                Key::QuitSample,
                Key::FailCheckpoint,
                Key::RetryCheckpoint,
            ])
            .chain(
                [
                    library::Command::Open,
                    library::Command::TogglePin,
                    library::Command::FileOptions,
                    library::Command::Close,
                ]
                .map(Key::Context),
            )
            .chain(HeaderItem::all().map(Key::Item))
            .chain((0..finder::copy::HEADING_LIMIT).map(Key::Heading))
            .chain(reading::Control::ALL.map(Key::ReadingCommand))
            .chain(finder::controls());
        let focus = keys
            .map(|key| (key, cx.focus_handle().tab_stop(true)))
            .collect();
        Self::with_focus(focus)
    }

    fn with_focus(focus: HashMap<Key, FocusHandle>) -> Self {
        Self {
            documents: Collection::new(Sample::Single),
            files: Panel::default(),
            files_open: false,
            files_full: false,
            full: false,
            narrow: false,
            file_state: FilesState::default(),
            panel_resize: None,
            search: Search::new(),
            editor_bounds: None,
            header: HeaderShown {
                space: true,
                plus: true,
                file: true,
            },
            sample: Some(Sample::Single),
            overflow: false,
            epoch: 0,
            drag_epoch: 0,
            focus,
            preferred: Key::Sample(Sample::Single),
            pending: None,
            scroll: ScrollHandle::new(),
            invoking: None,
            sample_commands: false,
            sample_scroll: ScrollHandle::new(),
            press: None,
            last_reveal: None,
            warning_result_reveal: None,
            geometry: None,
            recovery_open: false,
            controls_return: false,
            retained_draft_sources: HashMap::new(),
        }
    }

    pub(super) fn for_recovery(cx: &Context<Host>) -> Self {
        let mut scene = Self::new(cx);
        scene.sample = Some(Sample::Many);
        scene.documents = Collection::new(Sample::Many);
        scene.preferred = Key::ReturnToControls;
        scene.controls_return = true;
        scene
    }

    pub(super) fn restore_draft(
        &mut self,
        source: usize,
        example: &mut Example,
        decision: &RecoveryDecision,
    ) -> Option<Focus> {
        let focus = self.documents.restore_copy(example, decision)?;
        if let Focus::Row(id) = focus {
            self.retained_draft_sources.insert(id, source);
        }
        let done = example
            .view()
            .expect("restored decision")
            .choices
            .into_iter()
            .find(|choice| choice.decision.id() == pell_views::patterns::Action::Done)
            .expect("restored Done choice");
        assert!(
            example.activate(&done.decision),
            "fresh restored Done choice"
        );
        self.invalidate_file_targets();
        Some(focus)
    }

    pub(super) fn activate_recovery_choice(
        &mut self,
        source: usize,
        example: &mut Example,
        decision: &RecoveryDecision,
    ) -> bool {
        if !example.activate(decision) {
            return false;
        }
        if let RecoveryAction::ConfirmDiscard(draft) = decision.id() {
            for row in self.documents.view().rows() {
                if self.retained_draft_sources.get(&row.id) == Some(&source)
                    && row.recovery().is_some_and(|origin| origin.id == draft)
                {
                    self.retained_draft_sources.remove(&row.id);
                }
            }
        }
        true
    }

    fn restore_notice(&self, id: DocumentId) -> &'static str {
        if self.retained_draft_sources.contains_key(&id) {
            docs::RESTORE_NOTICE
        } else {
            library::en::UNSAVED_COPY
        }
    }

    /// How a window this wide shows Files, the results and the document.
    fn shown(&self, client: f32) -> Shown {
        let hidden = self.search.hidden && !files::docks(client);
        Shown::new(
            client,
            self.files.preferred,
            Asked {
                files: self.files_open,
                full: self.files_full,
                find: self.search.finding(),
                results: self.search.across() && !hidden,
            },
        )
    }

    /// Returns whether different controls are on screen.
    fn show(&mut self, shown: Shown, client: f32) -> bool {
        let next = (shown.files, shown.results, shown.full);
        let before = (self.files.mode, self.search.results, self.full);
        (self.files.mode, self.search.results, self.full) = next;
        self.narrow = !files::docks(client);
        next != before
    }

    /// Whether Files keeps input from the document it covers.
    fn covers_document(&self) -> bool {
        self.full || self.files.mode == PanelMode::Sheet
    }

    fn begin_recovery(&mut self) {
        self.recovery_open = true;
        self.sample_commands = false;
        self.epoch += 1;
        self.file_state.library.retain_focus();
        self.file_state.library.retarget();
    }

    pub(super) fn finish_recovery(
        &mut self,
        copy: Option<DocumentId>,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) {
        self.end_recovery(copy);
        self.sync_files_field(window, cx);
        self.bind_finder(false, window, cx);
        self.sync_row_focus(cx);
    }

    fn end_recovery(&mut self, copy: Option<DocumentId>) {
        self.recovery_open = false;
        self.epoch += 1;
        self.file_state.library.retain_focus();
        self.resume_file_opens();
        if let Some(id) = copy {
            if self.files.mode == PanelMode::Sheet {
                self.files_open = false;
            }
            self.files_full = false;
            self.overflow = false;
            self.pending = Some(Destination::Document(Focus::Row(id), Key::Tab(id)));
        } else {
            self.pending = Some(Destination::Control(Key::SampleCommands));
        }
    }

    fn sync_row_focus(&mut self, cx: &Context<Host>) {
        let view = self.documents.view();
        let held = view.held();
        self.focus.retain(|key, _| {
            // A copy or new note keeps its handles while any space holds it.
            row_key_id(*key).is_none_or(|id| !id.temporary() || held.contains(&id))
        });
        for row in view.rows() {
            for key in row_keys(row.id) {
                self.focus
                    .entry(key)
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
        }
        if !self.focus.contains_key(&self.preferred) {
            self.preferred = if self.controls_return {
                Key::ReturnToControls
            } else {
                Key::Sample(self.sample.unwrap_or(Sample::Single))
            };
        }
    }

    pub(crate) fn default_focus(&self) -> &FocusHandle {
        &self.focus[&self.preferred]
    }

    #[cfg(windows)]
    pub(crate) fn has_control_focus(&self, window: &Window) -> bool {
        self.focused_key(window)
            .is_some_and(|key| !matches!(key, Key::Find(FindControl::Query | FindControl::Reading)))
    }

    pub(crate) fn interrupt_drag(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.press = None;
        self.panel_resize = None;
        self.drag_epoch += 1;
        cx.stop_active_drag(window);
    }

    pub(crate) fn clear_press(&mut self) {
        self.press = None;
        // Tab traversal and other input supersede the delayed open's focus intent.
        self.file_state.library.retain_focus();
    }

    fn focused_key(&self, window: &Window) -> Option<Key> {
        self.focus
            .iter()
            .find_map(|(&key, focus)| focus.is_focused(window).then_some(key))
    }

    fn accepts(&self, epoch: usize, key: Key) -> bool {
        if epoch != self.epoch || self.recovery_open {
            return false;
        }
        let view = self.documents.view();
        let confirming = view.close_confirmation().is_some();
        if self.file_state.popup.is_some() && !confirming {
            return key == Key::ContextDismiss || self.file_popup_keys().contains(&key);
        }
        if self.sample_commands {
            return self.sample_command_keys().any(|command| command == key);
        }
        if self.full && !confirming && covered_key(key) {
            return false;
        }
        if key == Key::ReturnToControls {
            return self.controls_return
                && !confirming
                && !self.overflow
                && self.files.mode != PanelMode::Sheet;
        }
        if key == Key::Space {
            // Without room in the header, the button moves into the sheet.
            return !confirming
                && !self.overflow
                && match self.files.mode {
                    PanelMode::Sheet => !self.header.space,
                    _ => self.header.space,
                };
        }
        if key == Key::RetryCheckpoint {
            return !self.overflow && view.checkpoint_warning().is_some();
        }
        if key == Key::SampleCommands {
            // Another space can hold edits while this one is empty.
            return !confirming
                && !self.overflow
                && self.sample.is_some()
                && self.files.mode != PanelMode::Sheet;
        }
        if let Key::Find(control) = key {
            return !self.overflow
                && !confirming
                && self.files.mode != PanelMode::Sheet
                && self.search.accepts(control);
        }
        if sidebar_key(key) {
            return !confirming
                && !self.overflow
                && self.files.mode != PanelMode::Closed
                && self.file_key_visible(key);
        }
        surface_accepts(
            confirming,
            self.overflow,
            self.files.mode,
            view.rows().is_empty(),
            key,
        )
    }

    pub(crate) fn traverse_overflow(
        &self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) -> bool {
        let view = self.documents.view();
        if let Some(keys) = self.foreground_focus_keys(&view) {
            let key = cycle_focus(&keys, self.focused_key(window), reverse);
            if self.sample_commands
                && let Some(index) = keys.iter().position(|&item| item == key)
            {
                self.sample_scroll.scroll_to_item(index);
            }
            self.scroll_file_popup(key);
            window.focus(&self.focus[&key], cx);
            return true;
        }
        let key = if self.overflow {
            overflow_focus(&view, self.focused_key(window), reverse)
        } else if self.files.mode == PanelMode::Sheet {
            cycle_focus(&self.files_sheet_keys(), self.focused_key(window), reverse)
        } else {
            return false;
        };
        let Some(focus) = self.focus.get(&key) else {
            return false;
        };
        window.focus(focus, cx);
        true
    }

    fn change(&mut self, action: Action, origin: Key) -> bool {
        let changes_collection = matches!(
            &action,
            Action::Decide(_) | Action::Checkpoint(_) | Action::Switch(_, Some(_))
        );
        let retains_open_intent = matches!(&action, Action::Files(_));
        match action {
            Action::Files(command) => {
                if !self.change_files(command, origin) {
                    return false;
                }
            }
            Action::Decide(decision) => {
                let invoker = self.invoking;
                let Some(focus) = self.documents.activate_with_focus(decision) else {
                    return false;
                };
                if origin == Key::QuitSample {
                    self.sample_commands = false;
                }
                if focus == Focus::CancelClose && invoker.is_none() {
                    self.invoking = Some(origin);
                }
                if focus != Focus::CancelClose {
                    self.invoking = None;
                }
                let origin = if matches!(origin, Key::Cancel | Key::Discard) {
                    invoker.unwrap_or(origin)
                } else {
                    origin
                };
                if origin == Key::QuitSample && matches!(focus, Focus::Row(_)) {
                    self.pending = Some(Destination::Control(self.sample_return()));
                } else if origin == Key::Files
                    && matches!(focus, Focus::Row(_))
                    && matches!(invoker, Some(Key::Files))
                {
                    self.pending = Some(Destination::Control(Key::Files));
                } else {
                    self.pending = Some(Destination::Document(focus, origin));
                }
            }
            Action::Checkpoint(decision) => {
                let Some(focus) = self.documents.activate_with_focus(decision) else {
                    return false;
                };
                if origin == Key::FailCheckpoint
                    && let Some(index) = self.search.current()
                    && let Some(hit) = self.search.view().hits().find(|hit| hit.current)
                {
                    let end = hit.range.end;
                    self.search.reading.reveal(end);
                    self.warning_result_reveal = Some(FindControl::Hit(index).into());
                }
                self.sample_commands = false;
                self.pending = Some(match focus {
                    Focus::CancelClose => Destination::Control(Key::Cancel),
                    Focus::Empty => Destination::Document(focus, origin),
                    Focus::Row(_) => Destination::Control(self.sample_return()),
                });
            }
            Action::OpenSampleCommands => {
                self.sample_commands = true;
                self.sample_scroll.set_offset(gpui::point(px(0.), px(0.)));
                // The trigger comes first.
                let first = self.sample_command_keys().nth(1);
                self.pending = first.map(Destination::Control);
            }
            Action::DismissSampleCommands => {
                self.sample_commands = false;
                self.pending = Some(Destination::Control(Key::SampleCommands));
            }
            Action::Switch(id, decision) => {
                let focus = if let Some(decision) = decision {
                    let Some(focus) = self.documents.activate_with_focus(decision) else {
                        return false;
                    };
                    focus
                } else {
                    Focus::Row(id)
                };
                self.files_full = false;
                let origin = if self.overflow { Key::Overflow } else { origin };
                self.pending = Some(Destination::Document(focus, origin));
                self.overflow = false;
            }
            Action::Sample(sample) => {
                self.sample = Some(sample);
                self.reset();
                self.preferred = Key::Sample(sample);
            }
            Action::Large => {
                self.sample = None;
                self.files_open = false;
                self.reset();
                self.preferred = Key::Large;
            }
            Action::OpenOverflow => {
                self.overflow = true;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
                self.pending = self
                    .documents
                    .view()
                    .active()
                    .map(|id| Destination::Document(Focus::Row(id), Key::Dismiss));
            }
            Action::DismissOverflow => {
                self.overflow = false;
                self.pending = Some(Destination::AfterOverflow);
            }
            Action::OpenFiles => {
                self.show_files();
                self.pending = Some(Destination::Files);
            }
            Action::ToggleFull => {
                let full = !self.full;
                self.close_find();
                self.files_open = true;
                self.files_full = full;
                self.pending = Some(Destination::Control(Key::Full));
            }
            Action::ToggleMatches => {
                self.search.list = self.search.hide_results() || !self.search.list;
                self.pending = Some(Destination::Find(FindControl::List));
            }
            Action::Markers(row) => {
                if !self.open_markers(row) {
                    return false;
                }
            }
            Action::ShowResults => {
                self.search.hidden = false;
                self.pending = Some(Destination::Find(FindControl::Results));
            }
            Action::DismissFiles => {
                self.files_open = false;
                self.files_full = false;
                self.pending = Some(Destination::AfterFiles);
            }
            Action::Find(_)
            | Action::Match { .. }
            | Action::LargePresentation
            | Action::LargeSearch(_)
            | Action::Reading(_)
            | Action::OpenRecovery
            | Action::ReturnToControls => {
                unreachable!("Find and presentation actions have their own effects")
            }
        }
        if changes_collection {
            let view = self.documents.view();
            let held = view.held();
            self.retained_draft_sources
                .retain(|id, _| held.contains(id));
            // A quit can review other spaces. Files stays put until it is decided.
            if view.close_confirmation().is_none() {
                let space = view.space();
                self.browse_space(space);
            }
            self.invalidate_file_targets();
        }
        if !retains_open_intent {
            self.file_state.library.retain_focus();
            self.file_state.library.retarget();
        }
        self.epoch += 1;
        true
    }

    fn reset(&mut self) {
        self.retained_draft_sources.clear();
        self.documents.reset(self.sample.unwrap_or(Sample::Single));
        self.file_state.reset_library();
        self.invalidate_file_targets();
        self.files_full = false;
        self.overflow = false;
        self.invoking = None;
        self.sample_commands = false;
        self.warning_result_reveal = None;
    }

    fn resolve_focus(&mut self, strip: &Strip, window: &Window) -> Option<Key> {
        let view = self.documents.view();
        if let Some(target) = self.pending.take() {
            let (target, origin) = match target {
                Destination::Document(target, origin) => (target, origin),
                Destination::Find(key) => {
                    if self.covers_document() {
                        return Some(self.files_focus());
                    }
                    return Some(self.search.find_focus(key).into());
                }
                Destination::AfterOverflow => {
                    if self.files.mode == PanelMode::Sheet {
                        return Some(self.files_focus());
                    }
                    return overflow_return(&view, &strip.header.document.tabs);
                }
                Destination::AfterFiles => return Some(Key::Files),
                Destination::Files => return Some(self.files_focus()),
                Destination::Control(key) => {
                    let key = self.stand_in(key).unwrap_or(key);
                    if let Key::Tab(id) = key
                        && !strip.contains(view.rows(), id)
                    {
                        return overflow_return(&view, &strip.header.document.tabs);
                    }
                    return Some(
                        if self.accepts(self.epoch, key) && self.file_key_visible(key) {
                            key
                        } else if self.files.mode != PanelMode::Closed {
                            self.files_focus()
                        } else {
                            Key::SampleCommands
                        },
                    );
                }
            };
            let key = match target {
                Focus::CancelClose => Key::Cancel,
                Focus::Empty => {
                    self.overflow = false;
                    if self.covers_document() {
                        self.files_focus()
                    } else {
                        Key::NewNote
                    }
                }
                Focus::Row(id) => resolve_document_row(
                    &view,
                    id,
                    origin,
                    self.files.mode,
                    &mut self.overflow,
                    strip.contains(view.rows(), id),
                ),
            };
            return Some(if self.file_key_visible(key) {
                key
            } else {
                self.files_focus()
            });
        }
        if view.close_confirmation().is_some()
            || self.sample_commands
            || self.file_state.popup.is_some()
        {
            return None;
        }
        if self.overflow {
            return match self.focused_key(window) {
                Some(Key::Dismiss | Key::Row(_)) => None,
                _ => view.active().map(Key::Row),
            };
        }
        // Find closed, moved on to another list or gave its place to Files.
        if let Some(key @ Key::Find(control)) = self.focused_key(window)
            && !self.accepts(self.epoch, key)
        {
            return Some(if self.covers_document() {
                self.files_focus()
            } else if control.on_ruler() {
                self.search.find_focus(control).into()
            } else if self.search.accepts(FindControl::Query) {
                FindControl::Query.into()
            } else if control == FindControl::Reading {
                Key::SampleCommands
            } else {
                FindControl::Open.into()
            });
        }
        if self.files.mode == PanelMode::Closed
            && self.focused_key(window).is_some_and(files_panel_key)
        {
            return Some(Key::Files);
        }
        if let Some(key) = self
            .focused_key(window)
            .and_then(|key| self.hidden_dock_focus(key))
        {
            return Some(key);
        }
        if self.covers_document()
            && !self
                .focused_key(window)
                .is_some_and(|key| self.accepts(self.epoch, key))
        {
            return Some(self.files_focus());
        }
        // A resize can fold a header button away or retire the focused tab.
        if let Some(key) = self.focused_key(window).and_then(|key| self.stand_in(key)) {
            return Some(key);
        }
        match self.focused_key(window)? {
            Key::Tab(id) | Key::TabClose(id) if !strip.contains(view.rows(), id) => {
                overflow_return(&view, &strip.header.document.tabs)
            }
            Key::Overflow if !strip.overflow() => {
                overflow_return(&view, &strip.header.document.tabs)
            }
            _ => None,
        }
    }

    /// Another control for a header button that folded away.
    fn stand_in(&self, key: Key) -> Option<Key> {
        if key == Key::Space && self.files.mode == PanelMode::Sheet {
            return None;
        }
        self.header.stand_in(key)
    }
}

fn resolve_document_row(
    view: &View<'_>,
    id: DocumentId,
    origin: Key,
    files: PanelMode,
    overflow: &mut bool,
    tab_visible: bool,
) -> Key {
    let single = view.rows().len() == 1;
    if single {
        *overflow = false;
    }
    if !*overflow
        && (files == PanelMode::Sheet || (files == PanelMode::Dock && origin == Key::Tree))
    {
        return Key::Tree;
    }
    if !tab_visible && !single && files != PanelMode::Sheet {
        *overflow = true;
    }
    if *overflow {
        return Key::Row(id);
    }
    match origin {
        Key::TabClose(target) if target == id && view.active() == Some(id) => Key::TabClose(id),
        _ => Key::Tab(id),
    }
}

/// The control that takes focus back from the list of open tabs.
fn overflow_return(view: &View<'_>, fit: &pell_design::placement::tabs::Fit) -> Option<Key> {
    use pell_design::placement::tabs::Fit;
    Some(match fit {
        // Tabs hide only when this space has none, which shows the empty page.
        Fit::Hidden => Key::NewNote,
        Fit::OverflowOnly | Fit::Visible { overflow: true, .. } => Key::Overflow,
        Fit::Visible {
            overflow: false, ..
        } => Key::Tab(view.active()?),
    })
}

fn client_start(caption: Caption, chrome: Chrome) -> Pixels {
    if caption == Caption::System {
        px(0.)
    } else {
        chrome.depth.max(px(TOP + GROUP))
    }
}

fn workspace_content() -> Stateful<Div> {
    div().id("workspace-content").size_full()
}

fn display_scroll(live: &ScrollHandle, passive: bool) -> ScrollHandle {
    if passive {
        // Layout can clamp the preview without moving the live scroller.
        let preview = ScrollHandle::new();
        preview.set_offset(live.offset());
        preview
    } else {
        live.clone()
    }
}

fn footer_width(
    inset: Pixels,
    labels: &[&str],
    icons: f32,
    commands: bool,
    measure: impl Fn(&str) -> Pixels,
) -> Pixels {
    let padding = px(2. * (controls::BUTTON_PADDING + 2.));
    let buttons: Pixels = labels
        .iter()
        .map(|label| (measure(label) + padding).max(px(pell_design::CONTROL_HEIGHT)))
        .sum();
    buttons
        + px(icons)
        + 2. * inset
        + px(controls::BUTTON_GAP * (labels.len() + usize::from(commands) - 1) as f32)
        + if commands { px(26.) } else { px(0.) }
}

#[test]
fn sample_labels_shorten_before_they_reach_back() {
    let measure = |label: &str| px(8. * label.len() as f32);
    let back = footer_width(px(4.), &["Back"], controls::LABEL_ICON, false, measure);
    let full = ["One document", "Many documents", "Large"];
    let full = footer_width(px(4.), &full, 0., true, measure);
    let short = footer_width(px(4.), &["One", "Many", "Large"], 0., true, measure);
    // The narrowest docked page needs the short names. A wide one does not.
    let room = |pane: f32| px(pane - 10. - 4. - large::FOOTER_GAP) - back;
    assert!(full > room(panels::MIN_EDITOR_WIDTH));
    assert!(short <= room(panels::MIN_EDITOR_WIDTH));
    assert!(full <= room(1080.));
}

fn passive_wheel_shield() -> Stateful<Div> {
    // A scroll listener alone leaves caption buttons and drag hitboxes in charge of presses.
    div()
        .id("workspace-passive-wheel-shield")
        .absolute()
        .inset_0()
        .size_full()
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

#[test]
fn passive_wheel_shield_fills_the_client_without_changing_caption_clearance() {
    let mut shield = passive_wheel_shield();
    let full = Some(gpui::Length::Definite(gpui::relative(1.)));
    assert_eq!(shield.style().size.width, full);
    assert_eq!(shield.style().size.height, full);
    assert_eq!(shield.style().position, Some(gpui::Position::Absolute));
    let caption = Caption::Overlay {
        right: px(140.),
        height: px(30.),
    };
    assert_eq!(
        client_start(caption, Chrome::layout(caption, px(430.))),
        px(TOP + GROUP)
    );
}

#[test]
fn workspace_content_fills_the_client_after_mounting_the_absolute_viewport() {
    let mut content = viewport::mount(workspace_content(), div().absolute().inset_0());
    let full = Some(gpui::Length::Definite(gpui::relative(1.)));
    assert_eq!(content.style().size.width, full);
    assert_eq!(content.style().size.height, full);
}

impl Host {
    fn workspace_action(
        &mut self,
        epoch: usize,
        origin: Key,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.showing_workspace() {
            return;
        }
        let Some(scene) = self
            .workspace
            .as_mut()
            .filter(|scene| scene.accepts(epoch, origin))
        else {
            return;
        };
        let found = match &action {
            Action::Find(intent) => scene.activate_find(origin, intent.clone()),
            Action::Match { index, wrapped } => {
                let effect = scene.open_match(origin, *index);
                scene.sync_row_focus(cx);
                effect.map(|effect| finder::copy::Effect {
                    wrapped: *wrapped,
                    ..effect
                })
            }
            _ => None,
        };
        if matches!(action, Action::Find(_) | Action::Match { .. }) {
            let Some(effect) = found else {
                return;
            };
            scene.file_state.library.retain_focus();
            scene.file_state.library.retarget();
            if matches!(origin, Key::Heading(_)) {
                scene.sync_row_focus(cx);
            }
            scene.finish_find(effect, window, cx);
            if origin == Key::Find(FindControl::Back)
                && scene.search.large.is_none()
                && let Some(offset) = effect.reveal
            {
                scene.search.reading.restore_back(offset);
            }
            if matches!(
                origin,
                Key::Heading(_) | Key::Find(FindControl::Ruler | FindControl::SectionHeading)
            ) && let Some(offset) = effect.reveal
            {
                scene.search.reading.reveal_top(offset);
            }
            scene.epoch += 1;
            scene.interrupt_drag(window, cx);
            cx.notify();
            return;
        }
        match action {
            Action::OpenRecovery => {
                scene.begin_recovery();
                scene.interrupt_drag(window, cx);
                self.open_workspace_recovery(window, cx);
                return;
            }
            Action::ReturnToControls => {
                scene.epoch += 1;
                scene.file_state.library.retain_focus();
                scene.file_state.library.retarget();
                scene.interrupt_drag(window, cx);
                self.return_to_controls(window, cx);
                return;
            }
            Action::Reading(command) => {
                let editing = matches!(
                    command,
                    reading::Command::Edit(_) | reading::Command::Undo(_)
                );
                let Some(mut effect) = scene.search.change_reading(command) else {
                    return;
                };
                scene.file_state.library.retain_focus();
                scene.sample_commands = false;
                if editing {
                    if scene.search.id == Some(DocumentId::HarborNotes) {
                        scene
                            .documents
                            .update_harbor_modified(scene.search.view().text());
                    }
                    scene.invalidate_file_targets();
                    scene.warning_result_reveal = None;
                    scene.retire_find_field(window, cx);
                    effect.focus = match scene.search.view().surface() {
                        finder::copy::Surface::Closed => None,
                        finder::copy::Surface::Quick => Some(finder::copy::Focus::QuickQuery),
                        finder::copy::Surface::Results => Some(finder::copy::Focus::ResultsQuery),
                    };
                }
                scene.finish_find(effect, window, cx);
                if scene.pending.is_none() {
                    scene.pending = Some(Destination::Control(Key::SampleCommands));
                }
                scene.epoch += 1;
                scene.interrupt_drag(window, cx);
                cx.notify();
                return;
            }
            Action::LargePresentation => {
                scene.search.toggle_raw();
                scene.epoch += 1;
                scene.clear_press();
                cx.notify();
                return;
            }
            Action::LargeSearch(phase) => {
                if scene.search.toggle_search(phase) {
                    scene.search.update_large_task(window, cx);
                    scene.epoch += 1;
                    scene.clear_press();
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let reset = matches!(&action, Action::Sample(_) | Action::Large);
        let quit_cancel = origin == Key::Cancel && scene.invoking == Some(Key::QuitSample);
        if !scene.change(action, origin) {
            return;
        }
        scene.resume_file_opens();
        scene.sync_row_focus(cx);
        let find = (quit_cancel && scene.search.id != scene.documents.view().active())
            .then(|| scene.search.open_query())
            .flatten();
        scene.bind_finder(reset, window, cx);
        if let Some((surface, query)) = find
            && let Some(effect) = scene.search.restore_query(surface, &query)
        {
            scene.finish_find(effect, window, cx);
        }
        scene.sync_files_field(window, cx);
        scene.schedule_files_work(window, cx);
        scene.interrupt_drag(window, cx);
        // Pending document destinations are resolved against the next tab fit.
        if scene.pending.is_none() {
            window.focus(scene.default_focus(), cx);
        }
        cx.notify();
    }

    pub(crate) fn gallery_workspace(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Option<Stateful<Div>>) {
        let caption = if window.is_fullscreen() {
            Caption::System
        } else {
            self.caption
        };
        let client_width = window.viewport_size().width;
        let chrome = Chrome::layout(caption, client_width);
        let edge = chrome.edge;
        let client_start = client_start(caption, chrome);
        let top = px(TOP);
        let scene = self.workspace.as_mut().expect("workspace scene");
        scene.bind_finder(false, window, cx);
        let shown = scene.shown(client_width.into());
        let editor = shown.editor;
        let reflow = scene.editor_bounds.replace(editor) != Some(editor);
        let mut reading = workspace::reading(client_width.into(), editor.width());
        let zoom = scene.search.view().reading_state().zoom().factor();
        reading.text *= zoom;
        reading.title *= zoom;
        let menu_top = px(TOP + GROUP + 2.);
        let guide = px(reading.top);
        let changed_panels = scene.show(shown, client_width.into());
        let geometry = Some((window.viewport_size(), window.scale_factor(), caption));
        let changed_geometry = std::mem::replace(&mut scene.geometry, geometry) != geometry;
        scene.search.place_text(reflow || changed_geometry);
        if changed_panels || changed_geometry {
            scene.epoch += 1;
            scene.interrupt_drag(window, cx);
        }
        let editor_left = px(editor.start);
        let editor_right = client_width - px(editor.end);
        let strip = Strip::measure(
            &scene.documents.view(),
            chrome,
            editor,
            shown.docked,
            window,
        );
        scene.header = HeaderShown {
            space: strip.header.space.is_some(),
            plus: strip.header.document.plus.is_some(),
            file: strip.header.document.file.is_some(),
        };
        let warning_band = scene.warning_band();
        let results_open = shown.results != PanelMode::Closed;
        // What the backup warning leaves of the window.
        let above_warning = window.viewport_size().height - warning_band;
        let frame = (shown.files != PanelMode::Closed || shown.docked.is_some()).then(|| {
            sidebar::Frame::new(
                (client_width.into(), above_warning.into()),
                chrome.depth.into(),
                sidebar::Width {
                    saved: scene.files.preferred,
                    docked: shown.docked,
                    full: shown.full,
                },
                !scene.file_state.tree.filter().is_empty(),
                scene.file_state.git_height(),
                client_width <= px(COMPACT_WIDTH),
            )
        });
        // Results in a dock take the bounds that Files has there.
        let results_dock = frame
            .as_ref()
            .filter(|_| shown.results == PanelMode::Dock)
            .map(|frame| frame.place.panel);
        let sidebar = frame.filter(|_| shown.files != PanelMode::Closed);
        scene.file_state.git_full = sidebar.as_ref().is_some_and(|frame| frame.full);
        // Beside the text, between the Find row and the footer.
        let row_end = scene
            .search
            .finding()
            .then(|| finder::find_bottom(p, &scene.search));
        let ruler_area = pell_design::placement::ruler::Bounds {
            left: editor.start,
            top: finder::rail_top(guide, row_end, scene.search.lists(), above_warning).into(),
            right: editor.end,
            bottom: large::reading_bottom(above_warning).into(),
        };
        let ruler = scene.search.fit_ruler(ruler_area);
        let focused = scene.focused_key(window);
        scene.settle_ruler(ruler.is_some(), focused);
        if let Some(key) = scene.resolve_focus(&strip, window) {
            scene.scroll_file_popup(key);
            scene.preferred = key;
            window.focus(scene.default_focus(), cx);
        }
        let bottom = px(60.) + warning_band;
        let height = (window.viewport_size().height - menu_top - bottom).max(px(0.));
        let width = (client_width - px(20.)).clamp(px(0.), px(304.));
        let header_dismiss = header_dismissal(scene.overflow, scene.files.mode);
        let contained = header_dismiss.is_some();
        // The full sidebar covers the document and leaves the header in reach.
        let covered = contained || shown.full;
        // The results sheet leaves the Find row and footer in reach.
        let reading_covered = covered || shown.results == PanelMode::Sheet;
        let revealed = scene
            .reveal_row(
                scene.focused_key(window),
                results_open || scene.search.lists(),
            )
            .map(|key| Reveal {
                key,
                width: if scene.overflow {
                    width
                } else {
                    px(if matches!(key, Key::Find(_)) {
                        client_width.into()
                    } else {
                        sidebar.as_ref().map_or(0., |frame| frame.place.panel.width)
                    })
                },
                height,
                scale: window.scale_factor(),
                epoch: scene.epoch,
            });
        let reveal = update_reveal(&mut scene.last_reveal, revealed);
        if reveal == Some(Key::Tree) {
            scene.reveal_tree_row();
        }
        let scene = self.workspace.as_ref().expect("workspace scene");
        let view = scene.documents.view();
        let confirmation = view.close_confirmation();
        let passive = confirmation.is_some();
        let application = application("workspace", p)
            .relative()
            .overflow_hidden()
            .when(!passive, |root| root.track_focus(&self.focus))
            .capture_any_mouse_down(cx.listener(|host, _: &gpui::MouseDownEvent, _, _| {
                if let Some(scene) = &mut host.workspace {
                    scene.file_state.library.retain_focus();
                }
            }))
            .when(passive, |root| {
                root.a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
            });
        let ui = Scene {
            scene,
            p,
            keyboard: self.tab_navigation && !passive,
            focused: scene.focused_key(window),
            cx,
            reveal,
            passive,
            menu_style: controls::MenuStyle::new(p, pell_platform::primary_pointer(window)),
        };
        let root = workspace_content().when(
            confirmation.is_none()
                && !scene.sample_commands
                && scene.file_state.popup.is_none()
                && warning_band > px(0.)
                && scene.files.mode == PanelMode::Sheet,
            |root| {
                root.role(Role::Dialog)
                    .aria_label(docs::FILES)
                    .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            },
        );
        let mut header = WorkspaceIslands::document(&strip.header.document, caption, client_width);
        // Large has no tabs or menus. Its text switch and search remain.
        let large_find = scene.sample.is_none().then(|| {
            let end = client_width - chrome.trailing;
            (
                end - chrome.button - px(2. * pell_design::ISLAND_INSET),
                end,
            )
        });
        if let Some(find) = large_find {
            let left = chrome.new_left();
            header.files = (left, left + px(large::HEADER_WIDTH));
            header.gap = None;
            header.tabs = Some(find);
        }
        self.islands.workspace = Some(if passive {
            WorkspaceIslands {
                files: (chrome.leading, chrome.leading),
                gap: None,
                tabs: None,
                ..header
            }
        } else {
            header
        });
        let active = view
            .rows()
            .iter()
            .copied()
            .find(|row| Some(row.id) == view.active());
        let show_find = ui.shows_document_find();
        let find_bottom = (scene.search.finding() && active.is_some() && show_find && !covered)
            .then(|| ui.find_bottom());
        let large_reading = scene.search.large.is_some();
        let reading_bottom = large::reading_bottom(above_warning);
        let reading_height = if large_reading {
            above_warning
        } else {
            reading_bottom.max(px(0.))
        };
        let end_clearance = if large_reading {
            reading::end_clearance(reading_height, reading_bottom)
        } else {
            px(0.)
        };
        let reading_top = if large_reading {
            px(0.)
        } else {
            guide.max(client_start + px(8.))
        };
        // Measured from the top of the scrolling text.
        let reveal_guide = if large_reading {
            large::reading_top(guide, find_bottom)
        } else {
            large::reading_top(reading_top, find_bottom) - reading_top
        };
        let unwrapped = !scene.search.wrap;
        let (pane_left, pane_right) = reading_insets(editor, &reading, unwrapped);
        let reveal_span = (!large_reading)
            .then(|| scene.search.reveal_span())
            .flatten();
        let raw = scene
            .search
            .large
            .as_ref()
            .and_then(|large| large.raw_layout(guide, find_bottom, reading_bottom));
        let mut paragraphs = Vec::new();
        let document = if scene.search.large.is_some() {
            ui.large_document(&mut paragraphs, raw.as_ref())
        } else if confirmation.is_some() && active.is_none() {
            div()
        } else {
            ui.document(active, &reading, &mut paragraphs)
        };
        let reading_focus = (active.is_some() && !reading_covered && confirmation.is_none())
            .then(|| &scene.focus[&FindControl::Reading.into()]);
        let page = reading_page(shown.results, unwrapped)
            .flex()
            .flex_col()
            .when(show_find, |page| {
                page.track_scroll(&display_scroll(&scene.search.reading.scroll, passive))
            })
            .when_some(reading_focus, |page, focus| {
                page.track_focus(focus)
                    .role(Role::Group)
                    .aria_label(finder::copy::READING)
            })
            .when(reading_covered || confirmation.is_some(), |page| {
                page.role(Role::Group)
                    .a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
            })
            .child(
                div()
                    .min_w(px(reading.width))
                    .when(scene.search.wrap, |content| content.w(px(reading.width)))
                    .ml(if unwrapped { px(0.) } else { px(reading.left) })
                    .flex_none()
                    .pt(raw
                        .as_ref()
                        .map_or(if large_reading { guide } else { px(0.) }, |raw| raw.top))
                    .child(document),
            )
            .child(div().h(end_clearance).flex_none());
        let frame = reading_frame(page)
            .left(pane_left)
            .right(pane_right)
            .top(reading_top)
            .bottom(window.viewport_size().height - reading_height.max(reading_top))
            .when_some(reading_focus.filter(|_| ui.keyboard), |frame, focus| {
                controls::keyboard_cue(frame, true, p, ButtonKind::Quiet, focus)
            });
        // The text clip leaves room for stationary controls. Keep the pane's
        // wheel target across the gutters and the gaps around those controls.
        let renderer = div()
            .absolute()
            .inset_0()
            .left(editor_left)
            .right(editor_right)
            .child(frame)
            .when(!large_reading && !passive && !reading_covered, |pane| {
                let scroll = scene.search.reading.scroll.clone();
                pane.on_scroll(move |event, window, _| {
                    if !scroll.bounds().contains(&event.position)
                        && reading::scroll_margin(
                            &scroll,
                            event.delta.pixel_delta(window.line_height()),
                            unwrapped,
                        )
                    {
                        window.refresh();
                    }
                })
            });
        let root = viewport::mount(root, renderer)
            .when(!passive, |root| {
                root.child(
                    scene
                        .search
                        .reading
                        .observe(
                            paragraphs,
                            reveal_guide,
                            !large_reading,
                            unwrapped,
                            reveal_span,
                            !large_reading,
                        )
                        .absolute()
                        .size(px(0.)),
                )
            })
            .capture_key_down(cx.listener(|host, event: &KeyDownEvent, window, cx| {
                if host
                    .workspace
                    .as_ref()
                    .is_some_and(|scene| scene.file_state.popup.is_some())
                {
                    return;
                }
                if event.keystroke.key != "escape" {
                    host.find_key(event, window, cx);
                    return;
                }
                let dragging = cx.has_active_drag();
                if let Some(scene) = &mut host.workspace
                    && (dragging
                        || scene
                            .press
                            .is_some_and(|press| matches!(press.key, Key::Tab(_))))
                {
                    scene.interrupt_drag(window, cx);
                    cx.notify();
                }
                if dragging {
                    window.prevent_default();
                    cx.stop_propagation();
                } else {
                    host.find_key(event, window, cx);
                }
            }));
        let clearance = edge.max(px(10.));
        let root = root.when(!covered, |root| {
            let back = show_find.then(|| ui.back()).flatten();
            let inset = px(crate::surfaces::recipe(
                p,
                pell_design::appearance::SurfaceRole::Island,
            )
            .geometry
            .inset);
            let measure = |label: &str| {
                px(modal::filename::measure_at(
                    window,
                    label,
                    pell_design::LABEL_SIZE,
                    true,
                ))
            };
            let back_width = back.as_ref().map_or(px(0.), |_| {
                footer_width(
                    inset,
                    &[finder::copy::BACK_SHORT],
                    controls::LABEL_ICON,
                    false,
                    measure,
                ) + px(large::FOOTER_GAP)
            });
            let sample_labels = [
                Sample::Single.label(),
                Sample::Many.label(),
                finder::copy::progress::SAMPLE,
            ];
            let compact_samples = footer_width(
                inset,
                &sample_labels,
                0.,
                ui.shows_sample_trigger(),
                measure,
            ) > px(editor.width()) - clearance - edge - back_width;
            let bottom = px(large::FOOTER_INSET) + warning_band;
            root.child(
                div()
                    .id("workspace-footer")
                    .absolute()
                    .left(editor_left + clearance)
                    .right(editor_right + edge)
                    .bottom(bottom)
                    .flex()
                    .items_center()
                    .gap(px(large::FOOTER_GAP))
                    .children(back.map(|back| island(p).flex_none().flex_nowrap().child(back)))
                    .child(
                        div()
                            .id("workspace-samples")
                            .ml_auto()
                            .flex_none()
                            .child(ui.samples(compact_samples)),
                    ),
            )
            .when(active.is_some() && show_find && !reading_covered, |root| {
                if let Some(ruler) = &ruler {
                    return root.child(ui.ruler(ruler));
                }
                root.child(
                    ui.position_markers()
                        .absolute()
                        .right(editor_right + px(15.))
                        .top(px(ruler_area.top))
                        .bottom(px(90.) + warning_band)
                        .w(px(16.)),
                )
            })
            .when(find_bottom.is_some(), |root| {
                root.child(
                    ui.find_row(editor.width(), above_warning)
                        .right(editor_right + clearance),
                )
            })
            .when_some(ruler.as_ref().filter(|_| show_find), |root, ruler| {
                root.children(ui.ruler_card(ruler, ruler_area))
                    .children(ui.section_markers(ruler, ruler_area))
            })
        });
        let results = ui
            .results_area(
                results_dock,
                (client_width.into(), above_warning.into()),
                clearance.into(),
            )
            .filter(|_| !scene.overflow);
        let root = root.children(results.map(|area| ui.results_panel(area)));
        let root = if scene.overflow {
            let left = px(pell_design::placement::shell::menu_left(
                strip.overflow_left(),
                width.into(),
                client_width.into(),
            ));
            ui.with_escape(
                root.child(ui.popup_backdrop(client_start, Key::Dismiss, Action::DismissOverflow))
                    .child(ui.overflow(&view, left, menu_top, width, height)),
                Key::Dismiss,
                Action::DismissOverflow,
            )
        } else if let Some(frame) = &sidebar {
            let sheet = scene.files.mode == PanelMode::Sheet;
            let root = root.when(sheet, |root| {
                root.child(ui.popup_backdrop(client_start, Key::DismissFiles, Action::DismissFiles))
            });
            // The margin around a wide full sidebar closes nothing.
            let root = root.when(shown.full && !sheet, |root| {
                root.child(div().absolute().inset_0().occlude())
            });
            let panel = ui.sidebar(frame);
            if sheet {
                ui.with_escape(root.child(panel), Key::DismissFiles, Action::DismissFiles)
            } else {
                root.child(ui.with_escape(panel, Key::DismissFiles, Action::DismissFiles))
                    .children(ui.files_splitter(frame, window))
            }
        } else {
            root
        };
        let root = ui.track_resize(root).child(
            div()
                .id("workspace-header")
                .absolute()
                .top(top)
                .left_0()
                .right_0()
                .h(px(GROUP))
                .when(contained, |layer| {
                    layer
                        .role(Role::Group)
                        .a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
                })
                .when(scene.sample.is_some(), |layer| {
                    layer
                        .child(strip.render_start(&ui, &view))
                        .child(strip.render_tabs(&ui, &view, window))
                        .child(strip.render_end(&ui))
                })
                .when_some(large_find, |layer, (left, _)| {
                    layer
                        .child(
                            div()
                                .absolute()
                                .left(header.files.0)
                                .w(header.files.1 - header.files.0)
                                .child(ui.large_presentation()),
                        )
                        .child(
                            island(p)
                                .absolute()
                                .top_0()
                                .left(left)
                                .child(ui.find_trigger(chrome.button)),
                        )
                })
                .when_some(header_dismiss, |layer, (key, action)| {
                    layer
                        .child(ui.header_shield(header.files, key, action.clone()))
                        .when_some(header.tabs, |layer, tabs| {
                            layer.child(ui.header_shield(tabs, key, action))
                        })
                }),
        );
        let root = ui.sample_footer(
            root,
            client_start,
            edge,
            editor_right,
            client_width,
            sidebar
                .as_ref()
                .filter(|_| scene.files.mode == PanelMode::Sheet)
                .map(|frame| px(frame.place.panel.right())),
        );
        let anchors = context::Anchors {
            strip: gpui::point(px(strip.active_tab_left()), top + px(GROUP)),
            space: sidebar.as_ref().and_then(sidebar::Frame::space),
            header: &strip,
        };
        let application = application
            .child(ui.file_popup(root, client_start, &anchors, window))
            .when(passive, |root| root.child(passive_wheel_shield()));
        let root = application.when(scene.controls_return, |root| {
            ui.with_escape(root, Key::ReturnToControls, Action::ReturnToControls)
        });
        let decision = confirmation.map(|confirmation| {
            let ui = Scene {
                passive: false,
                keyboard: self.tab_navigation,
                ..ui
            };
            ui.confirmation(confirmation, client_start, window)
                .track_focus(&self.focus)
        });
        (root, decision)
    }
}

/// As wide as the same commands in an empty desktop window.
const EMPTY_BUTTON: f32 = 132.;

struct Scene<'a, 'b> {
    scene: &'a Workspace,
    p: Palette,
    keyboard: bool,
    focused: Option<Key>,
    cx: &'a Context<'b, Host>,
    reveal: Option<Key>,
    passive: bool,
    menu_style: controls::MenuStyle,
}

impl Scene<'_, '_> {
    fn shows_document_find(&self) -> bool {
        self.scene.shows_document_find(self.passive)
    }

    fn header_shield(&self, (left, right): (Pixels, Pixels), key: Key, action: Action) -> Div {
        self.dismiss_on_press(
            div()
                .absolute()
                .left(left)
                .top_0()
                .w(right - left)
                .h(px(GROUP)),
            key,
            action,
        )
    }

    fn popup_backdrop(&self, top: Pixels, key: Key, action: Action) -> Div {
        self.dismiss_on_press(
            div().absolute().left_0().right_0().top(top).bottom_0(),
            key,
            action,
        )
    }

    fn dismiss_on_press(&self, barrier: Div, key: Key, action: Action) -> Div {
        let epoch = self.scene.epoch;
        barrier.occlude().capture_any_mouse_down(self.cx.listener(
            move |host, event: &gpui::MouseDownEvent, window, cx| {
                // Consume the press before a tab or its Close button can arm.
                controls::clear_focus_cues(host, event, window, cx);
                window.prevent_default();
                cx.stop_propagation();
                host.workspace_action(epoch, key, action.clone(), window, cx);
            },
        ))
    }

    fn action(&self, element: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        if self.passive || !self.scene.accepts(epoch, key) {
            return element
                .tab_stop(false)
                .on_a11y_action(gpui::accesskit::Action::Focus, |_, _, _| {})
                .on_a11y_action(gpui::accesskit::Action::Click, |_, _, _| {});
        }
        let focus = &self.scene.focus[&key];
        let destination = focus.clone();
        let keyboard_focus = focus.clone();
        let click_focus = focus.clone();
        let host = self.cx.weak_entity();
        let accessible_host = host.clone();
        let accessible_action = action.clone();
        element
            .track_focus(focus)
            .capture_any_mouse_down(self.cx.listener(
                move |host, event: &gpui::MouseDownEvent, window, _| {
                    if let Some(scene) = &mut host.workspace {
                        scene.press = (scene.accepts(epoch, key)
                            && event.button == MouseButton::Left)
                            .then_some(Press {
                                epoch,
                                key,
                                button: None,
                            });
                        if !scene.accepts(epoch, key) {
                            window.prevent_default();
                        }
                    }
                },
            ))
            .capture_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, _| {
                        if !keyboard_focus.is_focused(window) || event.is_held {
                            return;
                        }
                        if let Some(scene) = &mut host.workspace {
                            let button = match event.keystroke.key.as_str() {
                                "enter" => Some(KeyboardButton::Enter),
                                "space" => Some(KeyboardButton::Space),
                                _ => None,
                            };
                            scene.press = button
                                .filter(|_| {
                                    scene.accepts(epoch, key)
                                        && window.is_window_active()
                                        && !event.keystroke.modifiers.modified()
                                })
                                .map(|button| Press {
                                    epoch,
                                    key,
                                    button: Some(button),
                                });
                        }
                    }),
            )
            .on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.showing_workspace()
                        && host
                            .workspace
                            .as_ref()
                            .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.workspace.as_mut().expect("workspace scene").press = None;
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            })
            // The Windows adapter maps Click to Invoke. An expanded property
            // would advertise Expand/Collapse, which uses separate actions.
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                let _ = accessible_host.update(cx, |host, cx| {
                    if host.showing_workspace()
                        && host
                            .workspace
                            .as_ref()
                            .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.tab_navigation = true;
                        host.workspace_action(epoch, key, accessible_action.clone(), window, cx);
                    }
                });
            })
            .on_click(
                self.cx
                    .listener(move |host, event: &ClickEvent, window, cx| {
                        let Some(scene) = &mut host.workspace else {
                            return;
                        };
                        let press = scene.press.take();
                        let accepted = match event {
                            ClickEvent::Mouse(click) => {
                                click.up.button == MouseButton::Left
                                    && press
                                        == Some(Press {
                                            epoch,
                                            key,
                                            button: None,
                                        })
                            }
                            ClickEvent::Keyboard(click) => {
                                window.is_window_active()
                                    && click_focus.is_focused(window)
                                    && press
                                        == Some(Press {
                                            epoch,
                                            key,
                                            button: Some(click.button),
                                        })
                            }
                            ClickEvent::Touch(_) => true,
                        };
                        if accepted {
                            host.workspace_action(epoch, key, action.clone(), window, cx);
                        }
                    }),
            )
    }

    fn button(
        &self,
        key: Key,
        label: &'static str,
        kind: ButtonKind,
        action: Action,
    ) -> Stateful<Div> {
        // Retire both native press state and AccessKit destinations when a
        // decision changes the collection or the set of presented controls.
        let id = (
            gpui::SharedString::from(format!("{key:?}")),
            self.scene.epoch,
        );
        let el = button(false, self.cx, self.p, id, label, kind);
        self.action(
            controls::keyboard_cue(el, self.keyboard, self.p, kind, &self.scene.focus[&key]),
            key,
            action,
        )
    }

    fn shows_sample_trigger(&self) -> bool {
        self.scene.accepts(self.scene.epoch, Key::SampleCommands) || self.scene.sample_commands
    }

    fn samples(&self, compact: bool) -> Div {
        if self.scene.controls_return {
            return island(self.p)
                .flex_nowrap()
                .child(
                    self.button(
                        Key::ReturnToControls,
                        library::en::BACK_TO_CONTROLS,
                        ButtonKind::Quiet,
                        Action::ReturnToControls,
                    )
                    .aria_keyshortcuts("Escape")
                    .child(text_lead(Tool::Back.icon()))
                    .child(library::en::BACK),
                )
                .when(self.shows_sample_trigger(), |samples| {
                    samples.child(self.sample_trigger())
                });
        }
        island(self.p)
            .flex_nowrap()
            .children([Sample::Single, Sample::Many].map(|sample| {
                let selected = Some(sample) == self.scene.sample;
                let kind = if selected {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                };
                self.button(
                    Key::Sample(sample),
                    sample.label(),
                    kind,
                    Action::Sample(sample),
                )
                .aria_selected(selected)
                .child(if compact {
                    sample.compact_label()
                } else {
                    sample.label()
                })
            }))
            .child(self.large_sample())
            .when(self.shows_sample_trigger(), |samples| {
                samples.child(self.sample_trigger())
            })
    }

    fn document(
        &self,
        row: Option<Row>,
        reading: &workspace::Reading,
        paragraphs: &mut Vec<reading::Paragraph>,
    ) -> Div {
        let Some(row) = row else {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(heading(docs::EMPTY))
                .child(
                    div().flex().gap_2().children(
                        [
                            (Key::NewNote, Tool::New, FilesCommand::NewNote),
                            (Key::OpenFile, Tool::Open, FilesCommand::OpenFile),
                        ]
                        .map(|(key, tool, command)| {
                            self.button(
                                key,
                                tool.label(),
                                ButtonKind::Normal,
                                Action::Files(command),
                            )
                            .w(px(EMPTY_BUTTON))
                            .child(text_lead(tool.icon()))
                            .child(tool.label())
                        }),
                    ),
                );
        };
        let source = self.scene.search.document_text(row);
        let headings = row.find_document().outline;
        let (title, body) = reading_content(source);
        let heading_name = title;
        let (title, layout) = self.search_text(source, title);
        paragraphs.push(layout);
        let identity = div()
            .font_family("Georgia")
            .max_w(px(reading.width))
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id("workspace-document-heading")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(heading_name)
                    .child(reading::WholeLines::new(title))
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(reading.title))
                    .line_height(px(1.14 * reading.title)),
            );
        div()
            .when(self.scene.search.wrap, |document| document.w_full())
            .flex()
            .flex_col()
            .gap(px(0.45 * reading.title))
            .child(identity)
            .when(row.recovery().is_some(), |document| {
                let restore_notice = self.scene.restore_notice(row.id);
                document.child(
                    div()
                        .id("workspace-restore-notice")
                        .role(Role::Status)
                        .aria_label(restore_notice)
                        .aria_value(restore_notice)
                        .a11y_synthetic_children(|builder| {
                            builder
                                .parent_node()
                                .set_live(gpui::accesskit::Live::Polite);
                        })
                        .max_w(px(reading.width))
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .whitespace_normal()
                        .child(gpui::Text::new_inaccessible(restore_notice.into())),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .font_family("Georgia")
                    .text_size(px(reading.text))
                    .line_height(px(1.57 * reading.text))
                    .gap(px(1.02 * reading.text))
                    .children(body.map(|fragment| {
                        let (text, layout) = self.search_text(source, fragment);
                        paragraphs.push(layout);
                        let line = div()
                            .when(!self.scene.search.wrap, |line| line.whitespace_nowrap())
                            .child(reading::WholeLines::new(text));
                        let Some(heading) = headings.iter().find(|h| h.label == fragment) else {
                            return line.into_any_element();
                        };
                        let size = reading.text * if heading.depth <= 2 { 1.25 } else { 1.08 };
                        line.id(("workspace-section-heading", heading.offset))
                            .role(Role::Heading)
                            .aria_level(heading.depth)
                            .aria_label(heading.label)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(size))
                            .line_height(px(1.35 * size))
                            .into_any_element()
                    })),
            )
    }

    fn close(&self, key: Key, row: Row, decision: Decision) -> Stateful<Div> {
        self.button(
            key,
            docs::OPEN_DOCUMENTS,
            ButtonKind::Quiet,
            Action::Decide(decision),
        )
        .aria_label(row.close_label())
        .flex_none()
        .w(px(pell_design::CONTROL_HEIGHT))
        .child(text_icon(Icon::Close, IconSize::Medium))
    }

    fn with_escape(&self, root: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        root.on_key_down(self.cx.listener(move |host, event, window, cx| {
            if let Some(escape) = modal::Escape::from_event(event)
                && host
                    .workspace
                    .as_ref()
                    .is_some_and(|scene| scene.accepts(epoch, key))
            {
                window.prevent_default();
                cx.stop_propagation();
                if escape == modal::Escape::Fresh {
                    host.workspace_action(epoch, key, action.clone(), window, cx);
                }
            }
        }))
    }
}

// The keyboard outline belongs to the stationary frame. A child of the
// scrolling page would move with the text, even with absolute positioning.
fn reading_frame(page: Stateful<Div>) -> Stateful<Div> {
    div().id("workspace-reading-frame").absolute().child(page)
}

/// Keep the tracked offset through layout, but disable both scroll axes behind
/// the sheet. Its hitbox covers only the results, not the full reading pane.
fn reading_page(results: PanelMode, unwrapped: bool) -> Stateful<Div> {
    let page = div()
        .id("workspace-reading")
        .absolute()
        .size_full()
        .top_0()
        .left_0()
        .when(unwrapped, |page| page.items_start());
    if results == PanelMode::Sheet {
        page.overflow_hidden()
    } else {
        page.overflow_y_scroll()
            .when(unwrapped, |page| page.overflow_x_scroll())
    }
}

#[test]
fn the_reading_focus_frame_stays_fixed_around_the_scrolling_page() {
    let full = Some(gpui::Length::Definite(gpui::relative(1.)));
    for mode in [PanelMode::Closed, PanelMode::Dock] {
        for unwrapped in [false, true] {
            let mut page = reading_page(mode, unwrapped);
            assert_eq!(page.style().size.width, full);
            assert_eq!(page.style().size.height, full);
            assert_eq!(page.style().overflow.y, Some(gpui::Overflow::Scroll));
            let mut frame = reading_frame(page);
            assert_eq!(frame.style().position, Some(gpui::Position::Absolute));
            assert_eq!(frame.style().overflow.x, None);
            assert_eq!(frame.style().overflow.y, None);
        }
    }
}

#[test]
fn the_results_sheet_blocks_wheel_and_trackpad_scrolling_across_the_reading_pane() {
    use gpui::Overflow::{Hidden, Scroll};
    for unwrapped in [false, true] {
        for mode in [PanelMode::Closed, PanelMode::Sheet, PanelMode::Dock] {
            let mut page = reading_page(mode, unwrapped);
            let overflow = &page.style().overflow;
            if mode == PanelMode::Sheet {
                assert_eq!((overflow.x, overflow.y), (Some(Hidden), Some(Hidden)));
            } else {
                assert_eq!(overflow.y, Some(Scroll));
                assert_eq!(overflow.x == Some(Scroll), unwrapped);
            }
        }
    }
}

fn reading_insets(
    editor: panels::Bounds,
    reading: &workspace::Reading,
    unwrapped: bool,
) -> (Pixels, Pixels) {
    if unwrapped {
        (
            px(reading.left),
            px((editor.width() - reading.left - reading.width).max(0.)),
        )
    } else {
        (px(0.), px(0.))
    }
}

#[test]
fn reading_uses_one_editor_offset_with_left_and_both_docks() {
    for editor in [
        panels::Bounds {
            start: 252.,
            end: 1250.,
        },
        panels::Bounds {
            start: 252.,
            end: 998.,
        },
    ] {
        let reading = workspace::reading(1250., editor.width());
        for wrapped in [true, false] {
            let (page_left, page_right) = reading_insets(editor, &reading, !wrapped);
            let content_margin = if wrapped { reading.left } else { 0. };
            assert_eq!(
                editor.start + f32::from(page_left) + content_margin,
                editor.start + reading.left
            );
            assert!(
                editor.end - f32::from(page_right) >= editor.start + reading.left + reading.width
            );
            if wrapped {
                assert_eq!((page_left, page_right), (px(0.), px(0.)));
            }
        }
    }
}

fn reading_content(text: &'static str) -> (&'static str, impl Iterator<Item = &'static str>) {
    let (title, body) = text.split_once('\n').unwrap_or((text, ""));
    (
        title,
        body.trim_start_matches('\n')
            .split("\n\n")
            .filter(|paragraph| !paragraph.is_empty()),
    )
}

#[test]
fn closing_to_the_dirty_duplicate_keeps_its_tab_and_details() {
    use DocumentId::{Checklist, HarborNotes, Inventory, IslandNotes, Survey, TideLog};

    let mut documents = Collection::new(Sample::Many);
    for id in [HarborNotes, Survey, TideLog, Checklist, Inventory] {
        let close = documents.view().close(id).expect("fixture row");
        assert!(documents.activate(close));
        if let Some(confirmation) = documents.view().close_confirmation() {
            assert!(documents.activate(confirmation.discard));
        }
    }
    let row = documents.view().rows()[0];
    assert_eq!(documents.view().active(), Some(IslandNotes));
    assert_eq!(strip::filename_parts(row.title).1, ".md");
    assert_eq!(row.details(), "Island station · Modified");
    assert!(documents.view().switch(IslandNotes).is_none());
}

#[test]
fn reading_uses_the_first_line_once_and_keeps_body_paragraph_breaks() {
    let documents = Collection::new(Sample::Many);
    let view = documents.view();
    let (title, body) = reading_content(view.rows()[0].body());
    assert_eq!(title, "Harbor walk · December 12");
    let paragraphs: Vec<_> = body.collect();
    assert_eq!(paragraphs.len(), 2);
    assert!(
        paragraphs
            .iter()
            .all(|paragraph| !paragraph.contains(title))
    );
    let (title, body) = reading_content(view.rows()[3].body());
    assert_eq!(title, "Date,Time,Level (m),Direction");
    assert_eq!(body.count(), 1);
}

#[test]
fn overflow_dismissal_uses_the_fit_after_widening() {
    use pell_design::placement::tabs::fit;

    let mut collection = Collection::new(Sample::Many);
    let active = DocumentId::Survey;
    let switch = collection.view().switch(active).expect("switch to survey");
    assert!(collection.activate(switch));
    let view = collection.view();
    let widths = [120.; 6];
    let narrow = fit(&widths, 2, 84., 280., 4., 36.);
    assert_eq!(overflow_return(&view, &narrow), Some(Key::Overflow));
    let wide = fit(&widths, 2, 84., 900., 4., 36.);
    assert_eq!(overflow_return(&view, &wide), Some(Key::Tab(active)));
}

#[test]
fn an_empty_space_takes_focus_to_a_command_it_offers() {
    use pell_design::placement::tabs::fit_open;

    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    let journal = scene
        .documents
        .view()
        .switch_space(docs::Space::Journal)
        .expect("another space");
    assert!(scene.change(Action::Decide(journal), Key::More));
    assert!(scene.change(Action::OpenOverflow, Key::Overflow));
    let tabs = scene.documents.view().rows().to_vec();
    for row in tabs {
        let close = scene.documents.view().close(row.id).expect("clean tab");
        assert!(scene.change(Action::Decide(close), Key::Row(row.id)));
    }
    assert!(matches!(
        scene.pending,
        Some(Destination::Document(Focus::Empty, _))
    ));
    assert!(scene.change(Action::DismissOverflow, Key::Dismiss));
    assert!(matches!(scene.pending, Some(Destination::AfterOverflow)));
    let view = scene.documents.view();
    assert_eq!(view.active(), None);
    // Other spaces still hold tabs with edits.
    assert!(view.quit_sample().is_some());
    let fit = fit_open(&[], 0, 84., 900., 2., 36.);
    let key = overflow_return(&view, &fit).expect("a place for focus");
    assert_eq!(key, Key::NewNote);
    for mode in [PanelMode::Closed, PanelMode::Dock] {
        scene.files.mode = mode;
        assert!(scene.accepts(scene.epoch, key));
    }
}

#[test]
fn overflow_backdrop_starts_after_the_native_caption_and_drag_band() {
    let width = px(430.);
    for (caption, expected) in [
        (Caption::System, px(0.)),
        (Caption::TrafficLights, px(TOP + GROUP).max(px(48.))),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(30.),
            },
            px(TOP + GROUP),
        ),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(72.),
            },
            px(72.),
        ),
    ] {
        assert_eq!(
            client_start(caption, Chrome::layout(caption, width)),
            expected
        );
    }
}

#[test]
fn covered_header_close_dismisses_the_foreground_without_arming() {
    let active = DocumentId::HarborNotes;
    for (overflow, mode) in [(true, PanelMode::Sheet), (false, PanelMode::Sheet)] {
        let (key, action) = header_dismissal(overflow, mode).expect("foreground dismiss");
        assert!(surface_accepts(false, overflow, mode, false, key));
        assert!(!surface_accepts(
            false,
            overflow,
            mode,
            false,
            Key::TabClose(active)
        ));
        assert!(!surface_accepts(false, overflow, mode, false, Key::Files));
        if overflow {
            assert!(matches!(action, Action::DismissOverflow));
        } else {
            assert!(matches!(action, Action::DismissFiles));
        }
    }
    assert!(header_dismissal(false, PanelMode::Dock).is_none());
}

#[test]
fn overflow_reveals_the_same_row_after_geometry_or_order_changes() {
    let key = Key::Row(DocumentId::Survey);
    let initial = Reveal {
        key,
        width: px(420.),
        height: px(260.),
        scale: 1.,
        epoch: 4,
    };
    let mut previous = None;
    assert_eq!(update_reveal(&mut previous, Some(initial)), Some(key));
    assert_eq!(update_reveal(&mut previous, Some(initial)), None);
    for changed in [
        Reveal {
            height: px(130.),
            ..initial
        },
        Reveal {
            width: px(310.),
            ..initial
        },
        Reveal {
            scale: 1.25,
            ..initial
        },
        Reveal {
            epoch: 5,
            ..initial
        },
    ] {
        assert_eq!(update_reveal(&mut previous, Some(changed)), Some(key));
        assert_eq!(update_reveal(&mut previous, Some(changed)), None);
    }
}

#[test]
fn overflow_tab_order_wraps_through_entity_buttons() {
    let collection = Collection::new(Sample::Many);
    let view = collection.view();
    let first = DocumentId::HarborNotes;
    let last = DocumentId::Inventory;
    assert_eq!(
        overflow_focus(&view, Some(Key::Dismiss), false),
        Key::Row(first)
    );
    assert_eq!(
        overflow_focus(&view, Some(Key::Dismiss), true),
        Key::Row(last)
    );
    assert_eq!(
        overflow_focus(&view, Some(Key::Row(first)), false),
        Key::Row(DocumentId::IslandNotes)
    );
    assert_eq!(
        overflow_focus(&view, Some(Key::Row(last)), false),
        Key::Dismiss
    );
    assert_eq!(
        overflow_focus(&view, Some(Key::Tab(first)), false),
        Key::Dismiss
    );
}

#[test]
fn workspace_popup_button_activation_stays_available_on_the_foreground_surface() {
    let assert_buttons = |overflow, files, expected| {
        let keys = [Key::Overflow, Key::Dismiss, Key::Files, Key::DismissFiles];
        assert_eq!(
            keys.map(|key| surface_accepts(false, overflow, files, false, key)),
            expected
        );
    };
    assert_buttons(false, PanelMode::Closed, [true, false, true, false]);
    assert_buttons(false, PanelMode::Dock, [true, false, true, true]);
    assert_buttons(false, PanelMode::Sheet, [false, false, false, true]);
    assert_buttons(true, PanelMode::Dock, [false, true, false, false]);
}

#[test]
fn overflow_and_dirty_confirmation_accept_only_their_own_actions() {
    let id = DocumentId::IslandNotes;
    let accepts = |confirming, overflow, key| {
        surface_accepts(confirming, overflow, PanelMode::Closed, false, key)
    };
    for key in [
        Key::Tab(id),
        Key::TabClose(id),
        Key::Plus,
        Key::Sample(Sample::Single),
        Key::Overflow,
        Key::SampleCommands,
    ] {
        assert!(accepts(false, false, key));
        assert!(!accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    for key in [Key::Row(id), Key::Dismiss] {
        assert!(accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    assert!(!accepts(false, false, Key::Row(id)));
    assert!(accepts(true, true, Key::Cancel));
    assert!(accepts(true, true, Key::Discard));
    assert!(!accepts(false, true, Key::Discard));
}

#[test]
fn files_sheet_contains_actions_but_the_dock_coexists_with_the_strip() {
    let tab = Key::Tab(DocumentId::IslandNotes);
    for (mode, beside) in [(PanelMode::Dock, true), (PanelMode::Sheet, false)] {
        let accepts = |key| surface_accepts(false, false, mode, false, key);
        assert_eq!(accepts(tab), beside);
        assert_eq!(accepts(Key::Splitter), beside);
        assert!(accepts(Key::DismissFiles));
        assert!(!surface_accepts(
            false,
            true,
            mode,
            false,
            Key::DismissFiles
        ));
        let mut scene = Workspace::with_focus(HashMap::new());
        scene.files.mode = mode;
        for key in [Key::FilesFilter, Key::Tree] {
            assert!(scene.accepts(scene.epoch, key));
        }
        assert!(!scene.accepts(scene.epoch, Key::FilesClear));
        assert_eq!(scene.accepts(scene.epoch, Key::SampleCommands), beside);
        scene.overflow = true;
        assert!(!scene.accepts(scene.epoch, Key::Tree));
        scene.overflow = false;
        scene.files.mode = PanelMode::Closed;
        assert!(!scene.accepts(scene.epoch, Key::Tree));
    }
}

#[test]
fn an_empty_workspace_offers_its_commands_beside_files_and_under_no_sheet() {
    for (mode, offered) in [
        (PanelMode::Closed, true),
        (PanelMode::Dock, true),
        (PanelMode::Sheet, false),
    ] {
        for key in [Key::NewNote, Key::OpenFile] {
            assert_eq!(surface_accepts(false, false, mode, true, key), offered);
            assert!(!surface_accepts(false, false, mode, false, key));
        }
    }
}

#[test]
fn folded_header_buttons_hand_their_focus_on() {
    let mut scene = Workspace::with_focus(HashMap::new());
    for key in [Key::Space, Key::Plus, Key::File] {
        assert!(scene.accepts(scene.epoch, key));
        assert_eq!(scene.stand_in(key), None);
    }
    scene.header = HeaderShown {
        space: false,
        plus: false,
        file: false,
    };
    assert_eq!(scene.stand_in(Key::Space), Some(Key::Files));
    assert_eq!(scene.stand_in(Key::Plus), Some(Key::More));
    assert_eq!(scene.stand_in(Key::File), Some(Key::More));
    assert_eq!(scene.stand_in(Key::More), None);
    assert!(!scene.accepts(scene.epoch, Key::Space));
    // A compact window keeps the space button in the Files sheet.
    scene.files.mode = PanelMode::Sheet;
    assert!(scene.accepts(scene.epoch, Key::Space));
    assert_eq!(scene.stand_in(Key::Space), None);
    assert_eq!(scene.files_sheet_keys()[0], Key::Space);
}

#[test]
fn the_files_sheet_cycles_through_only_what_it_shows() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.files.mode = PanelMode::Sheet;
    assert_eq!(
        scene.files_sheet_keys(),
        [Key::FilesFilter, Key::Full, Key::Tree]
    );
    scene.file_state.tree.set_filter("nothing here");
    assert_eq!(
        scene.files_sheet_keys(),
        [Key::FilesFilter, Key::FilesClear, Key::Full]
    );
    // A space that browses the repository adds Git below the tree.
    scene.file_state.tree.browse(docs::Space::Survey);
    scene.file_state.git_open = true;
    let keys = scene.files_sheet_keys();
    assert_eq!(
        keys[..4],
        [Key::FilesFilter, Key::Full, Key::Tree, Key::GitPanel]
    );
    assert!(keys.contains(&Key::GitMessage));
    assert!(!keys.contains(&Key::Git(library::git::Action::Commit)));
    assert!(keys.iter().all(|&key| scene.accepts(scene.epoch, key)));
    // The repository can take the whole sidebar in a short window.
    scene.file_state.git_full = true;
    assert_eq!(scene.files_sheet_keys()[0], Key::GitPanel);
    assert_eq!(scene.files_focus(), Key::GitPanel);
}

#[test]
fn an_empty_space_still_reaches_quit_and_recovery() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    let journal = scene
        .documents
        .view()
        .switch_space(docs::Space::Journal)
        .expect("another space");
    assert!(scene.change(Action::Decide(journal), Key::Files));
    // The sample space starts with its own tabs, and none of them has edits.
    let tabs = scene.documents.view().rows().to_vec();
    assert!(!tabs.is_empty());
    for row in tabs {
        assert!(!row.modified, "{:?}", row.id);
        let close = scene.documents.view().close(row.id).expect("sample tab");
        assert!(scene.change(Action::Decide(close), Key::Files));
    }
    let view = scene.documents.view();
    assert_eq!(view.space(), docs::Space::Journal);
    assert!(view.rows().is_empty());
    assert_eq!(view.active(), None);
    assert!(
        view.parked(DocumentId::IslandNotes)
            .is_some_and(|row| row.modified),
        "the other space still has edits to review"
    );
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.accepts(scene.epoch, Key::NewNote));
    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    for key in [Key::QuitSample, Key::Recovery] {
        assert!(scene.accepts(scene.epoch, key), "{key:?}");
    }
    let quit = scene.documents.view().quit_sample().expect("other edits");
    assert!(scene.change(Action::Decide(quit), Key::QuitSample));
    let view = scene.documents.view();
    let review = view
        .close_confirmation()
        .expect("review of the other space");
    assert!(review.row.modified);
    assert_eq!(view.space(), docs::Space::None);
}

#[test]
fn cancelling_a_quit_across_spaces_leaves_files_as_it_was() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    let journal = scene
        .documents
        .view()
        .switch_space(docs::Space::Journal)
        .expect("another space");
    assert!(scene.change(Action::Decide(journal), Key::Files));
    scene.file_state.tree.set_filter("storm");
    let rows = scene.file_state.tree.rows();
    assert!(!rows.is_empty());
    let quit = scene
        .documents
        .view()
        .quit_sample()
        .expect("edits in the other space");
    assert!(scene.change(Action::Decide(quit), Key::QuitSample));
    assert_eq!(scene.documents.view().space(), docs::Space::None);
    assert_eq!(scene.file_state.tree.rows(), rows);
    let cancel = scene
        .documents
        .view()
        .close_confirmation()
        .expect("review of the other space")
        .cancel;
    assert!(scene.change(Action::Decide(cancel), Key::Cancel));
    assert_eq!(scene.documents.view().space(), docs::Space::Journal);
    assert_eq!(scene.file_state.tree.filter(), "storm");
    assert_eq!(scene.file_state.tree.rows(), rows);
}

#[test]
fn tree_focus_stays_through_a_close_in_the_dock_and_the_sheet() {
    use DocumentId::{HarborNotes, IslandNotes};

    let mut documents = Collection::new(Sample::Many);
    let close = documents
        .view()
        .close(IslandNotes)
        .expect("dirty duplicate");
    assert_eq!(
        documents.activate_with_focus(close.clone()),
        Some(Focus::CancelClose)
    );
    let confirmation = documents
        .view()
        .close_confirmation()
        .expect("pending close");
    assert_eq!(
        documents.activate_with_focus(confirmation.cancel),
        Some(Focus::Row(IslandNotes))
    );
    assert!(!documents.activate(close));
    let view = documents.view();
    for (mode, origin, expected) in [
        (PanelMode::Dock, Key::Tree, Key::Tree),
        (PanelMode::Sheet, Key::Tree, Key::Tree),
        (
            PanelMode::Dock,
            Key::Tab(HarborNotes),
            Key::Tab(HarborNotes),
        ),
    ] {
        assert_eq!(
            resolve_document_row(&view, HarborNotes, origin, mode, &mut false, true),
            expected
        );
    }
}

#[test]
fn closing_to_one_document_from_overflow_focuses_the_surviving_sheet_row() {
    use DocumentId::{Checklist, Inventory, IslandNotes, Survey, TideLog};

    let mut documents = Collection::new(Sample::Many);
    for id in [IslandNotes, TideLog, Checklist, Inventory] {
        let close = documents.view().close(id).expect("fixture row");
        assert!(documents.activate(close));
        if let Some(confirmation) = documents.view().close_confirmation() {
            assert!(documents.activate(confirmation.discard));
        }
    }
    let survivor = DocumentId::HarborNotes;
    let close = documents
        .view()
        .close(Survey)
        .expect("clean row in overflow");
    assert_eq!(
        documents.activate_with_focus(close),
        Some(Focus::Row(survivor))
    );
    let view = documents.view();
    for (mode, expected) in [
        (PanelMode::Sheet, Key::Tree),
        (PanelMode::Closed, Key::Tab(survivor)),
    ] {
        let mut overflow = true;
        let key = resolve_document_row(
            &view,
            survivor,
            Key::Row(Survey),
            mode,
            &mut overflow,
            false,
        );
        assert!(!overflow);
        assert_eq!(key, expected);
        assert_eq!(files_panel_key(key), mode == PanelMode::Sheet);
    }
}

#[test]
fn checkpoint_result_reveal_does_not_repeat_during_quit_or_cancel() {
    for (original, shows_passive_results) in [
        (DocumentId::IslandNotes, true),
        (DocumentId::HarborNotes, false),
    ] {
        let mut scene = Workspace::with_focus(HashMap::new());
        scene.documents = Collection::new(Sample::Many);
        scene.sample = Some(Sample::Many);
        if let Some(switch) = scene.documents.view().switch(original) {
            assert!(scene.documents.activate(switch));
        }
        let row = scene
            .documents
            .view()
            .rows()
            .iter()
            .find(|row| row.id == original)
            .copied()
            .expect("document with search results");
        scene.search.id = Some(original);
        scene.search.finder.bind(row.find_document());
        let open = scene.search.view().open_from_reading();
        scene.search.finder.activate(open).expect("open Find");
        let target = scene.search.view().target();
        let term = row.body().split_whitespace().next().expect("search term");
        assert!(scene.search.finder.set_query(&target, term));
        let next = scene
            .search
            .view()
            .next()
            .expect("match in original document");
        scene.search.finder.activate(next).expect("select a match");
        let results = scene.search.view().results().expect("Results command");
        scene.search.finder.activate(results).expect("open Results");
        scene.refresh_results();
        let current = scene.search.current().expect("listed match");

        let fail = scene
            .documents
            .view()
            .fail_checkpoint()
            .expect("fail backup");
        assert!(scene.change(Action::Checkpoint(fail), Key::FailCheckpoint));
        let hit = Key::Find(FindControl::Hit(current));
        assert_eq!(scene.reveal_row(None, true), Some(hit));
        assert_eq!(scene.reveal_row(None, true), None);

        let manual = gpui::point(px(0.), px(-70.));
        scene.search.match_scroll().set_offset(manual);
        let quit = scene
            .documents
            .view()
            .quit_sample()
            .expect("quit Many sample");
        assert!(scene.change(Action::Decide(quit), Key::QuitSample));
        assert_eq!(scene.shows_document_find(true), shows_passive_results);
        assert_eq!(scene.reveal_row(Some(hit), true), None);
        let preview = display_scroll(scene.search.match_scroll(), true);
        assert_eq!(preview.offset(), manual);
        preview.set_offset(gpui::point(px(0.), px(0.)));
        assert_eq!(scene.search.match_scroll().offset(), manual);

        let cancel = scene
            .documents
            .view()
            .close_confirmation()
            .expect("quit confirmation")
            .cancel;
        assert!(scene.change(Action::Decide(cancel), Key::Cancel));
        assert_eq!(scene.documents.view().active(), Some(original));
        assert_eq!(
            scene.reveal_row(Some(FindControl::Query.into()), true),
            None
        );
        assert_eq!(
            display_scroll(scene.search.match_scroll(), false).offset(),
            manual
        );
        assert_eq!(scene.reveal_row(Some(hit), true), Some(hit));
    }
}

#[test]
fn checkpoint_and_quit_restore_find_after_cancel_in_a_crowded_workspace() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    scene.sample = Some(Sample::Many);
    scene.files_open = true;
    scene.files.mode = PanelMode::Dock;
    let first = scene.documents.view().rows()[0];
    scene.search.id = Some(first.id);
    scene.search.finder.bind(first.find_document());
    let open = scene.search.finder.view().open_from_reading();
    scene.search.finder.activate(open).expect("open Quick Find");
    let target = scene.search.finder.view().target();
    assert!(scene.search.finder.set_query(&target, "harbor"));
    let next = scene.search.finder.view().next().expect("harbor match");
    scene
        .search
        .finder
        .activate(next)
        .expect("select harbor match");
    let match_range = scene
        .search
        .view()
        .hits()
        .find(|hit| hit.current)
        .expect("current match before opening Results")
        .range;
    let results = scene.search.view().results().expect("Results command");
    scene.search.finder.activate(results).expect("open Results");
    scene.search.results = PanelMode::Sheet;
    scene.files.mode = PanelMode::Closed;

    let query = Key::Find(FindControl::Query);
    assert!(scene.accepts(scene.epoch, query));
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    let fail = scene
        .documents
        .view()
        .fail_checkpoint()
        .expect("simulate checkpoint failure");
    assert!(scene.accepts(scene.epoch, Key::FailCheckpoint));
    assert!(scene.change(Action::Checkpoint(fail), Key::FailCheckpoint));
    assert!(matches!(scene.pending, Some(Destination::Control(key)) if key == query));
    assert!(scene.accepts(scene.epoch, Key::RetryCheckpoint));

    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    let quit = scene
        .documents
        .view()
        .quit_sample()
        .expect("quit the Many sample");
    assert!(scene.change(Action::Decide(quit), Key::QuitSample));
    assert!(!scene.accepts(scene.epoch, query));
    assert!(!scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(!scene.accepts(scene.epoch, Key::Row(first.id)));
    assert!(!scene.accepts(scene.epoch, Key::Splitter));
    assert_ne!(scene.search.id, scene.documents.view().active());
    assert!(!scene.shows_document_find(true));
    assert!(matches!(
        scene.pending,
        Some(Destination::Document(Focus::CancelClose, Key::QuitSample))
    ));
    assert_eq!(
        scene
            .foreground_focus_keys(&scene.documents.view())
            .expect("quit decision focus order"),
        [Key::Cancel, Key::Discard, Key::RetryCheckpoint]
    );
    let old = scene
        .documents
        .view()
        .close_confirmation()
        .expect("quit decision before retry");
    let retry = scene
        .documents
        .view()
        .checkpoint_warning()
        .expect("checkpoint warning during quit")
        .retry;
    assert!(scene.change(Action::Checkpoint(retry), Key::RetryCheckpoint));
    assert!(matches!(
        scene.pending,
        Some(Destination::Control(Key::Cancel))
    ));
    assert_ne!(scene.search.id, scene.documents.view().active());
    assert!(!scene.change(Action::Decide(old.discard), Key::Discard));
    assert_eq!(scene.invoking, Some(Key::QuitSample));
    let cancel = scene
        .documents
        .view()
        .close_confirmation()
        .expect("refreshed quit decision")
        .cancel;
    assert!(scene.change(Action::Decide(cancel), Key::Cancel));
    assert!(matches!(scene.pending, Some(Destination::Control(key)) if key == query));
    assert_eq!(scene.documents.view().active(), Some(first.id));
    assert!(scene.shows_document_find(false));
    assert_eq!(scene.search.view().query(), "harbor");
    assert_eq!(
        scene
            .search
            .view()
            .hits()
            .find(|hit| hit.current)
            .expect("current match after cancelling quit")
            .range,
        match_range
    );
}

#[test]
fn compact_sample_menu_includes_reset_zoom_after_the_warning_commands() {
    let mut scene = Workspace::with_focus(HashMap::new());
    let row = scene.documents.view().rows()[0];
    scene.search.id = Some(row.id);
    scene.search.finder.bind_reading(row.find_document(), None);
    scene
        .search
        .change_reading(reading::Command::ZoomIn)
        .expect("zoom");
    let warning = scene
        .documents
        .view()
        .fail_checkpoint()
        .expect("simulate warning");
    assert!(scene.change(Action::Checkpoint(warning), Key::FailCheckpoint));
    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    let keys = scene
        .foreground_focus_keys(&scene.documents.view())
        .expect("sample commands");
    let reset = Key::ReadingCommand(reading::Control::ResetZoom);
    assert_eq!(keys.last(), Some(&reset));
    assert_eq!(cycle_focus(&keys, Some(Key::QuitSample), true), reset);
    assert!(scene.accepts(scene.epoch, reset));
}

#[test]
fn keyboard_escape_from_sample_commands_returns_to_the_trigger_with_find_open() {
    let mut scene = Workspace::with_focus(HashMap::new());
    let row = scene.documents.view().rows()[0];
    scene.search.id = Some(row.id);
    scene.search.finder.bind(row.find_document());
    let open = scene.search.view().open_from_reading();
    scene.search.finder.activate(open).expect("open Quick Find");
    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, "harbor"));

    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    assert!(matches!(
        scene.pending,
        Some(Destination::Control(Key::QuitSample))
    ));
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.change(Action::DismissSampleCommands, Key::SampleCommands));
    assert!(matches!(
        scene.pending,
        Some(Destination::Control(Key::SampleCommands))
    ));
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.accepts(scene.epoch, FindControl::Query.into()));
    assert_eq!(scene.search.view().query(), "harbor");
}

#[test]
fn sample_commands_reach_empty_and_the_sample_can_start_again() {
    let mut scene = Workspace::with_focus(HashMap::new());
    assert!(scene.change(Action::OpenSampleCommands, Key::SampleCommands));
    let quit = scene
        .documents
        .view()
        .quit_sample()
        .expect("quit the clean Single sample");
    let epoch = scene.epoch;
    assert!(scene.change(Action::Decide(quit), Key::QuitSample));
    assert!(!scene.accepts(epoch, Key::QuitSample));
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.accepts(scene.epoch, Key::NewNote));
    assert!(matches!(
        scene.pending,
        Some(Destination::Document(Focus::Empty, _))
    ));
    assert!(scene.change(Action::Sample(Sample::Single), Key::Sample(Sample::Single)));
    assert_eq!(scene.documents.view().rows().len(), 1);
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
}
