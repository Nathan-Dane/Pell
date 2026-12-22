use super::{Host, Icon, Palette, Screen, island};
use gpui::{Context, Div, KeyDownEvent, Window, prelude::*, px};
use pell_views::operations::{FileCommand, FileMenu, FileScope, FileTarget};
use pell_views::presentation::{Control, Intent, Presenter, files::labels};

pub(super) fn file_shortcut(event: &KeyDownEvent) -> Option<FileCommand> {
    let key = &event.keystroke;
    let m = key.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    };
    if !primary || m.alt {
        return None;
    }
    FileCommand::shortcut(&key.key, m.shift)
}

impl Host {
    pub(super) fn new_button(
        &mut self,
        p: Palette,
        mut item: Control,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let chrome = self.chrome(window);
        if self.file_in_flight() {
            item.activation = None;
        }
        if self.files.is_some()
            && let Some(intent) = item.activation
            && FileMenu::leading(chrome.show_identity)
                .commands(
                    FileTarget::displayed(intent),
                    self.sessions.active().file_source(),
                    self.file_scope(),
                )
                .any(|command| command == FileCommand::SaveAs)
        {
            item.label = labels::START_WITH_SAVE;
        }
        island(p)
            .absolute()
            .top(px(super::frame::TOP))
            .left(chrome.new_left())
            .child(
                self.tracked_button(p, item, Some(Icon::New), cx)
                    .min_w(chrome.button)
                    .w(chrome.button),
            )
    }

    pub(super) fn new_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.files.is_some() && self.desktop_key(event, window, cx) {
            return true;
        }
        let Some(command) = file_shortcut(event) else {
            return false;
        };
        if self.file_in_flight() {
            self.hold_file_work(cx);
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if self.file_scope() != FileScope::Background {
            return false;
        }
        if command != FileCommand::New && self.files.is_none() {
            return false;
        }
        let source = self.sessions.active().file_source();
        let target = source.target(FileScope::Background);
        // Keep reserved file shortcuts consumed even on a read-only page.
        if matches!(command, FileCommand::New) && !target.allows(command, source, self.file_scope())
        {
            return false;
        }
        if !event.is_held {
            self.run_file(target, command, window, cx);
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(super) fn request_new(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_file(FileTarget::displayed(intent), FileCommand::New, window, cx);
    }

    pub(super) fn start_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.is_none() && matches!(self.sessions.active(), Screen::Inspection(_)) {
            pell_platform::guard_close(window, cx, Host::request_close);
        }
        self.press = None;
        self.note_focus = None;
        self.file_failure = None;
        self.tab_navigation = false;
        self.editor.reset_viewport();
        self.sessions
            .replace_active(Screen::Example(Presenter::untitled()));
        self.focus_editor(window, cx);
        cx.notify();
    }
}

#[test]
fn primary_file_shortcuts_distinguish_save_and_save_as() {
    for (key, expected) in [
        ("n", Some(FileCommand::New)),
        ("o", Some(FileCommand::Open)),
        ("s", Some(FileCommand::Save)),
        ("shift-s", Some(FileCommand::SaveAs)),
        ("shift-o", None),
        ("shift-n", None),
        ("alt-s", None),
        ("x", None),
    ] {
        let mut keystroke = gpui::Keystroke::parse(key).expect("file key");
        keystroke.modifiers.platform = cfg!(target_os = "macos");
        keystroke.modifiers.control = !cfg!(target_os = "macos");
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(file_shortcut(&event), expected);
    }
}
