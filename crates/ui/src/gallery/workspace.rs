//! Native gallery binding for one synthetic document collection.
mod context;
mod files;
mod finder;
mod large;
mod reading;
#[cfg(test)]
mod recovery_tests;
mod result_row;
mod session;
mod strip;

use super::super::{
    ButtonKind, Host, Palette, application, button,
    chrome::{Chrome, WorkspaceIslands},
    controls, heading,
    icon::{Icon, IconSize, text_icon, text_lead},
    island, modal, viewport,
};
use context::{FilesCommand, FilesState};
use files::{Panel, PanelMode, Resize};
use finder::{Control as FindControl, Search};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, KeyboardButton, MouseButton,
    Pixels, Role, ScrollHandle, Size, Stateful, Window, div, prelude::*, px,
};
use pell_design::placement::{GROUP, TOP, panels, workspace};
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
    Close(DocumentId),
    SingleClose(DocumentId),
    Sample(Sample),
    Large,
    LargePresentation,
    Overflow,
    Dismiss,
    Reset,
    Cancel,
    Discard,
    Files,
    DismissFiles,
    FilesReset,
    FilesFilter,
    FilesSection(library::Section),
    FilePin(DocumentId),
    FileRetry(DocumentId),
    FilesRetry,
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
    Reset,
    OpenFiles,
    DismissFiles,
    Files(FilesCommand),
    RevealFileClose(DocumentId),
    Find(finder::copy::Intent),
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
    if collection_row(key) || key == Key::DismissFiles {
        return files != PanelMode::Closed;
    }
    match key {
        Key::Cancel | Key::Discard | Key::Dismiss | Key::QuitSample | Key::FailCheckpoint => false,
        Key::Splitter => files == PanelMode::Dock,
        Key::FilesReset => files != PanelMode::Closed && empty,
        Key::Reset => files == PanelMode::Closed && empty,
        _ => files != PanelMode::Sheet,
    }
}

fn collection_row(key: Key) -> bool {
    matches!(key, Key::Row(_) | Key::Close(_))
}

