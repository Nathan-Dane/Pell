//! The window before its first file arrives or after its last tab closes.
mod launch;
use super::{
    ButtonKind, ControlId, Host, Palette, application, button, desktop, frame,
    icon::{IconSize, icon, lead},
    modal, viewport,
};
use gpui::{Context, Div, FocusHandle, Stateful, Window, div, prelude::*, px};
use launch::Phase;
pub(super) use launch::{LaunchKeys, Opening};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET, placement::CLEAR};
use pell_views::{
    operations::FileCommand,
    presentation::files::labels::{EMPTY_WINDOW, RELEASE_KEYS},
    tool::Tool,
};

/// The first command takes focus when the last tab closes.
const COMMANDS: [FileCommand; 2] = [FileCommand::New, FileCommand::Open];
const BUTTON_WIDTH: f32 = 132.;

fn control_id(command: FileCommand) -> ControlId {
    ("empty-window", command.index())
}

/// What a file picker's answer returns to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerReturn {
    /// The document, menu or decision the picker was opened from.
    Invoker,
    /// The window is still empty.
    Empty,
    /// A document arrived behind the picker. It owns focus and input now, so
    /// the answer must leave both alone, including an unfinished composition.
    Arrived,
}

impl PickerReturn {
    pub(super) fn new(began_empty: bool, empty: bool) -> Self {
        match (began_empty, empty) {
            (false, _) => Self::Invoker,
            (true, true) => Self::Empty,
            (true, false) => Self::Arrived,
        }
    }
}

/// How the window's own buttons stand while something else is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Commands {
    Live,
    /// A menu from the header is open over them.
    Waiting,
    /// A sheet or a menu in Files owns input. They only show around it.
    Covered,
}

impl Commands {
    fn new(menu: bool, covered: bool) -> Self {
        if covered {
            Self::Covered
        } else if menu {
            Self::Waiting
        } else {
            Self::Live
        }
    }
}

/// Whether Escape in the empty window clears this message. One about a folder
/// stays for as long as it is true.
fn dismissible(message: &frame::Message) -> bool {
    !matches!(message.id, "folder-choice" | "folder-listing")
}

/// Center the buttons, moving down only for messages that would cover them.
pub(super) fn button_top(height: f32, messages: f32) -> f32 {
    let center = (height - CONTROL_HEIGHT) / 2.;
    let lowest = height - CONTROL_HEIGHT - CLEAR;
    center.max(messages + CLEAR).min(lowest)
}

impl Host {
    /// Whether the desktop window has no document. The examples always have one.
    pub(super) fn window_empty(&self) -> bool {
        self.sessions.active().is_none()
    }

    pub(super) fn empty_focus(&mut self, command: FileCommand, cx: &Context<Self>) -> FocusHandle {
        self.button_focus(control_id(command), cx).clone()
    }

