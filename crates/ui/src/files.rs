//! Writes run one at a time. Reads continue in the background.
#[cfg(test)]
mod close;
mod notices;
pub(crate) use notices::Notices;
mod placement;
mod review;

use super::{
    ButtonKind, Host, Palette, Screen, controls,
    desktop::Mount,
    empty::PickerReturn,
    frame,
    icon::{Icon, IconSize, icon, lead, text_lead},
    modal, viewport,
};
use gpui::{
    Bounds, Context, Div, FocusHandle, FontWeight, Pixels, Render, Role, ScrollHandle, Size,
    Stateful, Window, div, point, prelude::*, px, rgb, size,
};
use pell_design::appearance::{MENU_GROUP_GAP, MENU_ROW_PADDING, SurfaceRole, type_size};
use pell_views::operations::{
    Continuation, FileCommand, FileCompletion, FileDelivery, FileError, FileJob, FileKind,
    FileLifecycle, FileMenu, FilePhase, FileScope, FileTarget, OpenReply, OpenResult, OpenWork,
    PickerCompletion,
};
use pell_views::presentation::{
    ClipboardReply, CloseRequest, FileFact, FileFacts, Intent, NoteIdentity,
    files::{Comparison, FileDetails, Opened, SaveRefusal, labels as text},
    sidebar::{BrowseError, EntryKind},
};
use pell_views::tool::Tool;
use pell_views::window::browser::PathTarget;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathAction {
    Copy,
    CopyRelative,
    Reveal,
}

impl PathAction {
    pub(super) fn available(self, kind: EntryKind, clipboard: bool) -> bool {
        match (self, kind) {
            (_, EntryKind::Unavailable) => false,
            (Self::Reveal, EntryKind::Link) => cfg!(target_os = "macos"),
            (Self::Reveal, _) => cfg!(any(target_os = "macos", windows)),
            _ => clipboard,
        }
    }

    pub(super) fn shortcut(key: &gpui::Keystroke) -> Option<Self> {
        let m = key.modifiers;
        if m.function {
            return None;
        }
        if cfg!(target_os = "macos") && m.alt && m.platform && !m.control && !m.shift {
            // GPUI derives the key from the Command layout, without Option.
            return match key.key.as_str() {
                "c" => Some(Self::Copy),
                "r" => Some(Self::Reveal),
                _ => None,
            };
        }
        (cfg!(any(windows, target_os = "linux"))
            && m.control
            && m.shift
            && !m.alt
            && !m.platform
            && key.key == "c")
            .then_some(Self::Copy)
    }
}

#[cfg(windows)]
fn ordinary_windows_path(path: &Path) -> Option<std::path::PathBuf> {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return None;
    };
    let mut ordinary = match prefix.kind() {
        Prefix::VerbatimDisk(drive) => {
            std::path::PathBuf::from(format!("{}:\\", char::from(drive)))
        }
        Prefix::VerbatimUNC(server, share) => {
            let (server, share) = (server.to_str()?, share.to_str()?);
            pell_views::presentation::sidebar::validate_name(server).ok()?;
            pell_views::presentation::sidebar::validate_name(share).ok()?;
            std::path::PathBuf::from(format!(r"\\{server}\{share}"))
        }
        _ => return None,
    };
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        pell_views::presentation::sidebar::validate_name(name.to_str()?).ok()?;
        ordinary.push(name);
    }
    // Keep an extended spelling when ordinary Win32 path length would
    // make it unusable or the native name would be interpreted differently.
    use std::os::windows::ffi::OsStrExt;
    (ordinary.as_os_str().encode_wide().count() < 260).then_some(ordinary)
}

fn copy_path_text(path: &Path) -> Option<String> {
    #[cfg(windows)]
    if let Some(ordinary) = ordinary_windows_path(path) {
        return ordinary.to_str().map(str::to_owned);
    }
    path.to_str().map(str::to_owned)
}

fn reveal_missing(path: &Path, name: &str) -> String {
    let Some(parent) = path.parent() else {
        return text::reveal_failed(name);
    };
    let label = CloseRequest::native_label(parent.file_name().unwrap_or(parent.as_os_str()));
    text::reveal_missing(name, &label)
}

#[test]
fn path_reveal_names_the_items_actual_parent() {
    let deeper = Path::new("Field notes").join("Harbor");
    assert_eq!(
        reveal_missing(&deeper.join("Tides.md"), "Tides.md"),
        "Tides.md is no longer in Harbor. Refresh Files."
    );
    assert_eq!(
        reveal_missing(&deeper, "Harbor"),
        "Harbor is no longer in Field notes. Refresh Files."
    );
}

#[test]
fn path_shortcuts_use_the_exact_platform_modifiers() {
    let action = |key| PathAction::shortcut(&gpui::Keystroke::parse(key).expect("key"));
    assert_eq!(
        action("alt-cmd-c"),
        cfg!(target_os = "macos").then_some(PathAction::Copy)
    );
    assert_eq!(
        action("alt-cmd-r"),
        cfg!(target_os = "macos").then_some(PathAction::Reveal)
    );
    assert_eq!(
        action("ctrl-shift-c"),
        cfg!(any(windows, target_os = "linux")).then_some(PathAction::Copy)
    );
    for key in [
        "cmd-c",
        "ctrl-c",
        "ctrl-shift-r",
        "ctrl-alt-shift-c",
        "alt-cmd-shift-c",
    ] {
        assert_eq!(action(key), None, "{key}");
    }
}

#[cfg(all(test, windows))]
#[test]
fn path_copy_keeps_the_windows_prefix_when_it_changes_meaning() {
    let copied = |path| copy_path_text(Path::new(path)).expect("path text");
    assert_eq!(
        copied(r"\\?\C:\Field notes\Blå.md"),
        r"C:\Field notes\Blå.md"
    );
    assert_eq!(
        copied(r"\\?\UNC\server\share\Lake.md"),
        r"\\server\share\Lake.md"
    );
    for path in [
        r"\\?\C:\Note.md ",
        r"\\?\C:\con.md",
        r"\\?\C:\alpha\..\Note.md",
    ] {
        assert_eq!(copied(path), path);
    }
}

pub(super) struct Panel {
    pub focus: FocusHandle,
    previous: FocusHandle,
    actions: [FocusHandle; FileCommand::ALL.len()],
    details: FocusHandle,
    close: FocusHandle,
    back: FocusHandle,
    menu: FileMenu,
    previous_was_file: bool,
    showing_destination: bool,
    scroll: ScrollHandle,
    revealed: Cell<Option<ActionReveal>>,
    comparison: Option<Comparison>,
    /// The comparison has yet to scroll to its first change.
    reveal_change: Rc<Cell<bool>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ActionReveal {
    pub item: usize,
    pub viewport: Size<Pixels>,
    pub generation: u64,
    pub row_height: Pixels,
}

/// The item to scroll to when focus or the space around it changed. Redraws
/// after a manual scroll repeat the same state and leave the menu alone.
pub(super) fn reveal_action(
    previous: &Cell<Option<ActionReveal>>,
    focused: Option<ActionReveal>,
    pressing: bool,
) -> Option<usize> {
    let before = previous.replace(focused);
    focused
        .filter(|&action| before != Some(action) && !pressing)
        .map(|action| action.item)
}

/// A new key ends an unfinished press. Repeats of Enter or Space belong to it.
pub(super) fn retire_press<T>(pending: &mut Option<T>, event: &gpui::KeyDownEvent) {
    if !super::repeated_activation(event) {
        *pending = None;
    }
}

fn reveal_focused_row(
    scroll: &ScrollHandle,
    previous: &Cell<Option<ActionReveal>>,
    focused: Option<ActionReveal>,
    pressing: bool,
) {
    if let Some(item) = reveal_action(previous, focused, pressing) {
        // GPUI reveals the measured child before registering its hit target.
        scroll.scroll_to_item(item);
    }
}

fn file_card(id: impl Into<gpui::ElementId>, p: Palette, fit: &placement::Fit) -> Stateful<Div> {
    modal::menu_card(id, p)
        .absolute()
        .top_0()
        .left_0()
        .w(fit.width())
        .max_h(fit.max_height())
        .occlude()
        .text_size(px(pell_design::LABEL_SIZE))
        .text_color(rgb(p.ink))
}

pub(super) fn reading_offset(
    key: &str,
    offset: Pixels,
    page: Pixels,
    limit: Pixels,
) -> Option<Pixels> {
    let next = match key {
        "pageup" => offset + page,
        "pagedown" => offset - page,
        "home" => px(0.),
        "end" => -limit,
        _ => return None,
    };
    Some(next.clamp(-limit, px(0.)))
}

const DETAILS_LINE_HEIGHT: f32 = 21.;
const DETAILS_PADDING: f32 = 4.;
const DETAILS_LABEL_WIDTH: f32 = 68.;

pub(super) fn details_scroll_budget(
    card_height: Pixels,
    card_inset: f32,
    row_height: Pixels,
) -> Pixels {
    let chrome = row_height + px(MENU_GROUP_GAP + 2. * (card_inset + DETAILS_PADDING));
    let available = (card_height - chrome).max(px(0.));
    let line = px(DETAILS_LINE_HEIGHT);
    (available / line).floor() * line
}

fn destination_body(
    style: controls::MenuStyle,
    details: &FileDetails<'_>,
    state: &'static str,
    failure: Option<Stateful<Div>>,
    facts: Option<FileFacts>,
    scroll: &ScrollHandle,
    card_height: Pixels,
) -> Div {
    let p = style.palette;
    let inset = super::surfaces::recipe(p, SurfaceRole::Menu).geometry.inset;
    div().py(px(DETAILS_PADDING)).flex_none().child(
        div()
            .relative()
            .child(
                div()
                    .id("destination-body")
                    .max_h(details_scroll_budget(card_height, inset, style.row_height))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .px(px(MENU_ROW_PADDING))
                    .line_height(px(DETAILS_LINE_HEIGHT))
                    .child(gpui::text!(
                        id = "destination-file",
                        details.identity.name.clone()
                    ))
                    .child(
                        div()
                            .text_color(rgb(p.quiet))
                            .child(gpui::text!(id = "destination-state", state)),
                    )
                    .children(failure)
                    .child(div().text_color(rgb(p.quiet)).child(gpui::text!(
                        id = "destination-location",
                        details.location_label()
                    )))
                    .child(gpui::text!(
                        id = "file-destination",
                        details.destination_label()
                    ))
                    .children(
                        facts
                            .into_iter()
                            .flatten()
                            .map(|fact| fact_row(p, fact, DETAILS_LABEL_WIDTH)),
                    ),
            )
            .child(scroll_cue(p, scroll)),
    )
}

/// Label and value are separate text nodes, read in order.
pub(super) fn fact_row(p: Palette, fact: FileFact, label_width: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(MENU_ROW_PADDING))
        .child(
            div()
                .flex_none()
                .w(px(label_width))
                .text_color(rgb(p.quiet))
                .child(gpui::text!(id = (fact.id, 0usize), fact.label)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .child(gpui::text!(id = (fact.id, 1usize), fact.value)),
        )
}

pub(super) fn scroll_cue(p: Palette, scroll: &ScrollHandle) -> impl IntoElement {
    let scroll = scroll.clone();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if let Some(thumb) = viewport::scroll_thumb(
                bounds,
                bounds.size.height,
                scroll.max_offset().y,
                -scroll.offset().y,
            ) {
                viewport::paint_scroll_thumb(thumb, p.quiet, window);
            }
        },
    )
    .absolute()
    .top_0()
    .bottom_0()
    .right(viewport::SCROLL_THUMB_INSET)
    .w(viewport::SCROLL_THUMB_WIDTH)
}