fn files_panel_key(key: Key) -> bool {
    matches!(
        key,
        Key::Row(_)
            | Key::Close(_)
            | Key::DismissFiles
            | Key::FilesReset
            | Key::FilesFilter
            | Key::FilesSection(_)
            | Key::FilePin(_)
            | Key::FileRetry(_)
            | Key::FilesRetry
            | Key::Splitter
            | Key::Recovery
    )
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

pub(crate) struct Workspace {
    documents: Collection,
    files: Panel,
    files_open: bool,
    file_state: FilesState,
    panel_resize: Option<Resize>,
    search: Search,
    editor_bounds: Option<panels::Bounds>,
    editor_min: f32,
    sample: Option<Sample>,
    overflow: bool,
    epoch: usize,
    drag_epoch: usize,
    focus: HashMap<Key, FocusHandle>,
    preferred: Key,
    pending: Option<Destination>,
    scroll: ScrollHandle,
    overflow_anchor: Option<gpui::Pixels>,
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

fn row_keys(id: DocumentId) -> [Key; 7] {
    [
        Key::Tab(id),
        Key::TabClose(id),
        Key::Row(id),
        Key::Close(id),
        Key::SingleClose(id),
        Key::FilePin(id),
        Key::FileRetry(id),
    ]
}

fn row_key_id(key: Key) -> Option<DocumentId> {
    match key {
        Key::Tab(id)
        | Key::TabClose(id)
        | Key::Row(id)
        | Key::Close(id)
        | Key::SingleClose(id)
        | Key::FilePin(id)
        | Key::FileRetry(id) => Some(id),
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
                collection_row(*key)
                    || matches!(
                        key,
                        Key::FilePin(_) | Key::FileRetry(_) | Key::Find(FindControl::Hit(_))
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
            .flat_map(|row| row_keys(row.id))
            .chain([
                Key::Sample(Sample::Single),
                Key::Sample(Sample::Many),
                Key::Large,
                Key::LargePresentation,
                Key::Overflow,
                Key::Dismiss,
                Key::Reset,
                Key::Cancel,
                Key::Discard,
                Key::Files,
                Key::DismissFiles,
                Key::FilesReset,
                Key::FilesRetry,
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
            .chain(library::Section::ALL.map(Key::FilesSection))
            .chain(
                [
                    library::Command::Open,
                    library::Command::TogglePin,
                    library::Command::FileOptions,
                    library::Command::Close,
                ]
                .map(Key::Context),
            )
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
            files: Panel::for_side(panels::Side::Leading),
            files_open: false,
            file_state: FilesState::default(),
            panel_resize: None,
            search: Search::new(),
            editor_bounds: None,
            editor_min: panels::MIN_EDITOR_WIDTH,
            sample: Some(Sample::Single),
            overflow: false,
            epoch: 0,
            drag_epoch: 0,
            focus,
            preferred: Key::Sample(Sample::Single),
            pending: None,
            scroll: ScrollHandle::new(),
            overflow_anchor: None,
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

    fn focused_panel(&self, key: Key) -> Option<panels::Side> {
        if files_panel_key(key) {
            Some(panels::Side::Leading)
        } else {
            self.search.focused_panel(Some(key))
        }
    }

    fn begin_recovery(&mut self) {
        self.recovery_open = true;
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
            self.overflow = false;
            self.pending = Some(Destination::Document(Focus::Row(id), Key::Tab(id)));
        } else {
            self.pending = Some(Destination::Control(Key::Recovery));
        }
    }

    fn sync_row_focus(&mut self, cx: &Context<Host>) {
        let view = self.documents.view();
        self.focus.retain(|key, _| {
            row_key_id(*key).is_none_or(|id| {
                !matches!(id, DocumentId::Recovered(_))
                    || view.rows().iter().any(|row| row.id == id)
            })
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
        if key == Key::ReturnToControls {
            return self.controls_return
                && !confirming
                && !self.overflow
                && self.files.mode != PanelMode::Sheet
                && self.search.panel.mode != PanelMode::Sheet;
        }
        if key == Key::Recovery {
            return !confirming
                && !self.overflow
                && self.files.mode != PanelMode::Closed
                && self.search.panel.mode != PanelMode::Sheet;
        }
        if key == Key::RetryCheckpoint {
            return !self.overflow && view.checkpoint_warning().is_some();
        }
        if key == Key::SampleCommands {
            return !confirming
                && !self.overflow
                && self.sample.is_some()
                && !view.rows().is_empty();
        }
        if let Key::Find(control) = key {
            return !self.overflow
                && !confirming
                && self.files.mode != PanelMode::Sheet
                && self.search.accepts(control);
        }
        if self.search.panel.mode == PanelMode::Sheet && !self.overflow && !confirming {
            return false;
        }
        if matches!(
            key,
            Key::FilesFilter
                | Key::FilesSection(_)
                | Key::FilePin(_)
                | Key::FileRetry(_)
                | Key::FilesRetry
        ) {
            return !confirming && !self.overflow && self.files.mode != PanelMode::Closed;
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
        if !self.overflow && self.search.panel.mode == PanelMode::Sheet {
            let key = self.search.sheet_focus(
                self.focused_key(window),
                reverse,
                self.sheet_footer_keys(),
            );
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
                    && let Some((index, hit)) = self
                        .search
                        .view()
                        .hits()
                        .enumerate()
                        .find(|(_, hit)| hit.current)
                {
                    self.search.reading.reveal(hit.range.end);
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
                self.pending = Some(Destination::Control(Key::QuitSample));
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
            Action::Reset => {
                self.reset();
                self.pending = self
                    .documents
                    .view()
                    .active()
                    .map(|id| Destination::Document(Focus::Row(id), origin));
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
                self.search.active_side = panels::Side::Leading;
                self.search.suspend_files_sheet = false;
                self.files_open = true;
                self.pending = Some(Destination::Files);
            }
            Action::DismissFiles => {
                self.files_open = false;
                self.pending = Some(
                    if self.files.mode == PanelMode::Sheet
                        && self.search.view().surface() == finder::copy::Surface::Quick
                    {
                        Destination::Find(FindControl::Query)
                    } else {
                        Destination::AfterFiles
                    },
                );
            }
            Action::RevealFileClose(id) => {
                self.pending = Some(Destination::Document(Focus::Row(id), origin));
            }
            Action::Find(_)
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
            self.retained_draft_sources
                .retain(|id, _| view.rows().iter().any(|row| row.id == *id));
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
                    if self.files.mode == PanelMode::Sheet {
                        return Some(Key::FilesFilter);
                    }
                    return Some(key.into());
                }
                Destination::AfterOverflow => {
                    if self.search.panel.mode == PanelMode::Sheet {
                        return Some(FindControl::Query.into());
                    }
                    if self.files.mode == PanelMode::Sheet {
                        return Some(Key::FilesFilter);
                    }
                    return overflow_return(&view, &strip.fit);
                }
                Destination::AfterFiles => {
                    return Some(if self.search.panel.mode == PanelMode::Sheet {
                        FindControl::Query.into()
                    } else {
                        Key::Files
                    });
                }
                Destination::Files => return Some(Key::FilesFilter),
                Destination::Control(key) => {
                    if let Key::Tab(id) = key
                        && !strip.contains(view.rows(), id)
                    {
                        return overflow_return(&view, &strip.fit);
                    }
                    return Some(
                        if self.accepts(self.epoch, key) && self.file_key_visible(key) {
                            key
                        } else if self.files.mode != PanelMode::Closed {
                            Key::FilesFilter
                        } else {
                            Key::SampleCommands
                        },
                    );
                }
            };
            if self.search.panel.mode == PanelMode::Sheet
                && view.close_confirmation().is_none()
                && !self.overflow
            {
                return Some(FindControl::Query.into());
            }
            let key = match target {
                Focus::CancelClose => Key::Cancel,
                Focus::Empty => {
                    self.overflow = false;
                    empty_reset(self.files.mode)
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
                Key::FilesFilter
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
        if self.search.panel.mode == PanelMode::Sheet {
            return (!self
                .focused_key(window)
                .is_some_and(|key| self.accepts(self.epoch, key)))
            .then_some(FindControl::Query.into());
        }
        if self.search.results()
            && self.search.panel.mode == PanelMode::Closed
            && matches!(self.focused_key(window), Some(Key::Find(control)) if control != FindControl::Open && control != FindControl::Reading && control != FindControl::Back)
        {
            return Some(FindControl::Open.into());
        }
        if self.focused_key(window) == Some(FindControl::SearchProgress.into())
            && !self.search.accepts(FindControl::SearchProgress)
        {
            return Some(FindControl::Query.into());
        }
        if self.files.mode == PanelMode::Closed
            && self.focused_key(window).is_some_and(files_panel_key)
        {
            return Some(Key::Files);
        }
        if self.files.mode == PanelMode::Sheet
            && !self
                .focused_key(window)
                .is_some_and(|key| self.accepts(self.epoch, key))
        {
            return Some(Key::FilesFilter);
        }
        // A resize can retire the currently focused tab or the overflow trigger.
        let active = view.active()?;
        if let Some(key) = self.focused_key(window) {
            match key {
                Key::Tab(id) | Key::TabClose(id) if !strip.contains(view.rows(), id) => {
                    return Some(Key::Overflow);
                }
                Key::Overflow if !strip.overflow() => {
                    return Some(Key::Tab(active));
                }
                _ => {}
            }
        }
        None
    }
}

fn empty_reset(files: PanelMode) -> Key {
    if files == PanelMode::Closed {
        Key::Reset
    } else {
        Key::FilesReset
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
        && (files == PanelMode::Sheet
            || (files == PanelMode::Dock && (collection_row(origin) || origin == Key::FilesReset)))
    {
        return match origin {
            Key::Close(target) if target == id => origin,
            _ => Key::Row(id),
        };
    }
    if single {
        if matches!(id, DocumentId::Recovered(_)) && origin == Key::Tab(id) {
            return FindControl::Reading.into();
        }
        return Key::SingleClose(id);
    }
    if !tab_visible && files != PanelMode::Sheet {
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

fn overflow_return(view: &View<'_>, fit: &pell_design::placement::tabs::Fit) -> Option<Key> {
    use pell_design::placement::tabs::Fit;
    Some(match fit {
        Fit::Hidden => view.active().map_or(Key::Reset, Key::SingleClose),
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

fn quick_find_width(room: Pixels) -> Pixels {
    room.min(px(316.))
}

fn quick_find_overlaps_commands(
    pane: Pixels,
    clearance: Pixels,
    edge: Pixels,
    client: Pixels,
) -> bool {
    let quick_right = clearance + quick_find_width((pane - 2. * clearance).max(px(0.)));
    let menu_left = pane - edge - session::sample_menu_width(client, edge);
    quick_right > menu_left
}

#[test]
fn commands_hide_quick_find_only_where_their_footprints_intersect() {
    assert!(quick_find_overlaps_commands(
        px(430.),
        px(10.),
        px(4.),
        px(430.)
    ));
    assert!(!quick_find_overlaps_commands(
        px(930.),
        px(14.),
        px(14.),
        px(930.)
    ));
    assert!(quick_find_overlaps_commands(
        px(430.),
        px(14.),
        px(14.),
        px(930.)
    ));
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
fn compact_sample_labels_leave_a_gap_beside_find_and_back() {
    let measure = |label: &str| px(7. * label.len() as f32);
    let find = footer_width(
        px(4.),
        &["Find", "Back"],
        finder::icons_width(true),
        false,
        measure,
    );
    let room = px(430. - 10. - 4. - large::FOOTER_GAP) - find;
    assert!(
        footer_width(
            px(4.),
            &["One document", "Many documents", "Large"],
            0.,
            true,
            measure
        ) > room
    );
    assert!(footer_width(px(4.), &["One", "Many", "Large"], 0., true, measure) <= room);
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
        if let Action::Find(intent) = action {
            let Some(effect) = scene.activate_find(origin, intent) else {
                return;
            };
            scene.file_state.library.retain_focus();
            scene.file_state.library.retarget();
            scene.finish_find(effect, window, cx);
            if origin == Key::Find(FindControl::Back)
                && scene.search.large.is_none()
                && let Some(offset) = effect.reveal
            {
                scene.search.reading.restore_back(offset);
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
        let reset = matches!(&action, Action::Sample(_) | Action::Large | Action::Reset);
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
        scene.editor_min = chrome.workspace_editor_minimum(
            caption,
            client_width,
            files::trigger_inset(p),
            Strip::overflow_width(client_width),
        );
        if scene.pending.is_none()
            && scene
                .geometry
                .is_some_and(|(size, _, _)| size.width != client_width)
            && scene.files.mode == PanelMode::Dock
            && scene.search.panel.mode == PanelMode::Dock
            && let Some(side) = scene
                .focused_key(window)
                .and_then(|key| scene.focused_panel(key))
        {
            scene.search.active_side = side;
        }
        let layout = scene.search.layout(
            client_width,
            scene.editor_min,
            scene.files_open.then_some(scene.files.preferred),
        );
        let reflow = scene.editor_bounds.replace(layout.editor) != Some(layout.editor);
        let mut reading = workspace::reading(client_width.into(), layout.editor.width());
        let zoom = scene.search.view().reading_state().zoom().factor();
        reading.text *= zoom;
        reading.title *= zoom;
        let quick = scene.search.view().surface() == finder::copy::Surface::Quick;
        let menu_top = px(TOP + GROUP + 2.);
        let guide = px(reading.top);
        let results_mode_changed = scene.search.panel.update_mode(&layout);
        let files_mode_changed = scene.files.update_mode(&layout);
        let geometry = Some((window.viewport_size(), window.scale_factor(), caption));
        let changed_geometry = std::mem::replace(&mut scene.geometry, geometry) != geometry;
        if reflow || changed_geometry {
            scene.search.reflow();
        }
        if files_mode_changed || results_mode_changed || changed_geometry {
            scene.epoch += 1;
            scene.interrupt_drag(window, cx);
        }
        let editor_left = px(layout.editor.start);
        let editor_right = client_width - px(layout.editor.end);
        let lane = chrome.workspace_lane(
            caption,
            client_width,
            layout.editor,
            files::trigger_inset(p),
        );
        let strip = Strip::measure(&scene.documents.view(), p, px(lane.tab_room), window);
        if let Some(trailing) = strip.overflow_trailing(px(lane.tab_left), px(lane.tab_room)) {
            scene.overflow_anchor = Some(trailing);
        }
        if let Some(key) = scene.resolve_focus(&strip, window) {
            scene.scroll_file_popup(key);
            scene.preferred = key;
            window.focus(scene.default_focus(), cx);
        }
        let warning_band = scene.warning_band();
        let bottom = px(60.) + warning_band;
        let height = (window.viewport_size().height - menu_top - bottom).max(px(0.));
        let popup_left = editor_left + edge;
        let popup_room = (px(layout.editor.width()) - 2. * edge).max(px(0.));
        let width = popup_room.min(px(220.));
        let sheet = |side| {
            layout
                .sheet
                .filter(|sheet| sheet.side == side)
                .map(|sheet| sheet.bounds)
        };
        let files_bounds = layout.leading.or_else(|| sheet(panels::Side::Leading));
        let results_bounds = layout.trailing.or_else(|| sheet(panels::Side::Trailing));
        let results_sheet = scene.search.panel.mode == PanelMode::Sheet;
        let header_dismiss = header_dismissal(scene.overflow, scene.files.mode).or_else(|| {
            results_sheet.then(|| {
                (
                    FindControl::Escape.into(),
                    Action::Find(scene.search.view().escape().expect("Results is open")),
                )
            })
        });
        let contained = header_dismiss.is_some();
        let revealed = scene
            .reveal_row(scene.focused_key(window), results_bounds.is_some())
            .map(|key| Reveal {
                key,
                width: if scene.overflow {
                    width
                } else {
                    let bounds = if matches!(key, Key::Find(_)) {
                        results_bounds
                    } else {
                        files_bounds
                    };
                    bounds.map_or(px(0.), |bounds| px(bounds.width()))
                },
                height,
                scale: window.scale_factor(),
                epoch: scene.epoch,
            });
        let reveal = update_reveal(&mut scene.last_reveal, revealed);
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
                && (results_sheet || scene.files.mode == PanelMode::Sheet),
            |root| {
                root.role(Role::Dialog)
                    .aria_label(if results_sheet {
                        finder::copy::RESULTS
                    } else {
                        docs::FILES
                    })
                    .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            },
        );
        let mut header = WorkspaceIslands::from(lane.islands(strip.width().into()));
        if scene.sample.is_none() {
            let left = chrome.new_left();
            header.files = if contained {
                (px(0.), px(0.))
            } else {
                (left, left + px(large::HEADER_WIDTH))
            };
            header.tabs = None;
        }
        header.results_cover_caption = !scene.overflow
            && results_bounds.is_some_and(|bounds| px(bounds.start) <= header.native_edge);
        self.islands.workspace = Some(if passive {
            WorkspaceIslands {
                files: (chrome.leading, chrome.leading),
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
        let height = window.viewport_size().height - warning_band;
        let warning_quick = warning_band > px(0.)
            && quick
            && !contained
            && px(layout.editor.width()) <= px(pell_design::placement::COMPACT_WIDTH);
        let large_reading = scene.search.large.is_some();
        let reading_bottom = {
            let quick_layout = (quick && !contained).then(|| {
                (
                    crate::surfaces::recipe(p, pell_design::appearance::SurfaceRole::Menu)
                        .geometry
                        .inset,
                    scene.search.visible_progress(),
                )
            });
            large::reading_bottom(height, quick_layout)
        };
        let reveal_guide = if !large_reading {
            px(0.)
        } else if warning_quick {
            reading::quick_find_reveal_guide(guide, reading_bottom, px(1.57 * reading.text))
        } else {
            guide
        };
        let reading_height = if !large_reading || warning_quick {
            reading_bottom.max(px(0.))
        } else {
            height
        };
        let end_clearance = if large_reading {
            reading::end_clearance(
                reading_height,
                if warning_quick {
                    reveal_guide
                } else {
                    reading_bottom
                },
            )
        } else {
            px(0.)
        };
        let reading_top = if large_reading {
            px(0.)
        } else {
            guide.max(client_start + px(8.))
        };
        let unwrapped = !scene.search.wrap;
        let (pane_left, pane_right) = reading_insets(layout.editor, &reading, unwrapped);
        let current_match = (!large_reading)
            .then(|| {
                scene
                    .search
                    .highlights()
                    .find_map(|(range, current)| current.then_some(range))
            })
            .flatten();
        let raw = scene
            .search
            .large
            .as_ref()
            .and_then(|large| large.raw_layout(guide, reading_bottom));
        let mut paragraphs = Vec::new();
        let document = if scene.search.large.is_some() {
            ui.large_document(&mut paragraphs, raw.as_ref())
        } else if confirmation.is_some() && active.is_none() {
            div()
        } else {
            ui.document(active, &view, &reading, &mut paragraphs)
        };
        let page = div()
            .id("workspace-reading")
            .absolute()
            .left(pane_left)
            .right(pane_right)
            .top(reading_top)
            .bottom(window.viewport_size().height - reading_height.max(reading_top))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .when(!scene.search.wrap, |page| {
                page.overflow_x_scroll().items_start()
            })
            .when(show_find, |page| {
                page.track_scroll(&display_scroll(&scene.search.reading.scroll, passive))
            })
            .when(
                active.is_some() && !contained && confirmation.is_none(),
                |page| {
                    page.track_focus(&scene.focus[&FindControl::Reading.into()])
                        .role(Role::Group)
                        .aria_label(finder::copy::READING)
                        .when(ui.keyboard, |page| {
                            controls::keyboard_cue(
                                page,
                                true,
                                p,
                                ButtonKind::Quiet,
                                &scene.focus[&FindControl::Reading.into()],
                            )
                        })
                },
            )
            .when(contained || confirmation.is_some(), |page| {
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
        // The text clip leaves room for stationary controls. Keep the pane's
        // wheel target across the gutters and the gaps around those controls.
        let renderer = div()
            .absolute()
            .inset_0()
            .left(editor_left)
            .right(editor_right)
            .child(page)
            .when(!large_reading && !passive && !contained, |pane| {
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
                            !large_reading || warning_quick,
                            unwrapped,
                            current_match,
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
        let root = root.when(!contained, |root| {
            let clearance = edge.max(px(10.));
            let room = (px(layout.editor.width()) - 2. * clearance).max(px(0.));
            let back = show_find.then(|| ui.back()).flatten();
            let find_labels = if back.is_some() {
                &[finder::copy::FIND, finder::copy::BACK_SHORT][..]
            } else {
                &[finder::copy::FIND][..]
            };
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
            let find_width = active.map_or(px(0.), |_| {
                footer_width(
                    inset,
                    find_labels,
                    finder::icons_width(back.is_some()),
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
            ) > px(layout.editor.width()) - clearance - edge - find_width;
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
                    .when(active.is_some(), |footer| {
                        footer.child(
                            island(p)
                                .flex_none()
                                .flex_nowrap()
                                .child(ui.find_trigger())
                                .children(back),
                        )
                    })
                    .child(
                        div()
                            .id("workspace-samples")
                            .ml_auto()
                            .flex_none()
                            .child(ui.samples(compact_samples)),
                    ),
            )
            .when(
                active.is_some()
                    && quick
                    && show_find
                    && !(scene.sample_commands
                        && quick_find_overlaps_commands(
                            px(layout.editor.width()),
                            clearance,
                            edge,
                            client_width,
                        )),
                |root| {
                    root.child(
                        div()
                            .absolute()
                            .left(editor_left + clearance)
                            .bottom(bottom + px(GROUP + large::FOOTER_GAP))
                            .child(ui.quick_find(room)),
                    )
                },
            )
            .when(active.is_some() && show_find, |root| {
                root.child(
                    ui.position_markers()
                        .absolute()
                        .right(editor_right + px(15.))
                        .top(px(reading.top))
                        .bottom(px(90.) + warning_band)
                        .w(px(16.)),
                )
            })
        });
        let root = root.when(results_sheet && !scene.overflow, |root| {
            let (key, action) = header_dismiss.as_ref().expect("Results sheet dismissal");
            root.child(ui.popup_backdrop(client_start, *key, action.clone()))
        });
        let root = root.when(!scene.overflow, |root| {
            root.when_some(results_bounds, |root, bounds| {
                root.child(ui.results_panel(bounds, client_start, menu_top, window))
            })
        });
        let root = if scene.overflow {
            // While the trigger is hidden at a wider size, retain its last edge.
            let trailing = scene.overflow_anchor.unwrap_or(popup_left + popup_room);
            let left = (trailing - width).clamp(popup_left, popup_left + (popup_room - width));
            ui.with_escape(
                root.child(ui.popup_backdrop(client_start, Key::Dismiss, Action::DismissOverflow))
                    .child(ui.overflow(&view, left, menu_top, width, height)),
                Key::Dismiss,
                Action::DismissOverflow,
            )
        } else if let Some(bounds) = files_bounds {
            let sheet = scene.files.mode == PanelMode::Sheet;
            let root = root.when(sheet, |root| {
                root.child(ui.popup_backdrop(client_start, Key::DismissFiles, Action::DismissFiles))
            });
            let panel = ui.files_panel(&view, bounds, client_start, menu_top, window);
            if sheet {
                ui.with_escape(root.child(panel), Key::DismissFiles, Action::DismissFiles)
            } else {
                root.child(ui.with_escape(panel, Key::DismissFiles, Action::DismissFiles))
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
                    layer.child(ui.files_trigger(header.files.0, px(0.), chrome.button))
                })
                .when(scene.sample.is_none() && !contained, |layer| {
                    layer.child(
                        div()
                            .absolute()
                            .left(header.files.0)
                            .w(header.files.1 - header.files.0)
                            .child(ui.large_presentation()),
                    )
                })
                .when_some(header.tabs, |layer, (left, right)| {
                    layer.child(
                        div()
                            .absolute()
                            .left(left)
                            .top_0()
                            .w(right - left)
                            .child(strip.render(&ui, &view, window)),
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
            layout.sheet.map(|sheet| px(sheet.bounds.end)),
        );
        let strip_x = header.tabs.map_or(header.files.0, |(left, right)| {
            strip.active_tab_left(left, right)
        });
        let strip_anchor = gpui::point(strip_x, top + px(GROUP));
        let application = application
            .child(ui.file_popup(root, client_start, strip_anchor, window))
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
        self.action_with_touch(element, key, action, None)
    }

    fn action_with_touch(
        &self,
        element: Stateful<Div>,
        key: Key,
        action: Action,
        hidden_touch: Option<Action>,
    ) -> Stateful<Div> {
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
                            let action = if matches!(event, ClickEvent::Touch(_)) {
                                hidden_touch.as_ref().unwrap_or(&action)
                            } else {
                                &action
                            };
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
        view: &View<'_>,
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
                .when(empty_reset(self.scene.files.mode) == Key::Reset, |empty| {
                    empty.child(
                        self.button(Key::Reset, docs::RESET, ButtonKind::Normal, Action::Reset)
                            .child(docs::RESET),
                    )
                });
        };
        let source = self.scene.search.document_text(row);
        let (title, body) = reading_content(source);
        let heading_name = title;
        let (title, layout) = self.search_text(source, title);
        paragraphs.push(layout);
        let mut identity = div()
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
        let single = view.rows().len() == 1;
        if single
            && self.scene.files.mode != PanelMode::Sheet
            && self.scene.search.panel.mode != PanelMode::Sheet
            && let Some(decision) = view.close(row.id)
        {
            identity = identity.child(self.close(Key::SingleClose(row.id), row, decision));
        }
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
            .when(single, |document| {
                let p = self.p;
                document.child(
                    div()
                        .id("single-document-identity")
                        .role(Role::Group)
                        .font_family("Georgia")
                        .aria_label(row.accessible_name())
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .flex()
                        .flex_col()
                        .tooltip(move |_, cx| cx.new(|_| strip::TabHint(row, p)).into())
                        .child(strip::filename(row.title))
                        .child(
                            div()
                                .text_color(gpui::rgb(p.quiet))
                                .child(singleton_origin(row)),
                        ),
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
                        div()
                            .when(!self.scene.search.wrap, |line| line.whitespace_nowrap())
                            .child(reading::WholeLines::new(text))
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

fn singleton_origin(row: Row) -> String {
    row.details()
}

#[test]
fn closing_to_the_dirty_duplicate_keeps_its_singleton_identity() {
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
    assert_eq!(singleton_origin(row), "Island station · Modified");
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
        Key::SingleClose(id),
        Key::Sample(Sample::Single),
        Key::Overflow,
    ] {
        assert!(accepts(false, false, key));
        assert!(!accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    for key in [Key::Row(id), Key::Dismiss] {
        assert!(accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    assert!(!accepts(false, true, Key::Close(id)));
    assert!(accepts(true, true, Key::Cancel));
    assert!(accepts(true, true, Key::Discard));
    assert!(!accepts(false, true, Key::Discard));
}

#[test]
fn files_sheet_contains_actions_but_the_dock_coexists_with_the_strip() {
    let row = Key::Row(DocumentId::IslandNotes);
    let tab = Key::Tab(DocumentId::IslandNotes);
    for (mode, tab_available, splitter_available) in [
        (PanelMode::Dock, true, true),
        (PanelMode::Sheet, false, false),
    ] {
        assert!(surface_accepts(false, false, mode, false, row));
        assert_eq!(
            surface_accepts(false, false, mode, false, tab),
            tab_available
        );
        assert_eq!(
            surface_accepts(false, false, mode, false, Key::Splitter),
            splitter_available
        );
        assert!(!surface_accepts(false, false, mode, false, Key::FilesReset));
        assert!(!surface_accepts(
            false,
            true,
            mode,
            false,
            Key::DismissFiles
        ));
        assert!(!surface_accepts(true, false, mode, false, row));
    }
}

#[test]
fn empty_workspace_offers_one_reset_for_its_visible_surface() {
    for mode in [PanelMode::Closed, PanelMode::Dock, PanelMode::Sheet] {
        let reset = empty_reset(mode);
        for key in [Key::Reset, Key::FilesReset] {
            assert_eq!(surface_accepts(false, false, mode, true, key), key == reset);
        }
    }
}

#[test]
fn the_empty_files_sheet_keeps_reset_and_filter_in_its_focus_order() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.files.mode = PanelMode::Sheet;
    let close = scene
        .documents
        .view()
        .close(DocumentId::HarborNotes)
        .expect("single document");
    assert!(scene.change(Action::Decide(close), Key::Row(DocumentId::HarborNotes)));
    assert!(scene.accepts(scene.epoch, Key::FilesReset));
    assert!(!scene.accepts(scene.epoch, Key::Reset));
    let keys = scene.files_sheet_keys();
    assert_eq!(
        cycle_focus(&keys, Some(Key::FilesReset), false),
        Key::Recovery
    );
    assert_eq!(
        cycle_focus(&keys, Some(Key::Recovery), true),
        Key::FilesReset
    );
    assert_eq!(
        cycle_focus(&keys, Some(Key::DismissFiles), false),
        Key::FilesFilter
    );
}

#[test]
fn files_focus_tracks_the_document_through_reorder_and_dirty_close() {
    use DocumentId::{HarborNotes, IslandNotes};

    let mut documents = Collection::new(Sample::Many);
    let move_up = documents
        .view()
        .move_earlier(IslandNotes)
        .expect("adjacent duplicate");
    assert_eq!(
        documents.activate_with_focus(move_up),
        Some(Focus::Row(IslandNotes))
    );
    assert_eq!(documents.view().active(), Some(HarborNotes));

    let close_key = Key::Close(IslandNotes);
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
    assert_eq!(
        resolve_document_row(
            &documents.view(),
            IslandNotes,
            close_key,
            PanelMode::Dock,
            &mut false,
            false
        ),
        close_key
    );
    assert!(!documents.activate(close));

    let close = documents.view().close(IslandNotes).expect("fresh close");
    assert!(documents.activate(close));
    let confirmation = documents
        .view()
        .close_confirmation()
        .expect("pending close");
    assert_eq!(
        documents.activate_with_focus(confirmation.discard),
        Some(Focus::Row(HarborNotes))
    );
    assert_eq!(
        resolve_document_row(
            &documents.view(),
            HarborNotes,
            close_key,
            PanelMode::Dock,
            &mut false,
            false
        ),
        Key::Row(HarborNotes)
    );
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
        (PanelMode::Sheet, Key::Row(survivor)),
        (PanelMode::Closed, Key::SingleClose(survivor)),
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
        assert!(surface_accepts(false, overflow, mode, false, key));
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

        let fail = scene
            .documents
            .view()
            .fail_checkpoint()
            .expect("fail backup");
        assert!(scene.change(Action::Checkpoint(fail), Key::FailCheckpoint));
        let hit = Key::Find(FindControl::Hit(0));
        assert_eq!(scene.reveal_row(None, true), Some(hit));
        assert_eq!(scene.reveal_row(None, true), None);

        let manual = gpui::point(px(0.), px(-70.));
        scene.search.panel.scroll.set_offset(manual);
        let quit = scene
            .documents
            .view()
            .quit_sample()
            .expect("quit Many sample");
        assert!(scene.change(Action::Decide(quit), Key::QuitSample));
        assert_eq!(scene.shows_document_find(true), shows_passive_results);
        assert_eq!(scene.reveal_row(Some(hit), true), None);
        let preview = display_scroll(&scene.search.panel.scroll, true);
        assert_eq!(preview.offset(), manual);
        preview.set_offset(gpui::point(px(0.), px(0.)));
        assert_eq!(scene.search.panel.scroll.offset(), manual);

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
            display_scroll(&scene.search.panel.scroll, false).offset(),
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
    scene.search.panel.mode = PanelMode::Sheet;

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
fn sample_commands_reach_empty_and_reset_without_changing_samples() {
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
    assert!(!scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.accepts(scene.epoch, Key::Reset));
    assert!(matches!(
        scene.pending,
        Some(Destination::Document(Focus::Empty, _))
    ));
    assert!(scene.change(Action::Reset, Key::Reset));
    assert_eq!(scene.documents.view().rows().len(), 1);
    assert!(scene.accepts(scene.epoch, Key::SampleCommands));
}