    pub(super) fn focus_empty_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            window.focus(&self.focus, cx);
            return;
        }
        // Files keeps the focus it has. Its sheet covers the buttons.
        if self.sidebar_focused(window, cx) {
            return;
        }
        let focus = match self.cover_focus(cx) {
            Some(search) => search,
            None => self.empty_focus(FileCommand::Open, cx),
        };
        window.focus(&focus, cx);
    }

    /// Escape clears a finished message. Progress stays until its work ends.
    fn dismiss_empty_messages(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(escape) = modal::Escape::from_event(event) else {
            return;
        };
        if !self
            .file_messages(None)
            .any(|message| dismissible(&message))
        {
            return;
        }
        if escape == modal::Escape::Fresh {
            self.modal_press = None;
            self.file_notice.replace(None);
            self.file_failure = None;
            self.clear_settings_notice();
            self.file_hold = false;
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn empty_window(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let phase = self.opening.as_ref().map(Opening::phase);
        let title = self
            .opening
            .as_ref()
            .map_or_else(|| EMPTY_WINDOW.to_owned(), |request| request.title(window));
        if self.last_title != title {
            window.set_window_title(&title);
            self.last_title = title;
        }
        let client = window.viewport_size();
        let depth = self.chrome(window).depth;
        let progress = match phase {
            Some(Phase::Quiet) => None,
            Some(Phase::Ready) => Some(RELEASE_KEYS),
            _ => self.background_file_feedback(),
        };
        // Beside a dock, everything here goes in the space that is left.
        let pane = self.document_pane(window);
        let mut messages = 0_f32;
        // A sheet shows them itself.
        let notices = if self.sheet_open() {
            Vec::new()
        } else {
            self.file_notices(p, pane.width(), depth, progress, window, |bottom| {
                messages = messages.max(bottom.into())
            })
        };
        let state = Commands::new(self.tabs.menu.is_some(), self.modal_open());
        let epoch = self.tabs.epoch();
        let cancel = self
            .opening
            .as_ref()
            .filter(|_| matches!(phase, Some(Phase::Cancel | Phase::Ready)))
            .map(|request| request.generation);
        let mut buttons = Vec::new();
        if let Some(generation) = cancel {
            buttons.push(self.launch_button(generation, false, p, cx));
            if phase == Some(Phase::Ready) {
                buttons.push(self.launch_button(generation, true, p, cx));
            }
        } else if phase.is_none() {
            buttons.extend(COMMANDS.map(|command| {
                let focus = self.empty_focus(command, cx);
                let id = control_id(command);
                let kind = if state == Commands::Waiting {
                    ButtonKind::Disabled
                } else {
                    ButtonKind::Normal
                };
                let face = button(self.tab_navigation, cx, p, id, command.label(), kind)
                    .aria_keyshortcuts(command.accessible_shortcuts());
                let face = if state == Commands::Covered {
                    desktop::passive_face(face)
                } else {
                    face
                };
                let face = face
                    .w(px(BUTTON_WIDTH))
                    .child(lead(command.tool().icon(), p.ink))
                    .child(gpui::Text::new_inaccessible(command.label().into()));
                if state != Commands::Live {
                    return face;
                }
                // The epoch retires a press or held key from the closed document.
                self.guarded_action(
                    face,
                    modal::Target::Desktop(epoch, command.index()),
                    &focus,
                    cx,
                    move |host, window, cx| host.start_command(command, window, cx),
                )
            }));
        }
        application("empty-window", p)
            .aria_label(self.last_title.clone())
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    // Use the drawn phase. A timer may have fired before the button
                    // has appeared, or the document may already have arrived.
                    if !host.desktop_current(epoch)
                        || !host.window_empty()
                        || host.tabs.menu.is_some()
                    {
                        return;
                    }
                    if let Some(generation) = cancel
                        && modal::Escape::from_event(event) == Some(modal::Escape::Fresh)
                    {
                        host.cancel_launch(generation, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    } else if phase.is_none() {
                        host.dismiss_empty_messages(event, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(pane.start))
                    .right_0()
                    .top(px(button_top(client.height.into(), messages)))
                    .flex()
                    .justify_center()
                    .gap(px(CLEAR / 2.))
                    .children(buttons),
            )
            .when(!notices.is_empty(), |root| {
                root.child(viewport::in_pane(pane).children(notices))
            })
    }

    /// Files, where the header has it beside a document. Its button works in
    /// front of a sheet, so put this over the sheet's backdrop.
    pub(super) fn empty_files(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.files.is_none() || self.opening.is_some() || self.dialog.is_some() {
            return root;
        }
        let chrome = self.chrome(window);
        // The native drag region leaves this place to the button.
        self.islands.new_note = true;
        let available = !self.file_locked() && self.panel.is_none();
        let face = self
            .files_toggle(p, available, false, cx)
            .min_w(chrome.button)
            .w(chrome.button)
            .px_0()
            .child(icon(Tool::Files.icon(), IconSize::Medium, p.ink));
        // A press on the edge of either island must not reach the backdrop,
        // which would close the sheet.
        let covered = self.sheet_open();
        root.child(
            super::island(p)
                .when(covered, |el| el.occlude())
                .absolute()
                .top(px(frame::TOP))
                .left(chrome.new_left())
                .child(face),
        )
        .when(covered, |root| {
            root.child(
                div()
                    .absolute()
                    .top(px(frame::TOP))
                    .right(chrome.trailing)
                    .w(chrome.button + px(2. * ISLAND_INSET))
                    .h(px(frame::GROUP))
                    .occlude(),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picker_answer_leaves_a_document_that_arrived_behind_it_alone() {
        assert_eq!(PickerReturn::new(true, false), PickerReturn::Arrived);
        assert_eq!(PickerReturn::new(true, true), PickerReturn::Empty);
        // A picker opened over a document keeps its own route back.
        for empty in [false, true] {
            assert_eq!(PickerReturn::new(false, empty), PickerReturn::Invoker);
        }
    }

    #[test]
    fn a_sheet_takes_all_input_from_the_buttons_beneath_it() {
        assert_eq!(Commands::new(false, false), Commands::Live);
        assert_eq!(Commands::new(true, false), Commands::Waiting);
        for menu in [false, true] {
            assert_eq!(Commands::new(menu, true), Commands::Covered);
        }
    }

    #[test]
    fn escape_clears_what_happened_but_not_the_state_of_a_folder() {
        let all = frame::messages(frame::Messages {
            failure: Some("failure"),
            hold: Some("hold"),
            folder: [Some("choice"), Some("listing")],
            ..Default::default()
        });
        let cleared: Vec<_> = all.filter(dismissible).map(|message| message.id).collect();
        assert_eq!(cleared, ["file-failure", "file-hold"]);
    }

    #[test]
    fn messages_move_the_buttons_only_when_they_would_cover_them() {
        let center = button_top(390., 0.);
        assert_eq!(center + CONTROL_HEIGHT / 2., 195.);
        assert_eq!(button_top(390., 100.), center);
        assert_eq!(button_top(390., 220.), 220. + CLEAR);
        // The buttons stay inside the smallest window.
        assert!(button_top(390., 900.) + CONTROL_HEIGHT <= 390.);
    }
}