#[derive(Clone, Copy)]
enum MenuNavigation {
    Forward,
    Backward,
    First,
    Last,
}

impl MenuNavigation {
    fn for_key(key: &gpui::Keystroke, showing_destination: bool) -> Option<Self> {
        if super::is_traversal(key) {
            return Some(if key.modifiers.shift {
                Self::Backward
            } else {
                Self::Forward
            });
        }
        if key.modifiers.modified() {
            return None;
        }
        match key.key.as_str() {
            "up" => Some(Self::Backward),
            "down" => Some(Self::Forward),
            "home" if !showing_destination => Some(Self::First),
            "end" if !showing_destination => Some(Self::Last),
            _ => None,
        }
    }

    fn index(self, current: Option<usize>, count: usize) -> Option<usize> {
        let last = count.checked_sub(1)?;
        Some(match (self, current) {
            (Self::Forward, Some(index)) => (index + 1) % count,
            (Self::Backward, Some(index)) => (index + last) % count,
            (Self::First | Self::Forward, _) => 0,
            (Self::Last | Self::Backward, _) => last,
        })
    }
}

pub(super) const FILE_BUTTON: super::ControlId = ("file-state", 0);

struct FileHint(Palette, String);

impl Render for FileHint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::icon::pointer_hint(self.0, Some(self.1.clone()), window, cx)
    }
}

pub(super) fn failure(kind: FileKind, error: FileError) -> &'static str {
    match error {
        FileError::Read => text::OPEN_FAILED,
        FileError::Write => text::SAVE_FAILED,
        FileError::Exists => text::NAME_TAKEN,
        FileError::Invalid => text::UNSUPPORTED_CHARACTERS,
        FileError::Stale if kind == FileKind::Open => text::OPEN_AGAIN,
        FileError::Stale => text::DOCUMENT_CHANGED,
        FileError::Missing => text::FILE_MISSING,
        FileError::Unreadable => text::CANNOT_COMPARE,
        FileError::UnsupportedTarget => text::CANNOT_REPLACE,
        FileError::OwnMoved => text::OWN_FILE,
        FileError::OpenElsewhere => text::OTHER_TAB,
        FileError::Unverified if kind == FileKind::Open => text::OPEN_UNVERIFIED,
        FileError::Unverified => text::TABS_UNCHECKED,
        FileError::NoSpace
        | FileError::Denied
        | FileError::InUse
        | FileError::CannotReplace
        | FileError::Unclear(_)
        | FileError::Gone
        | FileError::EarlierVersion => error.message(),
        FileError::Busy if kind == FileKind::Open => text::FILES_BUSY,
        FileError::Busy
        | FileError::Unavailable
        | FileError::Conflict
        | FileError::UnsupportedFile
        | FileError::Ambiguous
        | FileError::ChangedWhileOpening => error.message(),
    }
}

pub(super) fn feedback(phase: &FilePhase) -> Option<&'static str> {
    match phase {
        FilePhase::Working { kind, .. } => Some(match kind {
            FileKind::Open => text::OPENING,
            FileKind::Save | FileKind::SaveAs => text::SAVING,
        }),
        FilePhase::Failed { kind, error, .. } => Some(failure(*kind, *error)),
        FilePhase::Idle | FilePhase::Menu | FilePhase::Picking(_) => None,
    }
}

fn feedback_icon(phase: &FilePhase) -> Icon {
    match phase {
        FilePhase::Failed { .. } => Icon::Warning,
        _ => Icon::Loading,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuItem {
    Command(FileCommand),
    Identity,
    Details,
    Close,
    Rule,
}

fn menu_items(commands: impl Iterator<Item = FileCommand>, identity: bool) -> Vec<MenuItem> {
    let mut commands = commands.peekable();
    let mut items = Vec::new();
    while commands
        .peek()
        .is_some_and(|command| matches!(command, FileCommand::New | FileCommand::Open))
    {
        items.extend(commands.next().map(MenuItem::Command));
    }
    if identity {
        if !items.is_empty() {
            items.push(MenuItem::Rule);
        }
        items.push(MenuItem::Identity);
    }
    if commands.peek().is_some() && !items.is_empty() {
        items.push(MenuItem::Rule);
    }
    items.extend(commands.map(MenuItem::Command));
    if identity {
        items.extend([MenuItem::Rule, MenuItem::Details, MenuItem::Close]);
    }
    items
}

/// A save replaces the menu's rows with its progress and holds their keys.
/// File details stays in place, so its own keys keep working.
fn save_holds_keys(phase: &FilePhase, showing_destination: bool) -> bool {
    phase.is_busy() && !showing_destination
}

/// What takes focus when File details closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsReturn {
    /// The row that opened the details.
    Row,
    /// The card itself, while save progress replaces its rows.
    Card,
}

impl DetailsReturn {
    fn new(phase: &FilePhase) -> Self {
        if phase.is_busy() {
            Self::Card
        } else {
            Self::Row
        }
    }
}

/// What holds focus after a reading key scrolls the open panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadingFocus {
    /// Back stays above the text that scrolls, so Enter and Space can use it.
    Back,
    /// A menu row can scroll out of view, where Enter must not activate it. Tab
    /// returns to the rows.
    Card,
}

impl ReadingFocus {
    fn new(showing_destination: bool) -> Self {
        if showing_destination {
            Self::Back
        } else {
            Self::Card
        }
    }
}

/// File details shows the phase or the tab's recorded feedback.
/// Progress is already part of the save state.
fn details_failure(phase: &FilePhase, kept: Option<&'static str>) -> Option<&'static str> {
    match phase {
        FilePhase::Failed { .. } => feedback(phase),
        _ => None,
    }
    .or(kept)
}

/// Whether a failed save leaves the open menu or details and their focus alone.
/// A comparison needs an answer, so it replaces both.
fn failure_keeps_page(menu: bool, details: bool, review: bool) -> bool {
    (menu || details) && !review
}

fn save_command(command: FileCommand, authorized: bool) -> FileCommand {
    match (command, authorized) {
        (FileCommand::Save, false) => FileCommand::SaveAs,
        _ => command,
    }
}

/// Draw the File face. The caller places it and decides whether it responds.
pub(super) fn file_face(
    button: Stateful<Div>,
    p: Palette,
    file: NoteIdentity,
    warning: bool,
    ink: u32,
    chrome: super::chrome::Chrome,
) -> Stateful<Div> {
    button
        .relative()
        .flex_none()
        .h(px(pell_design::CONTROL_HEIGHT))
        .min_w(chrome.file_face)
        .w(chrome.file_face)
        .px(px(if chrome.compact_file { 0. } else { 6. }))
        .gap(px(5.))
        .child(icon(
            file.state_icon(warning),
            IconSize::Medium,
            if warning { p.danger } else { ink },
        ))
        .when(!chrome.compact_file, |el| {
            el.child(filename_line(file.name))
        })
}

impl Host {
    pub(super) fn file_button(
        &mut self,
        p: Palette,
        file: NoteIdentity,
        menu: Option<Intent>,
        chrome: super::chrome::Chrome,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let kind = if menu.is_some() {
            ButtonKind::Quiet
        } else {
            ButtonKind::Disabled
        };
        let keyboard = self.tab_navigation;
        let description = match self.sessions.active() {
            Some(Screen::Example(p)) => {
                let destination = match self.displayed_phase() {
                    Some(FilePhase::Working {
                        kind: FileKind::Save | FileKind::SaveAs,
                        path,
                    }) => Some(path.as_path()),
                    _ => p.destination(),
                };
                let state = self.file_state(p);
                Some(file_description(state, p.disk_warning(), destination))
            }
            Some(Screen::Inspection(_)) | None => None,
        };
        let warning = self.disk_warning().is_some();
        let hint = description.as_ref().map_or_else(
            || file.title.clone(),
            |description| format!("{} · {description}", file.title),
        );
        let button = super::button(false, cx, p, FILE_BUTTON, text::TITLE, kind)
            .aria_label(text::button_name(&file.name))
            .when_some(description, |el, description| {
                el.aria_description(description)
            })
            .tooltip(move |_, cx| cx.new(|_| FileHint(p, hint.clone())).into())
            .when_some(menu, |button, intent| {
                let focus = self.button_focus(FILE_BUTTON, cx);
                let button = controls::keyboard_cue(button, keyboard, p, kind, focus);
                if intent.is_document() {
                    let button = frame::AccessibleFocus::Button(intent).track(button, focus, cx);
                    frame::document_button(button, FILE_BUTTON, intent, cx)
                } else {
                    button
                        .track_focus(focus)
                        .on_click(cx.listener(move |host, _, window, cx| {
                            host.activate(FILE_BUTTON, intent, window, cx)
                        }))
                }
            });
        let ink = if menu.is_some() { p.ink } else { p.disabled };
        let mut file = file;
        file.modified = self
            .sessions
            .active()
            .is_some_and(Screen::needs_confirmation);
        file_face(button, p, file, warning, ink, chrome)
    }

    pub(super) fn file_scope(&self) -> FileScope {
        self.file_lifecycle.scope()
    }

    /// What a file command would act on now.
    pub(super) fn file_target(&self) -> FileTarget {
        self.sessions.file_source().target(self.file_scope())
    }

    pub(super) fn file_in_flight(&self) -> bool {
        matches!(
            self.file_lifecycle.phase(),
            FilePhase::Picking(_) | FilePhase::Working { .. }
        )
    }

    /// A save outside any leave decision. Its tab can be parked meanwhile.
    fn detached_save(&self) -> bool {
        self.dialog.is_none()
            && self.file_lifecycle.decision().is_none()
            && self.sessions.writer().is_some()
            && matches!(
                self.file_lifecycle.phase(),
                FilePhase::Working {
                    kind: FileKind::Save | FileKind::SaveAs,
                    ..
                }
            )
    }

    /// File work that also prevents switching and navigation.
    pub(super) fn file_locked(&self) -> bool {
        self.settings_open() || (self.file_in_flight() && !self.detached_save())
    }

    /// Refuse an action that must wait for pending reads or a background save.
    pub(super) fn hold_file_work(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.sessions.opening() || self.detached_save();
        if held {
            self.file_notice.transient(&self.sessions);
            self.file_hold = true;
            cx.notify();
        }
        held
    }

    /// The explanation retires with the work that caused it.
    pub(super) fn hold_feedback(&self) -> Option<&'static str> {
        if self.save_retry.is_some() {
            Some(text::SAVE_BUSY)
        } else if !self.file_hold {
            None
        } else if self.sessions.opening() {
            Some(text::FILES_BUSY)
        } else {
            self.detached_save().then_some(text::SAVE_BUSY)
        }
    }

    pub(super) fn save_refusal(&self) -> Option<&SaveRefusal> {
        let Screen::Example(p) = self.sessions.active()? else {
            return None;
        };
        if self.displayed_phase().is_none() {
            return p.save_refusal();
        }
        self.file_lifecycle.save_feedback(p, self.file_failure)
    }

    /// The icon beside [`Self::background_file_feedback`].
    pub(super) fn background_icon(&self) -> Icon {
        if self.displayed_phase().and_then(feedback).is_none()
            && self.save_refusal().is_some()
            && !self.sessions.opening()
        {
            return Icon::Warning;
        }
        self.displayed_phase().map_or(Icon::Loading, feedback_icon)
    }

    /// The phase describes the saving document, which may be in another tab.
    fn displayed_phase(&self) -> Option<&FilePhase> {
        self.sessions
            .writer()
            .is_none_or(|id| Some(id) == self.sessions.active_id())
            .then(|| self.file_lifecycle.phase())
    }

    fn file_state(&self, presenter: &pell_views::presentation::Presenter) -> &'static str {
        match self.displayed_phase() {
            Some(FilePhase::Working {
                kind: FileKind::Save | FileKind::SaveAs,
                ..
            }) => text::SAVING,
            _ => presenter.save_status(),
        }
    }

    fn allows_file(&self, target: FileTarget, command: FileCommand) -> bool {
        target.allows(command, self.sessions.file_source(), self.file_scope())
    }

    pub(super) fn open_menu(
        &mut self,
        invoker: super::ControlId,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_check(cx);
        let target = FileTarget::displayed(intent);
        let file_visible = self.chrome(window).show_identity;
        let menu = if file_visible && invoker == FILE_BUTTON {
            FileMenu::File
        } else {
            FileMenu::leading(file_visible)
        };
        if self.files.is_none() || self.file_in_flight() {
            return;
        }
        if invoker != FILE_BUTTON && self.retire_for_file(target, FileCommand::New, window, cx) {
            self.show_desktop_menu(super::desktop::Page::Start, window, cx);
            return;
        }
        if invoker == FILE_BUTTON {
            if !file_visible {
                return;
            }
            if matches!(self.sessions.active(), Some(Screen::Inspection(_))) {
                if self.menu_details(menu).is_some()
                    && self.retire_for_file(target, FileCommand::New, window, cx)
                {
                    self.begin_panel(menu, window, cx);
                }
                return;
            }
        }
        let Some(command) = self.panel_commands(menu, target).next() else {
            return;
        };
        if self.retire_for_file(target, command, window, cx) {
            self.begin_panel(menu, window, cx);
        }
    }

    fn retire_for_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.allows_file(target, command) {
            return false;
        }
        self.press = None;
        self.end_input(window, cx);
        self.allows_file(target, command)
    }

    fn file_button_focused(&self, window: &Window) -> bool {
        self.buttons
            .get(&FILE_BUTTON)
            .is_some_and(|handle| handle.is_focused(window))
    }

    pub(super) fn begin_panel(
        &mut self,
        menu: FileMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window's input handlers own focus cues across the panel and its
        // invoker. Pointer presses clear them before opening or dismissing it.
        if self.window_empty() {
            // Empty picker attempts report beside the buttons.
            self.file_lifecycle.open_menu();
            self.modal_press = None;
            return;
        }
        self.begin_navigation(menu, window, cx);
    }

    pub(super) fn begin_navigation(
        &mut self,
        menu: FileMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_lifecycle.open_menu();
        self.mount_panel(menu, window, cx);
        window.focus(&self.panel.as_ref().expect("mounted panel").focus, cx);
        cx.notify();
    }

    fn mount_panel(&mut self, menu: FileMenu, window: &Window, cx: &mut Context<Self>) {
        self.modal_press = None;
        let focus = cx.focus_handle().tab_stop(false);
        self.panel = Some(Panel {
            focus,
            actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            details: cx.focus_handle().tab_stop(true),
            close: cx.focus_handle().tab_stop(true),
            back: cx.focus_handle().tab_stop(true),
            menu,
            previous_was_file: self.file_button_focused(window),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            showing_destination: false,
            scroll: ScrollHandle::new(),
            revealed: Cell::new(None),
            comparison: None,
            reveal_change: Rc::default(),
        });
    }

    fn panel_return_focus<'a>(&'a self, panel: &'a Panel, window: &Window) -> &'a FocusHandle {
        if panel.previous_was_file && !self.chrome(window).show_identity {
            let id = match self.sessions.active() {
                Some(Screen::Example(_)) => ("new-note", 0),
                Some(Screen::Inspection(i)) => i.new_note().id,
                None => return &self.focus,
            };
            self.buttons.get(&id).unwrap_or(&self.focus)
        } else {
            &panel.previous
        }
    }

    fn restore_panel_focus(&self, panel: &Panel, window: &mut Window, cx: &mut Context<Self>) {
        let focus = panel.previous.clone();
        if focus.is_rendered(window) {
            self.focus_control(&focus, window, cx);
            return;
        }
        // Picker and review temporarily unmount the invoker. Check the
        // restored tree before treating its handle as unavailable.
        let generation = self.file_lifecycle.generation();
        let host = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            window.draw(cx).clear(cx);
            let _ = host.update(cx, |host, cx| {
                if host.file_lifecycle.generation() != generation
                    || host.menu_open()
                    || host.dialog.is_some()
                {
                    return;
                }
                if focus.is_rendered(window) {
                    host.focus_control(&focus, window, cx);
                } else if let Some(control) = host.header_fallback(&focus, window) {
                    host.focus_control(&control, window, cx);
                } else if let Some(Screen::Example(presenter)) = host.sessions.active() {
                    let view = presenter.present();
                    host.focus_document(&view, None, window, cx);
                } else {
                    host.focus_screen(window, cx);
                }
            });
        });
    }

    pub(super) fn cancel_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_desktop_menu(window, cx);
        if self.file_locked() {
            return;
        }
        if let Some(panel) = self.panel.take() {
            self.modal_press = None;
            self.file_failure = None;
            self.file_lifecycle.dismiss();
            if let Some(dialog) = &self.dialog {
                self.focus_control(&dialog.cancel, window, cx);
            } else {
                self.restore_panel_focus(&panel, window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn pick_file(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let command = if save {
            FileCommand::SaveAs
        } else {
            FileCommand::Open
        };
        self.run_file(self.file_target(), command, window, cx);
    }

    pub(super) fn run_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.session_pause.admit(command) else {
            return;
        };
        self.cancel_check(cx);
        if self.file_in_flight() {
            if self.hold_file_work(cx) {
                self.cancel_panel(window, cx);
            }
            return;
        }
        let command = save_command(
            command,
            matches!(self.sessions.active(), Some(Screen::Example(p)) if p.can_save()),
        );
        if !self.allows_file(target, command)
            || (self.file_lifecycle.review().is_some() && command != FileCommand::SaveAs)
        {
            return;
        }
        if matches!(command, FileCommand::Save | FileCommand::SaveAs)
            && self.sessions.opening()
            && self.hold_file_work(cx)
        {
            if self.file_lifecycle.review().is_none() {
                self.cancel_panel(window, cx);
            }
            return;
        }
        self.file_failure = None;
        if matches!(command, FileCommand::Save | FileCommand::SaveAs) {
            if self.commit_before_save(command, window, cx) {
                if self.save_retry.is_some() {
                    self.file_notice.transient(&self.sessions);
                }
                return;
            }
        } else if self.commit_table_input(window, cx) {
            return;
        }
        if matches!(command, FileCommand::New) {
            if self.retire_for_file(target, command, window, cx) {
                self.sessions.yield_focus();
                self.file_lifecycle.dismiss();
                self.panel = None;
                if let Some(files) = self.files {
                    let launch = self.acknowledge_launch(Some(command));
                    self.add_document(
                        Opened::Editable(pell_views::presentation::Presenter::untitled()),
                        Mount::Choose,
                        window,
                        cx,
                    );
                    if let Some(reply) = launch {
                        self.open_result(reply, files, window, cx);
                    }
                } else {
                    self.request_leave(Continuation::New, None, window, cx);
                }
            }
            return;
        }
        let Some(files) = self.files else { return };
        if command == FileCommand::Save {
            if self.retire_for_file(target, command, window, cx) {
                if matches!(self.file_lifecycle.phase(), FilePhase::Failed { .. }) {
                    self.file_lifecycle.open_menu();
                }
                let source = self.sessions.file_source();
                match self.file_lifecycle.start_save(source) {
                    Ok(job) => {
                        self.restore_file_invoker(window, cx);
                        self.spawn_file(job, files, window, cx);
                    }
                    Err(FileError::Stale) => self.cancel_panel(window, cx),
                    Err(_) => self.show_file_failure(window, cx),
                }
            }
            return;
        }
        if self.panel.is_none() {
            if !self.retire_for_file(target, command, window, cx) {
                return;
            }
            if self.dialog.is_some() {
                self.modal_press = None;
                self.file_lifecycle.open_menu();
            } else {
                let file_visible = self.chrome(window).show_identity;
                let menu = match command {
                    FileCommand::SaveAs if file_visible => FileMenu::File,
                    FileCommand::SaveAs => FileMenu::LeadingFallback,
                    _ => FileMenu::leading(file_visible),
                };
                self.begin_panel(menu, window, cx);
            }
        }
        let save = matches!(command, FileCommand::SaveAs);
        let kind = if save {
            FileKind::SaveAs
        } else {
            FileKind::Open
        };
        let source = self.sessions.file_source();
        let Some(request) = self.file_lifecycle.start_picker(kind, source) else {
            self.cancel_panel(window, cx);
            // A decision or an empty window has no panel to retire the attempt.
            self.file_lifecycle.dismiss();
            self.focus_leave_save(window, cx);
            return;
        };
        let began_empty = self.window_empty();
        if began_empty && !self.sessions.opening() {
            // Repeating the same failure must announce it again.
            self.file_notice.replace(None);
        }
        let panel = self.panel.take();
        // The native dialog owns modality. Restore the underlying tree before
        // presenting it. Its completion may arrive after the next key event.
        if self.dialog.is_some() {
            self.focus_leave_save(window, cx);
        } else if let Some(panel) = &panel {
            let focus = self.panel_return_focus(panel, window);
            self.focus_control(focus, window, cx);
        }
        cx.notify();
        // Capture the empty picker origin before mounting an acknowledged file.
        if began_empty && let Some(reply) = self.acknowledge_launch(Some(command)) {
            self.open_result(reply, files, window, cx);
        }
        let suggestion = self
            .sessions
            .file_source()
            .retry()
            .filter(|_| save)
            .and_then(|attempt| attempt.suggestion.as_ref())
            .map(|(folder, name)| (folder.as_path(), name.as_deref()));
        let picker = pell_platform::pick_file(cx, save, suggestion);
        cx.spawn_in(window, async move |host, cx| {
            let selected = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                // A superseded reply leaves the newer attempt and focus alone,
                // whether or not a document is open.
                if !host.file_lifecycle.awaits(&request) {
                    return;
                }
                let to = PickerReturn::new(began_empty, host.window_empty());
                let canceled = matches!(&selected, Ok(None));
                let source = host.sessions.file_source();
                let Some(picked) = host.file_lifecycle.picked(request, source, selected) else {
                    // The attempt is over. This unlocks the underlying decision.
                    if host.file_lifecycle.review().is_some() {
                        host.panel = panel;
                        host.focus_file_review(window, cx);
                    } else if canceled && host.dialog.is_some() {
                        host.focus_leave_save(window, cx);
                    } else if let Some(panel) = &panel {
                        host.restore_panel_focus(panel, window, cx);
                    } else if to == PickerReturn::Empty {
                        host.focus_empty_open(window, cx);
                    }
                    cx.notify();
                    return;
                };
                let stale = matches!(
                    host.file_lifecycle.phase(),
                    FilePhase::Failed {
                        error: FileError::Stale,
                        ..
                    }
                );
                if stale && host.file_lifecycle.review().is_none() && host.dialog.is_none() {
                    // The document was edited behind the picker. Say so without
                    // moving focus or ending a composition.
                    host.show_file_failure(window, cx);
                    return;
                }
                if to != PickerReturn::Arrived {
                    host.press = None;
                    host.end_input(window, cx);
                }
                let job = match picked {
                    PickerCompletion::Job(job) => job,
                    PickerCompletion::Failed => {
                        host.panel = panel;
                        host.show_file_failure(window, cx);
                        return;
                    }
                };
                if save {
                    if host.dialog.is_none() {
                        host.focus_editor(window, cx);
                    }
                } else if let Some(panel) = panel {
                    window.focus(&panel.focus, cx);
                    host.panel = Some(panel);
                }
                host.spawn_file(job, files, window, cx);
            });
        })
        .detach();
    }

    fn restore_file_invoker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal_press = None;
        if self.panel.take().is_some() {
            self.focus_editor(window, cx);
        } else if let Some(focus) = window.focused(cx) {
            // Retiring preedit also retires the native input handler.
            self.focus_control(&focus, window, cx);
        }
    }

    fn show_file_failure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal_press = None;
        let transient = self.save_refusal().is_none();
        if transient {
            self.file_notice.transient(&self.sessions);
        }
        if self.file_lifecycle.review().is_some() {
            self.focus_file_review(window, cx);
        } else if let Some(panel) = &self.panel {
            window.focus(&panel.focus, cx);
        } else if self.dialog.is_some() {
            self.focus_leave_save(window, cx);
        } else {
            let phase = self.file_lifecycle.phase();
            let message = feedback(phase);
            // An Open without a panel began in the empty window. Its failure
            // does not describe a document that has arrived since.
            if matches!(
                phase,
                FilePhase::Failed {
                    kind: FileKind::Open,
                    ..
                }
            ) {
                self.file_notice.replace(message.map(Into::into));
            } else if transient {
                self.file_failure = message;
            }
            self.file_lifecycle.dismiss();
            if self.window_empty() {
                self.focus_empty_open(window, cx);
            }
        }
        cx.notify();
    }

    /// Resume the comparison left by a save that settled behind another tab.
    pub(super) fn restore_file_review(
        &mut self,
        review: FileLifecycle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_lifecycle = review;
        self.focus_file_review(window, cx);
    }

    pub(super) fn accept_files(
        &mut self,
        paths: impl Iterator<Item = std::path::PathBuf>,
        mut events: pell_platform::OpenEvents,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Save, Cancel, close decisions and abandoned reads can all free
        // slots. Resume on state changes, without polling a busy workspace.
        cx.observe_in(&cx.entity(), window, |host, _, window, cx| {
            host.observe_draft_close(cx);
            host.drain_system_opens(window, cx);
        })
        .detach();
        self.queue_paths(paths, false, window, cx);
        self.native_events = Some(cx.spawn_in(window, async move |host, cx| {
            loop {
                let (paths, refused) = events.receive().await;
                if host
                    .update_in(cx, |host, window, cx| {
                        host.queue_paths(paths.into_iter(), refused, window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn queue_paths(
        &mut self,
        mut paths: impl Iterator<Item = std::path::PathBuf>,
        refused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !paths.all(|path| self.sessions.queue_system_open(path)) || refused {
            self.file_notice.refuse();
        }
        self.drain_system_opens(window, cx);
        cx.notify();
    }

    fn drain_system_opens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open() || (self.window_empty() && self.tabs.menu.is_some()) {
            return;
        }
        let files = self.files.expect("desktop");
        // A failure can leave a handoff pending for the very next reply.
        while self.opening.is_none() && !self.hold_next_launch(window, cx) {
            let Some((id, result)) = self.sessions.next_system_result() else {
                break;
            };
            self.apply_open(id, result, files, window, cx);
            self.refresh_tab_list(window, cx);
        }
        if self.file_lifecycle.decision().is_none() && self.dialog.is_none() {
            while let Some(work) = self.sessions.start_system_open() {
                self.run_open(work, files, window, cx);
            }
        }
    }

    pub(super) fn run_path_action(
        &mut self,
        target: PathTarget,
        action: PathAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let browser = self.sessions.browser();
        let Some(listed) = browser.listed_path(target) else {
            return;
        };
        let clipboard = pell_platform::Clipboard::for_window(window);
        if !action.available(listed.kind(), clipboard.is_some()) {
            return;
        }
        if action != PathAction::Reveal && !crate::sidebar::path_copy_current(browser, target) {
            return;
        }
        let feedback = self.sidebar.begin_path_feedback();
        if action == PathAction::Reveal {
            let path = listed.absolute();
            #[cfg(windows)]
            let path = ordinary_windows_path(&path).unwrap_or(path);
            let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
            if self.sidebar.path_reveal || path.to_str().is_none() || path.parent().is_none() {
                self.sidebar
                    .warn_path(frame::FileNotice::message(text::reveal_failed(&name)));
                cx.notify();
                return;
            }
            let epoch = self.sidebar.epoch();
            self.sidebar.path_reveal = true;
            let job = cx.background_spawn(async move { listed.check_reveal() });
            cx.spawn_in(window, async move |host, cx| {
                let result = job.await;
                let _ = host.update_in(cx, |host, window, cx| {
                    host.sidebar.path_reveal = false;
                    if !host.can_deliver_reveal(epoch, target, window, cx) {
                        return;
                    }
                    match result {
                        Ok(()) => cx.reveal_path(&path),
                        Err(error) if host.sidebar.path_feedback_current(feedback) => {
                            let message = if error == BrowseError::Missing {
                                reveal_missing(&path, &name)
                            } else {
                                text::reveal_failed(&name)
                            };
                            host.sidebar.warn_path(frame::FileNotice::message(message));
                        }
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let Some(clipboard) = clipboard else {
            return;
        };
        let relative = action == PathAction::CopyRelative;
        let path = if relative {
            copy_path_text(listed.relative())
        } else {
            copy_path_text(&listed.absolute())
        };
        let Some(path) = path else {
            self.sidebar.warn_path(text::PATH_NOT_TEXT.into());
            cx.notify();
            return;
        };
        let Some(ticket) = self.sidebar.begin_path_copy(target, feedback) else {
            self.sidebar.warn_path(text::PATH_COPY_FAILED.into());
            cx.notify();
            return;
        };
        let queued = ticket.clone();
        let job = cx.background_spawn(async move {
            crate::editor::transfer(&queued, clipboard, Some(&path), path.len())
        });
        cx.spawn_in(window, async move |host, cx| {
            let reply = job.await;
            let _ = host.update_in(cx, |host, _, cx| {
                if !host
                    .sidebar
                    .finish_path_copy(&ticket, host.sessions.browser())
                {
                    return;
                }
                if matches!(reply, Some(ClipboardReply::Written(_))) {
                    host.sidebar.path_news = Some(
                        if relative {
                            text::RELATIVE_PATH_COPIED
                        } else {
                            text::PATH_COPIED
                        }
                        .into(),
                    );
                } else {
                    host.sidebar.warn_path(text::PATH_COPY_FAILED.into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_tree_file(
        &mut self,
        entry: &pell_views::presentation::sidebar::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let files = self.files?;
        if self.sessions.writer().is_some() {
            self.hold_file_work(cx);
            return None;
        }
        self.file_failure = None;
        if !self.sessions.opening() {
            self.file_notice.start_job(&self.file_lifecycle);
        }
        let work = match self.sessions.start_listed_open(entry, true) {
            Ok(work) => work,
            Err(error) => {
                let name = self.sessions.browser().resolve_file(entry)?.label();
                self.file_notice.failed(
                    CloseRequest::native_label(name.file_name()?),
                    failure(FileKind::Open, error),
                );
                return None;
            }
        };
        let id = work.generation();
        self.file_hold = false;
        self.run_open(work, files, window, cx);
        Some(id)
    }

    fn run_open(
        &mut self,
        work: OpenWork,
        files: pell_views::presentation::files::Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reply = cx.background_spawn(async move { work.execute(files) });
        cx.spawn_in(window, async move |host, cx| {
            let mut reply = Some(reply.await);
            let _ = host.update_in(cx, |host, window, cx| {
                if let Some(reply) = reply.take() {
                    host.open_result(reply, files, window, cx);
                    host.refresh_tab_list(window, cx);
                }
            });
            if let Some(reply) = reply {
                cx.background_spawn(async move { drop(reply) }).detach();
            }
        })
        .detach();
    }

    pub(super) fn open_result(
        &mut self,
        reply: OpenReply,
        files: pell_views::presentation::files::Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(reply) = self.sessions.stage_system_reply(reply) else {
            self.drain_system_opens(window, cx);
            return;
        };
        if let Some(request) = &mut self.opening
            && request.should_hold(&reply)
        {
            request.hold(reply);
            self.show_launch_handoff(window, cx);
            return;
        }
        let generation = reply.generation();
        let result = self.sessions.finish_open(reply);
        self.apply_open(generation, result, files, window, cx);
    }

    pub(super) fn apply_open(
        &mut self,
        generation: u64,
        result: OpenResult,
        files: pell_views::presentation::files::Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let listed = if matches!(result, OpenResult::Retry(_)) {
            None
        } else {
            self.run_browser(window, cx);
            self.listed_delivery(generation, window, cx)
        };
        match result {
            OpenResult::Retry(work) => self.run_open(work, files, window, cx),
            OpenResult::Ignore => {}
            OpenResult::Failed(path, error) => {
                if self
                    .opening
                    .as_ref()
                    .is_some_and(|request| request.generation == generation)
                {
                    self.finish_launch(window, cx);
                }
                let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
                let message = failure(FileKind::Open, error);
                self.file_notice.failed(name, message);
            }
            OpenResult::Opened(opened, focus) => {
                // The first document has nothing to interrupt, even while a
                // picker is open.
                if self.window_empty() || (focus && self.open_can_focus(listed, window, cx)) {
                    self.add_document(opened, Mount::Automatic, window, cx);
                } else {
                    self.add_background_document(opened);
                    self.restart_drafts(cx);
                }
            }
            OpenResult::Activate(id, focus) => {
                if focus && self.open_can_focus(listed, window, cx) {
                    self.mount_tab(id, Mount::Automatic, window, cx);
                }
            }
        }
    }

    /// The source is unchanged. Native modality, preedit and work in the
    /// sidebar still keep focus.
    fn open_can_focus(&self, listed: Option<bool>, window: &Window, cx: &gpui::App) -> bool {
        let composing = matches!(self.sessions.active(), Some(Screen::Example(p))
            if p.source_capture().is_some_and(|input| input.is_marked()));
        !composing
            && !self.table_holds_focus()
            && match listed {
                Some(eligible) => eligible && !self.menu_open(),
                None => !self.modal_open() && !self.sidebar_focused(window, cx),
            }
            && self.dialog.is_none()
            && !self.file_in_flight()
            && self.file_lifecycle.review().is_none()
    }

    pub(super) fn spawn_file(
        &mut self,
        job: FileJob,
        files: pell_views::presentation::files::Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_failure = None;
        if job.is_open() && !self.sessions.opening() {
            self.file_notice.start_job(&self.file_lifecycle);
        }
        self.file_hold = false;
        cx.notify();
        if job.is_open() {
            match self.sessions.start_open(&mut self.file_lifecycle, job) {
                Ok(work) => {
                    // The read continues without a modal. Return to the text.
                    self.modal_press = None;
                    if let Some(panel) = self.panel.take() {
                        if matches!(self.sessions.active(), Some(Screen::Example(_))) {
                            self.focus_editor(window, cx);
                        } else if self.sidebar_owns(&panel.previous, cx) {
                            // Focus left in Files would keep the result behind.
                            self.focus_screen(window, cx);
                        } else {
                            self.restore_panel_focus(&panel, window, cx);
                        }
                    }
                    self.run_open(work, files, window, cx);
                }
                Err(_) => self.show_file_failure(window, cx),
            }
            return;
        }
        let Ok(work) = self.sessions.start_write(&mut self.file_lifecycle, job) else {
            self.show_file_failure(window, cx);
            return;
        };
        if let Some(dialog) = &self.dialog {
            window.focus(&dialog.cancel, cx);
        }
        if let Some(owner) = self.sessions.writer() {
            self.file_notice.remove_save(owner);
        }
        let delivery = cx.background_spawn(async move { work.execute(files) });
        cx.spawn_in(window, async move |host, cx| {
            let delivery = delivery.await;
            let _ = host.update_in(cx, |host, window, cx| {
                host.file_result(delivery, window, cx);
                // A tab or window that returned during the save waited for it.
                host.recheck_file(cx);
                host.refresh_tab_list(window, cx);
            });
        })
        .detach();
    }

    /// Compare the note in front with its file, if that is due. The read runs
    /// off the input thread and can also change the unsaved mark.
    pub(super) fn recheck_file(&mut self, cx: &mut Context<Self>) {
        let Some(files) = self.files else { return };
        let Some(work) = self.sessions.start_recheck() else {
            return;
        };
        let reply = cx.background_spawn(async move { work.execute(files) });
        cx.spawn(async move |host, cx| {
            let reply = reply.await;
            // Closing the window drops the host and its pending result.
            let _ = host.update(cx, |host, cx| {
                if host.sessions.finish_recheck(reply) {
                    host.request_drafts(cx);
                    host.tabs.rechecked = true;
                    let before = host.file_lifecycle.decision().map(|d| d.request());
                    let reviewing = host.file_lifecycle.review().is_some();
                    if before.is_some() || reviewing {
                        host.sessions
                            .refresh_file_decision(&mut host.file_lifecycle);
                        host.observe_draft_close(cx);
                    }
                    if reviewing && host.file_lifecycle.review().is_none() {
                        host.modal_press = None;
                        if host.dialog.is_some() {
                            host.panel = None;
                        } else if let Some(panel) = &mut host.panel {
                            panel.comparison = None;
                            panel.scroll.set_offset(Default::default());
                        }
                        host.tabs.recheck_focus = true;
                    }
                    if before != host.file_lifecycle.decision().map(|d| d.request()) {
                        host.reset_leave_details();
                        if host.file_lifecycle.decision().is_none() {
                            host.dialog = None;
                            host.panel = None;
                            host.file_failure = None;
                        }
                        host.tabs.recheck_focus = true;
                    }
                    cx.notify();
                }
                host.recheck_file(cx);
            });
        })
        .detach();
    }

    fn file_result(&mut self, delivery: FileDelivery, window: &mut Window, cx: &mut Context<Self>) {
        let attempt = self.file_lifecycle.generation();
        let save_as = matches!(
            self.file_lifecycle.phase(),
            FilePhase::Working {
                kind: FileKind::SaveAs,
                ..
            }
        );
        let completion = self
            .sessions
            .deliver_write(&mut self.file_lifecycle, delivery);
        self.observe_draft_close(cx);
        self.request_drafts(cx);
        let Some((owner, result)) = completion else {
            return;
        };
        self.reset_leave_details();
        if self.dialog.is_some()
            && self.file_lifecycle.decision().is_none()
            && matches!(result, FileCompletion::Failed)
        {
            // Keep the mounted editor and its native composition intact.
            self.dialog = None;
            self.focus_editor(window, cx);
        }
        self.file_notice.publish(&self.sessions, owner, attempt);
        cx.notify();
        if save_as && matches!(result, FileCompletion::Saved) {
            self.sessions.browser_mut().refresh();
            self.run_browser(window, cx);
        }
        let parked = Some(owner) != self.sessions.active_id();
        if parked {
            self.settle_parked_save(owner, result);
            return;
        }
        match result {
            FileCompletion::Failed => {
                let menu = self.tabs.menu.is_some();
                let details = self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.showing_destination);
                if failure_keeps_page(menu, details, self.file_lifecycle.review().is_some()) {
                    self.file_lifecycle.open_menu();
                    return;
                }
                if menu {
                    self.hide_desktop_menu(window, cx);
                    self.panel = None;
                }
                self.show_file_failure(window, cx);
            }
            // Reads settle through `open_result`.
            FileCompletion::Opened(_) | FileCompletion::Activate(_) => {}
            FileCompletion::Saved => {
                self.remember_current();
                if self.dialog.is_some() {
                    self.focus_leave_save(window, cx);
                } else if self.panel.is_some() {
                    self.file_lifecycle.open_menu();
                }
            }
            FileCompletion::Proceed(next) => {
                self.remember_current();
                self.panel = None;
                self.dialog = None;
                self.proceed(next, window, cx);
            }
        }
    }

    pub(super) fn install_opened(
        &mut self,
        next: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_failure = None;
        self.note_focus = None;
        self.press = None;
        self.editor.reset_viewport();
        self.tab_navigation = false;
        match next {
            Opened::Editable(p) => {
                self.sessions.replace_active(Screen::Example(p));
                self.focus_editor(window, cx);
            }
            Opened::ReadOnly(i) => {
                self.islands = super::chrome::Islands {
                    new_note: true,
                    ..Default::default()
                };
                self.sessions.replace_active(Screen::Inspection(i));
                self.scroll.set_offset(Default::default());
                window.focus(&self.focus, cx);
            }
        }
        self.restart_drafts(cx);
        cx.notify();
    }

    pub(super) fn panel_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.panel else { return };
        if let Some(escape) = super::modal::Escape::from_event(event) {
            window.prevent_default();
            cx.stop_propagation();
            self.modal_press = None;
            if escape == modal::Escape::Fresh && panel.showing_destination {
                self.close_destination(window, cx);
            } else if escape == modal::Escape::Fresh {
                self.cancel_panel(window, cx);
            }
            return;
        }
        if save_holds_keys(self.file_lifecycle.phase(), panel.showing_destination) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        retire_press(&mut self.modal_press, event);
        let target = self.file_target();
        let menu = panel.menu(window, self);
        if let Some(command) = super::new_note::file_shortcut(event) {
            let authorized =
                matches!(self.sessions.active(), Some(Screen::Example(p)) if p.can_save());
            let command = save_command(command, authorized);
            if !panel.showing_destination
                && !event.is_held
                && self
                    .panel_commands(menu, target)
                    .any(|item| item == command)
            {
                self.run_file(target, command, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let offered =
            !panel.showing_destination && self.panel_items(menu, target).contains(&MenuItem::Close);
        if let Some(close) = super::desktop::close_request(event, offered) {
            if close {
                self.close_from_menu(window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if let Some(navigation) = MenuNavigation::for_key(key, panel.showing_destination) {
            let handles = if panel.showing_destination {
                vec![&panel.back]
            } else {
                self.panel_items(menu, target)
                    .into_iter()
                    .filter_map(|item| panel.item_focus(item))
                    .collect::<Vec<_>>()
            };
            let current = handles.iter().position(|f| f.is_focused(window));
            if let Some(next) = navigation.index(current, handles.len()) {
                window.focus(handles[next], cx);
            }
            // A one-row menu can cycle back to the same action after scrolling.
            panel.revealed.set(None);
            self.tab_navigation = true;
            cx.notify();
        } else if !key.modifiers.modified()
            && panel.scroll.max_offset().y > px(0.)
            && let Some(y) = reading_offset(
                &key.key,
                panel.scroll.offset().y,
                panel.scroll.bounds().size.height,
                panel.scroll.max_offset().y,
            )
        {
            match ReadingFocus::new(panel.showing_destination) {
                ReadingFocus::Back => {
                    window.focus(&panel.back, cx);
                    self.tab_navigation = true;
                }
                ReadingFocus::Card => window.focus(&panel.focus, cx),
            }
            panel.scroll.set_offset(point(px(0.), y));
            cx.notify();
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn panel_commands(
        &self,
        menu: FileMenu,
        target: FileTarget,
    ) -> impl Iterator<Item = FileCommand> {
        menu.commands(target, self.sessions.file_source(), self.file_scope())
    }

    fn panel_items(&self, menu: FileMenu, target: FileTarget) -> Vec<MenuItem> {
        menu_items(
            self.panel_commands(menu, target),
            self.menu_details(menu).is_some(),
        )
    }

    fn menu_details(&self, menu: FileMenu) -> Option<FileDetails<'_>> {
        if menu == FileMenu::Leading || self.dialog.is_some() {
            return None;
        }
        self.sessions.active()?.details()
    }

    fn file_facts(&self) -> Option<FileFacts> {
        match self.sessions.active()? {
            Screen::Example(p) => p.file_facts(),
            Screen::Inspection(i) => Some(i.file_facts()),
        }
    }

    fn details_state(&self, details: &FileDetails<'_>) -> &'static str {
        match self.sessions.active() {
            Some(Screen::Example(p)) => self.file_state(p),
            Some(Screen::Inspection(_)) | None => details.state(),
        }
    }

    pub(super) fn disk_warning(&self) -> Option<&'static str> {
        match self.sessions.active()? {
            Screen::Example(p) => p.disk_warning(),
            Screen::Inspection(_) => None,
        }
    }

    /// Other menus replace this feedback. Document details explains the status,
    /// so both keep showing it.
    pub(super) fn background_file_feedback(&self) -> Option<&'static str> {
        let covered = self.panel.is_some() && !self.showing_document_details();
        if covered || self.dialog.is_some() {
            return None;
        }
        self.displayed_phase()
            .and_then(feedback)
            .or_else(|| self.sessions.opening().then_some(text::OPENING))
            .or_else(|| {
                let refusal = self.save_refusal()?;
                let owner = self.sessions.active_id()?;
                (!self.file_notice.covers(owner, refusal.id)).then(|| refusal.message())
            })
    }

    fn close_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = DetailsReturn::new(self.file_lifecycle.phase());
        let Some(panel) = self
            .panel
            .as_mut()
            .filter(|panel| panel.showing_destination)
        else {
            return;
        };
        panel.showing_destination = false;
        panel.scroll.set_offset(Default::default());
        self.modal_press = None;
        let focus = match to {
            DetailsReturn::Row => &panel.details,
            DetailsReturn::Card => &panel.focus,
        };
        window.focus(focus, cx);
        cx.notify();
    }

    pub(super) fn file_panel(
        &self,
        p: Palette,
        panel: &Panel,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let style = controls::MenuStyle::new(p, pell_platform::primary_pointer(window));
        let id = self.file_lifecycle.generation();
        let phase = self.file_lifecycle.phase();
        let target = self.file_target();
        let menu = panel.menu(window, self);
        let trailing = menu == FileMenu::File;
        let details = self.menu_details(menu);
        let client = window.viewport_size();
        let chrome = self.chrome(window);
        let fit = placement::Fit::new(
            client,
            menu_trigger(self.menu_face(trailing, chrome)),
            trailing,
            caption_bounds(self.caption, chrome, client.width),
        );
        let label = if trailing || self.dialog.is_some() {
            text::TITLE
        } else if self
            .panel_commands(menu, target)
            .any(|command| command == FileCommand::SaveAs)
        {
            text::START_WITH_SAVE
        } else {
            text::START
        };
        let failure = self
            .save_refusal()
            .map(SaveRefusal::detail)
            .or_else(|| details_failure(phase, self.file_failure).map(str::to_owned));
        let base = |key| {
            file_card((key, id), p, &fit)
                .track_focus(&panel.focus)
                .a11y_synthetic_children(|b| b.parent_node().set_modal())
        };
        let card = if let Some(details) = details.as_ref().filter(|_| panel.showing_destination) {
            let back = self.detail_row(style, panel, menu, true, cx);
            base("destination")
                .role(Role::Dialog)
                .aria_label(text::DETAILS)
                .aria_keyshortcuts("Escape PageUp PageDown Home End")
                .child(back)
                .child(modal::menu_rule(p))
                .child(destination_body(
                    style,
                    details,
                    self.details_state(details),
                    failure.map(|message| {
                        feedback_line(id, message, true, None, DETAILS_LINE_HEIGHT, p)
                            .px_0()
                            .py_0()
                    }),
                    self.file_facts(),
                    &panel.scroll,
                    fit.max_height(),
                ))
        } else if let FilePhase::Working { path, .. } = phase {
            base("file-progress")
                .role(Role::Dialog)
                .aria_label(label)
                .when_some(feedback(phase), |el, message| {
                    el.child(feedback_line(
                        id,
                        message,
                        false,
                        Some(path),
                        FEEDBACK_LINE_HEIGHT,
                        p,
                    ))
                })
        } else {
            let items = self.panel_items(menu, target);
            let focused = items.iter().position(|&item| {
                panel
                    .item_focus(item)
                    .is_some_and(|handle| handle.is_focused(window))
            });
            let focused = focused.map(|item| ActionReveal {
                item,
                viewport: client,
                generation: id,
                row_height: style.row_height,
            });
            reveal_focused_row(
                &panel.scroll,
                &panel.revealed,
                focused,
                self.modal_press.is_some(),
            );
            base("file")
                .track_scroll(&panel.scroll)
                .role(Role::Menu)
                .aria_label(label)
                .aria_keyshortcuts("Escape ArrowUp ArrowDown PageUp PageDown Home End")
                .children(items.into_iter().map(|item| {
                    match item {
                        MenuItem::Rule => modal::menu_rule(p).into_any_element(),
                        MenuItem::Identity => {
                            let details = details.as_ref().expect("displayed file identity");
                            file_header(
                                p,
                                details,
                                self.details_state(details),
                                self.disk_warning(),
                            )
                            .into_any_element()
                        }
                        MenuItem::Details => self
                            .detail_row(style, panel, menu, false, cx)
                            .into_any_element(),
                        MenuItem::Close => {
                            self.close_row(style, panel, menu, cx).into_any_element()
                        }
                        MenuItem::Command(command) => self
                            .file_command_row(style, panel, menu, target, command, cx)
                            .into_any_element(),
                    }
                }))
                .when_some(
                    failure.or_else(|| self.hold_feedback().map(str::to_owned)),
                    |el, message| {
                        el.child(modal::menu_rule(p)).child(feedback_line(
                            id,
                            message,
                            true,
                            None,
                            FEEDBACK_LINE_HEIGHT,
                            p,
                        ))
                    },
                )
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_any_mouse_down(cx.listener(move |host, event, window, cx| {
                        window.prevent_default();
                        if host.file_lifecycle.generation() == id {
                            controls::clear_focus_cues(host, event, window, cx);
                            host.cancel_panel(window, cx);
                        }
                        cx.stop_propagation();
                    })),
            )
            .child(fit.place(card))
            .child(super::desktop::press_release(cx))
    }

    fn detail_row(
        &self,
        style: controls::MenuStyle,
        panel: &Panel,
        menu: FileMenu,
        back: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (key, tool, focus, role) = if back {
            ("details-back", Tool::Back, &panel.back, Role::Button)
        } else {
            (
                "file-details",
                Tool::FileDetails,
                &panel.details,
                Role::MenuItem,
            )
        };
        let label = tool.label();
        let kind = ButtonKind::Quiet;
        let ink = style.palette.theme.menu_row(kind).foreground.rgb;
        let row =
            controls::styled_menu_row(self.tab_navigation, cx, style, key, label, kind, focus)
                .role(role)
                .line_height(style.file_line_height)
                .font_weight(FontWeight::MEDIUM)
                .child(lead(tool.icon(), ink))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(gpui::Text::new_inaccessible(label.into())),
                );
        self.file_menu_action(row, menu, key, focus, cx, move |host, window, cx| {
            if back {
                host.close_destination(window, cx);
                return;
            }
            let Some(panel) = &host.panel else { return };
            if !panel.showing_destination && panel.menu(window, host) == menu {
                host.show_destination(window, cx);
            }
        })
    }

    /// Show details in the open file panel. Back returns to that panel's menu.
    pub(super) fn show_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.panel else { return };
        if self.menu_details(panel.menu(window, self)).is_none() {
            return;
        }
        let panel = self.panel.as_mut().expect("active file panel");
        panel.showing_destination = true;
        panel.revealed.set(None);
        panel.scroll.set_offset(Default::default());
        window.focus(&panel.back, cx);
        cx.notify();
    }

    fn close_row(
        &self,
        style: controls::MenuStyle,
        panel: &Panel,
        menu: FileMenu,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        const KEY: &str = "close-tab";
        let shortcut = if cfg!(target_os = "macos") {
            "Meta+W"
        } else {
            "Control+W"
        };
        let row = controls::styled_menu_row(
            self.tab_navigation,
            cx,
            style,
            KEY,
            text::CLOSE_TAB,
            ButtonKind::Quiet,
            &panel.close,
        )
        .role(Role::MenuItem)
        .line_height(style.file_line_height)
        .font_weight(FontWeight::MEDIUM)
        .aria_keyshortcuts(shortcut)
        .child(lead(
            Tool::CloseTab.icon(),
            style
                .palette
                .theme
                .menu_row(ButtonKind::Quiet)
                .foreground
                .rgb,
        ))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(gpui::Text::new_inaccessible(text::CLOSE_TAB.into())),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(type_size::DETAIL))
                .text_color(rgb(style.palette.quiet))
                .child(gpui::Text::new_inaccessible(text::CLOSE_TAB_KEY.into())),
        );
        self.file_menu_action(row, menu, KEY, &panel.close, cx, move |host, window, cx| {
            if host
                .panel
                .as_ref()
                .is_some_and(|panel| !panel.showing_destination && panel.menu(window, host) == menu)
            {
                host.close_from_menu(window, cx);
            }
        })
    }

    fn file_command_row(
        &self,
        style: controls::MenuStyle,
        panel: &Panel,
        menu: FileMenu,
        target: FileTarget,
        command: FileCommand,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = command.id();
        let label = command.label();
        let kind = file_row_kind(command);
        let focus = &panel.actions[command.index()];
        let shortcut = command.shortcut_labels()[0];
        let ink = style.palette.theme.menu_row(kind).foreground.rgb;
        let row =
            controls::styled_menu_row(self.tab_navigation, cx, style, key, label, kind, focus)
                .role(Role::MenuItem)
                .line_height(style.file_line_height)
                .font_weight(FontWeight::MEDIUM)
                .aria_keyshortcuts(command.accessible_shortcuts())
                .child(lead(command.tool().icon(), ink))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(gpui::Text::new_inaccessible(label.into())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(type_size::DETAIL))
                        .text_color(rgb(style.palette.quiet))
                        .child(gpui::Text::new_inaccessible(shortcut.into())),
                );
        self.file_menu_action(row, menu, key, focus, cx, move |host, window, cx| {
            if host
                .panel
                .as_ref()
                .is_some_and(|panel| !panel.showing_destination && panel.menu(window, host) == menu)
            {
                host.run_file(target, command, window, cx);
            }
        })
    }
}

/// What File says about the active tab, on hover and to assistive technology.
pub(super) fn file_description(
    state: &str,
    warning: Option<&'static str>,
    destination: Option<&Path>,
) -> String {
    let mut description = state.to_owned();
    if let Some(warning) = additional_warning(state, warning) {
        description.push_str(" · ");
        description.push_str(warning);
    }
    if let Some(path) = destination {
        description.push('\n');
        description.push_str(&CloseRequest::native_label(path.as_os_str()));
    }
    description
}

fn additional_warning(state: &str, warning: Option<&'static str>) -> Option<&'static str> {
    warning.filter(|message| *message != state)
}

#[test]
fn disk_warning_is_only_added_to_a_distinct_file_state() {
    let warning = Some(text::DISK_CHANGED);
    assert_eq!(additional_warning(text::DISK_CHANGED, warning), None);
    assert_eq!(additional_warning(text::SAVING, warning), warning);
    assert_eq!(additional_warning(text::SAVING, None), None);
}

fn file_header(
    p: Palette,
    details: &FileDetails<'_>,
    state: &'static str,
    warning: Option<&'static str>,
) -> Stateful<Div> {
    let warning = additional_warning(state, warning);
    let name = details.identity.name.clone();
    let origin = details.origin();
    let metadata = origin
        .as_ref()
        .map_or_else(|| state.to_owned(), |origin| format!("{origin} · {state}"));
    let metadata = if let Some(warning) = warning {
        format!("{metadata} · {warning}")
    } else {
        metadata
    };
    div()
        .id("file-identity")
        .role(Role::Group)
        .aria_label(name.clone())
        .aria_description(metadata)
        .flex()
        .items_center()
        .flex_none()
        .px(px(MENU_ROW_PADDING))
        .py(px(5.))
        .gap(px(MENU_ROW_PADDING))
        .child(icon(
            details.identity.file_type().icon(),
            IconSize::Large,
            p.quiet,
        ))
        .child(
            div()
                .min_w_0()
                .child(file_header_title(name))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .gap(px(3.))
                        .text_size(px(type_size::DETAIL))
                        .line_height(px(type_size::DETAIL * 1.35))
                        .text_color(rgb(p.quiet))
                        .when_some(origin, |el, origin| {
                            el.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(gpui::Text::new_inaccessible(
                                        format!("{origin} ·").into(),
                                    )),
                            )
                        })
                        // Saving and other passing states have no icon here.
                        .children(
                            details
                                .state_icon()
                                .filter(|_| state == details.state())
                                .map(text_lead),
                        )
                        .child(
                            div()
                                .flex_none()
                                .child(gpui::Text::new_inaccessible(state.into())),
                        ),
                )
                .when_some(warning, |el, warning| {
                    el.child(
                        div()
                            .text_size(px(type_size::DETAIL))
                            .whitespace_normal()
                            .child(gpui::Text::new_inaccessible(warning.into())),
                    )
                }),
        )
}

fn file_header_title(name: String) -> Div {
    filename_line(name)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(type_size::BODY))
        .line_height(px(19.))
}

fn filename_line(name: String) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(gpui::Text::new_inaccessible(name.into()))
}

#[test]
fn file_header_uses_measured_middle_ellipsis_to_preserve_the_filename_tail() {
    let mut title = file_header_title(
        "North shore observations and witness notes, final revision 58.txt".into(),
    );
    assert!(matches!(
        title.text_style().text_overflow.as_ref(),
        Some(gpui::TextOverflow::TruncateMiddle(_))
    ));
}

impl Panel {
    fn item_focus(&self, item: MenuItem) -> Option<&FocusHandle> {
        match item {
            MenuItem::Command(command) => Some(&self.actions[command.index()]),
            MenuItem::Details => Some(&self.details),
            MenuItem::Close => Some(&self.close),
            MenuItem::Identity | MenuItem::Rule => None,
        }
    }

    fn menu(&self, window: &Window, host: &Host) -> FileMenu {
        if self.menu == FileMenu::File && !host.chrome(window).show_identity {
            FileMenu::LeadingFallback
        } else {
            self.menu
        }
    }
}

#[test]
fn file_card_reveals_focused_rows_and_follows_resize() {
    let previous = Cell::new(None);
    // The File card begins with identity, a divider and Save As.
    let save = ActionReveal {
        item: 2,
        viewport: size(px(430.), px(390.)),
        generation: 1,
        row_height: px(28.),
    };
    let details = ActionReveal { item: 4, ..save };
    assert_eq!(reveal_action(&previous, None, false), None);
    assert_eq!(reveal_action(&previous, Some(save), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(details), false), Some(4));
    assert_eq!(reveal_action(&previous, Some(save), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(save), false), None);

    let resized = ActionReveal {
        viewport: size(px(630.), px(430.)),
        ..save
    };
    assert_eq!(reveal_action(&previous, Some(resized), false), Some(2));
    assert_eq!(reveal_action(&previous, None, false), None);
    assert_eq!(reveal_action(&previous, Some(resized), false), Some(2));
    let coarse = ActionReveal {
        row_height: px(36.),
        ..resized
    };
    assert_eq!(reveal_action(&previous, Some(coarse), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(details), true), None);
    assert_eq!(reveal_action(&previous, Some(details), false), None);
}

#[test]
fn menu_home_and_end_focus_the_first_and_last_available_actions() {
    let items = menu_items([FileCommand::SaveAs].into_iter(), true);
    let actions = items
        .into_iter()
        .filter(|item| {
            matches!(
                item,
                MenuItem::Command(_) | MenuItem::Details | MenuItem::Close
            )
        })
        .collect::<Vec<_>>();
    for (key, expected) in [
        ("home", MenuItem::Command(FileCommand::SaveAs)),
        ("end", MenuItem::Close),
    ] {
        let key = gpui::Keystroke::parse(key).expect("menu edge key");
        let navigation = MenuNavigation::for_key(&key, false).expect("menu navigation");
        for current in [None, Some(0), Some(1), Some(2)] {
            assert_eq!(
                navigation.index(current, actions.len()).map(|i| actions[i]),
                Some(expected)
            );
        }
        assert_eq!(navigation.index(None, 1), Some(0));
        assert_eq!(navigation.index(None, 0), None);
        assert!(MenuNavigation::for_key(&key, true).is_none());
    }
}

#[test]
fn destination_scroll_budget_uses_whole_lines_and_keeps_back_outside_the_scroll() {
    let inset = 5.;
    let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
    let row = controls::MenuStyle::new(p, pell_platform::PrimaryPointer::Unknown).row_height;
    let coarse = controls::MenuStyle::new(p, pell_platform::PrimaryPointer::Coarse).row_height;
    let page = details_scroll_budget(px(357.5), inset, row);
    assert_eq!(page, px(294.));
    assert_eq!(details_scroll_budget(px(367.99), inset, row), page);
    assert_eq!(details_scroll_budget(px(368.), inset, row), px(315.));
    assert_eq!(details_scroll_budget(px(50.), inset, row), px(0.));
    assert_eq!(details_scroll_budget(px(97.), inset, row), px(42.));
    assert_eq!(details_scroll_budget(px(97.), inset, coarse), px(21.));

    let overflow = page * 2.;
    assert_eq!(
        reading_offset("pagedown", px(0.), page, overflow),
        Some(-page)
    );
    assert_eq!(
        reading_offset("end", px(0.), page, overflow),
        Some(-overflow)
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows desktop session"]
fn compact_menu_measures_and_hits_revealed_rows() {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
    use pell_platform::PrimaryPointer::{self, Coarse, Unknown};
    use std::rc::Rc;

    struct Probe {
        pointer: Rc<Cell<PrimaryPointer>>,
        scroll: ScrollHandle,
        clicked: Rc<Cell<bool>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
            let style = controls::MenuStyle::new(p, self.pointer.get());
            let client = size(px(200.), px(160.));
            let trigger = Bounds::new(point(px(15.), px(15.)), size(px(26.), px(32.)));
            let fit = placement::Fit::new(client, trigger, false, None);
            let row = |id: &'static str, label: &'static str| {
                controls::menu_row_geometry(
                    div().id(id).flex().items_center().border(px(2.)),
                    style.row_height,
                )
                .block_mouse_except_scroll()
                .line_height(style.file_line_height)
                .child(div().min_w_0().flex_1().child(label))
            };
            let clicked = self.clicked.clone();
            let card = file_card("probe-menu", p, &fit)
                .track_scroll(&self.scroll)
                .child(row("short", "Open"))
                .child(row("second", "Save"))
                .child(modal::menu_rule(p))
                .child(
                    row("wrapped", "Open a copy with the original permissions")
                        .on_click(move |_, _, _| clicked.set(true)),
                );
            div().size_full().child(fit.place(card))
        }
    }

    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    pell_platform::run("Compact menu regression", move |window, cx| {
        let pointer = Rc::new(Cell::new(Unknown));
        let clicked = Rc::new(Cell::new(false));
        let scroll = ScrollHandle::new();
        let probe = Probe {
            pointer: pointer.clone(),
            scroll: scroll.clone(),
            clicked: clicked.clone(),
        };
        window.defer(cx, move |window, cx| {
            let previous = Cell::new(None);
            for (input, height) in [(Unknown, px(28.)), (Coarse, px(36.))] {
                pointer.set(input);
                clicked.set(false);
                scroll.set_offset(Default::default());
                window.refresh();
                window.draw(cx).clear(cx);

                let viewport = scroll.bounds();
                assert_eq!(viewport.top(), window.pixel_snap(px(53.)));
                assert!((viewport.size.height - px(97.)).abs() <= px(1.));
                let short = scroll.bounds_for_item(0).expect("short row");
                assert!((short.size.height - height).abs() <= px(1.));
                let wrapped = scroll.bounds_for_item(3).expect("wrapped row");
                assert!(wrapped.size.height > height);
                assert!(wrapped.bottom() > viewport.bottom());

                reveal_focused_row(
                    &scroll,
                    &previous,
                    Some(ActionReveal {
                        item: 3,
                        viewport: viewport.size,
                        generation: 1,
                        row_height: height,
                    }),
                    false,
                );
                window.refresh();
                window.draw(cx).clear(cx);
                let offset = scroll.offset();
                assert!(offset.y < px(0.));
                assert!(wrapped.top() + offset.y >= viewport.top());
                assert!(wrapped.bottom() + offset.y <= viewport.bottom() + px(1.));
                let position = wrapped.center() + offset;
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                assert!(clicked.get());
            }
            done.set(true);
            cx.quit();
        });
        probe
    });
    assert!(completed.get());
}

#[test]
fn destination_scroll_cue_only_paints_for_overflow_and_tracks_the_end() {
    let page = px(294.);
    let track = Bounds::new(point(px(5.), px(7.)), size(px(3.), page));
    let thumb = |overflow, scrolled| viewport::scroll_thumb(track, page, overflow, scrolled);
    let half = |top| Bounds::new(point(px(5.), px(top)), size(px(3.), px(147.)));
    assert_eq!(thumb(px(0.), px(0.)), None);
    assert_eq!(thumb(page, px(0.)), Some(half(7.)));
    assert_eq!(thumb(page, page), Some(half(154.)));
}

#[test]
fn keyboard_can_page_through_a_destination_taller_than_the_menu() {
    let page = px(320.);
    let limit = px(1150.);
    for (key, offset, expected) in [
        ("pageup", -1100., -780.),
        ("pageup", -100., 0.),
        ("pagedown", -100., -420.),
        ("pagedown", -1000., -1150.),
        ("home", -1150., 0.),
        ("end", 0., -1150.),
    ] {
        assert_eq!(
            reading_offset(key, px(offset), page, limit),
            Some(px(expected))
        );
    }
    assert_eq!(reading_offset("enter", px(0.), page, limit), None);
}

#[test]
fn reading_keys_keep_back_focused_in_details_and_release_menu_rows() {
    let page = px(320.);
    let limit = px(1150.);
    for name in ["pageup", "pagedown", "home", "end"] {
        let key = gpui::Keystroke::parse(name).expect("reading key");
        // In details every one of them scrolls and none looks for a row.
        assert!(MenuNavigation::for_key(&key, true).is_none(), "{name}");
        assert!(reading_offset(&key.key, px(-400.), page, limit).is_some());
        // The menu scrolls by page only. Home and End move to a row instead.
        let moves = MenuNavigation::for_key(&key, false).is_some();
        assert_eq!(moves, matches!(name, "home" | "end"), "{name}");
    }
    assert_eq!(ReadingFocus::new(true), ReadingFocus::Back);
    assert_eq!(ReadingFocus::new(false), ReadingFocus::Card);
}

fn file_row_kind(command: FileCommand) -> ButtonKind {
    match command {
        FileCommand::New | FileCommand::Save | FileCommand::SaveAs => ButtonKind::InlineAffirmative,
        FileCommand::Open => ButtonKind::Quiet,
    }
}

#[test]
fn file_commands_keep_menu_faces_in_every_border_policy() {
    use pell_design::appearance::{BorderPolicy, ShapeProfile, Theme};

    for borders in [
        BorderPolicy::Subtle,
        BorderPolicy::Defined,
        BorderPolicy::Minimal,
        BorderPolicy::HighContrast,
    ] {
        let theme = Theme {
            borders,
            ..Theme::default()
        };
        for (command, expected) in [
            (FileCommand::New, ButtonKind::InlineAffirmative),
            (FileCommand::Save, ButtonKind::InlineAffirmative),
            (FileCommand::SaveAs, ButtonKind::InlineAffirmative),
            (FileCommand::Open, ButtonKind::Quiet),
        ] {
            let role = file_row_kind(command);
            assert_eq!(role, expected);
            let face = theme.menu_row(role);
            let recipe = theme.menu_row(expected);
            assert_eq!(face.radius, recipe.radius);
            assert_eq!(face.foreground, recipe.foreground);
            assert_eq!(face.fill, recipe.fill);
            assert_eq!(face.border, None);
            assert_eq!(face.hover, recipe.hover);
            assert_eq!(face.pressed, recipe.pressed);
            assert_eq!(face.focus, recipe.focus);

            let square = Theme {
                shape: ShapeProfile {
                    surface_radius: 0.,
                    ..theme.shape
                },
                ..theme
            };
            assert_eq!(square.menu_row(role).radius, 0.);
        }
    }
}

const FEEDBACK_LINE_HEIGHT: f32 = 16.;

fn feedback_line(
    attempt: u64,
    message: impl Into<gpui::SharedString>,
    failed: bool,
    destination: Option<&Path>,
    line_height: f32,
    p: Palette,
) -> gpui::Stateful<Div> {
    // The attempt ID stays stable on redraw and changes for an identical retry.
    let message = message.into();
    let value = destination.map_or_else(|| message.to_string(), |path| path.display().to_string());
    div()
        .id(("file-feedback", attempt))
        .px(px(MENU_ROW_PADDING))
        .py_1()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(line_height))
        .text_color(rgb(if failed { p.danger } else { p.quiet }))
        .when(failed, |el| el.font_weight(FontWeight::MEDIUM))
        .role(Role::Status)
        .aria_label(message.clone())
        .aria_value(value)
        .a11y_synthetic_children(|b| {
            b.parent_node().set_live(gpui::accesskit::Live::Polite);
        })
        .flex()
        .min_w_0()
        .gap(px(4.))
        .child(text_lead(if failed { Icon::Warning } else { Icon::Loading }).h(px(line_height)))
        .child(
            div()
                .min_w_0()
                .when(destination.is_some(), |el| el.flex_none())
                .child(gpui::Text::new_inaccessible(message)),
        )
        .when_some(destination.and_then(Path::file_name), |el, basename| {
            let basename = basename.to_string_lossy();
            el.child(filename_line(format!("· {basename}")))
        })
}

fn caption_bounds(
    caption: pell_platform::Caption,
    chrome: super::chrome::Chrome,
    client: Pixels,
) -> Option<Bounds<Pixels>> {
    match caption {
        pell_platform::Caption::System => None,
        pell_platform::Caption::TrafficLights => Some(Bounds::new(
            point(px(0.), px(0.)),
            size(chrome.leading, chrome.depth),
        )),
        pell_platform::Caption::Overlay { right, height } => Some(Bounds::new(
            point(client - right, px(0.)),
            size(right, height),
        )),
    }
}

/// The hit area of a header button, given its horizontal edges.
fn menu_trigger(button: pell_design::placement::panels::Bounds) -> Bounds<Pixels> {
    use pell_design::ISLAND_INSET;

    let face = pell_design::placement::menu::header_trigger(
        button.start - ISLAND_INSET,
        button.width() + 2. * ISLAND_INSET,
    );
    Bounds::new(
        point(px(face.left), px(face.top)),
        size(px(face.right - face.left), px(face.bottom - face.top)),
    )
}

#[test]
fn standard_menus_only_contain_supported_commands_and_compact_status() {
    use FileCommand::{New, Open, Save, SaveAs};
    use MenuItem::{Close, Command, Details, Identity, Rule};

    assert_eq!(
        menu_items([New, Open].into_iter(), false),
        [Command(New), Command(Open)]
    );
    assert_eq!(
        menu_items([SaveAs].into_iter(), true),
        [Identity, Rule, Command(SaveAs), Rule, Details, Close]
    );
    assert_eq!(
        menu_items(std::iter::empty(), true),
        [Identity, Rule, Details, Close]
    );
    assert_eq!(
        menu_items([New, Open, SaveAs].into_iter(), true),
        [
            Command(New),
            Command(Open),
            Rule,
            Identity,
            Rule,
            Command(SaveAs),
            Rule,
            Details,
            Close
        ]
    );
    assert_eq!(
        menu_items([New, Open, Save, SaveAs].into_iter(), true),
        [
            Command(New),
            Command(Open),
            Rule,
            Identity,
            Rule,
            Command(Save),
            Command(SaveAs),
            Rule,
            Details,
            Close,
        ]
    );
    assert_eq!(save_command(Save, true), Save);
    assert_eq!(save_command(Save, false), SaveAs);
    assert_eq!(save_command(SaveAs, true), SaveAs);
    assert_eq!(feedback(&FilePhase::Menu), None);
    assert_eq!(failure(FileKind::Open, FileError::Busy), text::FILES_BUSY);
    assert_eq!(failure(FileKind::Open, FileError::Stale), text::OPEN_AGAIN);
    for (error, fragment) in [
        (FileError::Busy, "Save busy. Try again shortly."),
        (
            FileError::Unavailable,
            "Save unavailable. Your edits are still open.",
        ),
        (FileError::Read, "Open failed · Check access"),
        (FileError::Write, "Save failed · Try another location"),
        (FileError::Exists, "Name taken · Choose a new name"),
        (FileError::Invalid, "Unsupported control characters"),
        (FileError::Stale, "Document changed · Check destination"),
        (
            FileError::Missing,
            "File moved or deleted · Use Save\u{a0}As",
        ),
        (
            FileError::Unreadable,
            "Cannot compare that file · Choose a new name",
        ),
        (
            FileError::UnsupportedTarget,
            "Cannot save over that item · Choose a new name",
        ),
        (
            FileError::OwnMoved,
            "This tab's own file · Choose a new name",
        ),
        (
            FileError::OpenElsewhere,
            "Open in another tab · Choose a new name",
        ),
        (
            FileError::Unverified,
            "Could not check open tabs · Choose a new name",
        ),
    ] {
        assert_eq!(
            feedback(&FilePhase::Failed {
                kind: FileKind::SaveAs,
                error,
                path: Some("private/destination.txt".into()),
            }),
            Some(fragment)
        );
    }
}

#[test]
fn file_details_stays_usable_through_a_background_save() {
    let working = FilePhase::Working {
        kind: FileKind::Save,
        path: "note.txt".into(),
    };
    let failed = FilePhase::Failed {
        kind: FileKind::Save,
        path: None,
        error: FileError::Write,
    };
    // Progress has no rows to act on. Details has Back and text to scroll.
    assert!(save_holds_keys(&working, false));
    for phase in [&working, &FilePhase::Menu, &failed] {
        assert!(!save_holds_keys(phase, true));
    }

    // The row that opened the details is only drawn once the save settles.
    assert_eq!(DetailsReturn::new(&working), DetailsReturn::Card);
    for settled in [&FilePhase::Menu, &failed] {
        assert_eq!(DetailsReturn::new(settled), DetailsReturn::Row);
    }
}

#[test]
fn reopened_details_keep_a_failed_save_without_repeating_progress() {
    // Going Back to the progress first leaves the failure in the phase.
    let failed = FilePhase::Failed {
        kind: FileKind::Save,
        path: None,
        error: FileError::Write,
    };
    assert_eq!(details_failure(&failed, None), Some(text::SAVE_FAILED));
    let working = FilePhase::Working {
        kind: FileKind::Save,
        path: "note.txt".into(),
    };
    // The state line already says that the save is running.
    assert_eq!(details_failure(&working, None), None);
    assert_eq!(details_failure(&FilePhase::Menu, None), None);
    // A failure that arrived while the details were open stays.
    let kept = Some(text::SAVE_FAILED);
    assert_eq!(details_failure(&FilePhase::Menu, kept), kept);
}

#[test]
fn a_failed_save_leaves_open_details_alone_unless_versions_need_comparing() {
    for (menu, details) in [(true, false), (false, true), (true, true)] {
        assert!(failure_keeps_page(menu, details, false));
        assert!(!failure_keeps_page(menu, details, true));
    }
    // Plain progress turns into the menu with its failure.
    assert!(!failure_keeps_page(false, false, false));
}

#[test]
fn file_feedback_identical_retry_creates_a_fresh_status() {
    use gpui::Element;

    let render_failure = |attempt| {
        let failed = FilePhase::Failed {
            kind: FileKind::SaveAs,
            path: Some("existing.txt".into()),
            error: FileError::Exists,
        };
        feedback_line(
            attempt,
            feedback(&failed).expect("failure feedback"),
            matches!(failed, FilePhase::Failed { .. }),
            None,
            FEEDBACK_LINE_HEIGHT,
            Palette::for_scheme(pell_design::appearance::ColorScheme::Light),
        )
    };
    let failure = render_failure(2);
    let redraw = render_failure(2);
    let retry = render_failure(3);
    assert_eq!(Element::id(&failure), Element::id(&redraw));
    assert_ne!(Element::id(&failure), Element::id(&retry));
    for line in [failure, redraw, retry] {
        assert_eq!(line.a11y_role(), Some(Role::Status));
        let mut node = gpui::accesskit::Node::new(Role::Status);
        line.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some(text::NAME_TAKEN));
        assert_eq!(node.value(), Some(text::NAME_TAKEN));
    }
}

#[test]
fn saving_status_exposes_the_full_chosen_destination() {
    let path = Path::new("projects/notes/chosen copy.txt");
    let phase = FilePhase::Working {
        kind: FileKind::SaveAs,
        path: path.into(),
    };
    let line = feedback_line(
        1,
        feedback(&phase).expect("saving feedback"),
        false,
        phase.path(),
        FEEDBACK_LINE_HEIGHT,
        Palette::for_scheme(pell_design::appearance::ColorScheme::Light),
    );
    assert_eq!(line.a11y_role(), Some(Role::Status));
    let mut node = gpui::accesskit::Node::new(Role::Status);
    line.write_a11y_info(&mut node);
    assert_eq!(node.label(), Some(text::SAVING));
    assert_eq!(node.value(), Some("projects/notes/chosen copy.txt"));
}

#[test]
fn popup_tracks_its_invoker_and_stays_inside_the_client() {
    use pell_platform::Caption;
    for width in [430., 430.5, 629.75, 630., 630.25, 930., 930.25, 4300.75] {
        for native in [
            Caption::System,
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.25),
                height: px(68.5),
            },
        ] {
            let client = size(px(width), px(380.));
            let frame = super::chrome::Chrome::layout(native, client.width);
            let pane = pell_design::placement::panels::Bounds {
                start: 0.,
                end: width,
            };
            let input = frame.header_input(client.width, pane, true, &[120.], 0, 0.);
            let header = pell_design::placement::shell::document_header(input);
            let plus = menu_trigger(header.menu_face(false));
            let identity = menu_trigger(header.menu_face(true));
            let caption = caption_bounds(native, frame, client.width);
            let start = placement::Fit::new(client, plus, false, caption);
            let end = placement::Fit::new(client, identity, true, caption);
            assert_eq!(start.width(), px(220.));
            assert_eq!(end.width(), px(220.));
            // A menu under plus can reach the caption buttons and drops below them.
            let left = plus.left().min(client.width - px(230.));
            let top = caption
                .filter(|native| left < native.right() && left + px(220.) > native.left())
                .map_or(px(45.), |native| native.bottom().max(px(45.)));
            assert_eq!(start.origin(px(180.)), point(left, top));
            assert_eq!(
                end.origin(px(180.)),
                point(
                    identity.right().min(client.width - px(10.)) - end.width(),
                    px(45.)
                )
            );
            for face in [plus, identity] {
                assert_eq!(face.top(), px(11.));
                assert_eq!(face.bottom(), px(39.));
            }
            assert_eq!(plus.size.width, frame.button);
            assert_eq!(identity.size.width, frame.button);
            assert_eq!(frame.compact_file, width <= 630.);
            assert!(plus.right() < identity.left());

            // Folded controls open their menus from More, clear of the caption.
            let input = frame.header_input(client.width, pane, false, &[212.; 120], 0, 43.);
            let crowded = pell_design::placement::shell::document_header(input);
            let more = menu_trigger(crowded.menu_face(true));
            let fit = placement::Fit::new(client, more, true, caption);
            assert_eq!(more, menu_trigger(crowded.more));
            assert!(more.right() < client.width - frame.trailing);
            assert!(fit.origin(px(180.)).x + fit.width() <= more.right());
        }
    }
}
