use super::{Host, Icon, Palette, Screen, island};
use gpui::{Context, Div, KeyDownEvent, Window, prelude::*, px};
use pell_views::operations::{FileCommand, FileScope, FileTarget};
use pell_views::presentation::{Control, Intent, Presenter};

impl Host {
    pub(super) fn new_button(
        &mut self,
        p: Palette,
        item: Control,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let chrome = self.chrome(window);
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
        let key = &event.keystroke;
        let m = key.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        if !primary || m.alt || self.file_scope() != FileScope::Background {
            return false;
        }
        let command = match key.key.as_str() {
            "n" if !m.shift => FileCommand::New,
            "o" if !m.shift && self.files.is_some() => FileCommand::Open,
            "s" if self.files.is_some() => FileCommand::SaveAs,
            _ => return false,
        };
        let source = self.screen.file_source();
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
        if self.files.is_none() && matches!(self.screen, Screen::Inspection(_)) {
            pell_platform::guard_close(window, cx, Host::request_close);
        }
        self.press = None;
        self.note_focus = None;
        self.tab_navigation = false;
        self.editor.reset_viewport();
        self.screen = Screen::Example(Presenter::untitled());
        self.focus_editor(window, cx);
        cx.notify();
    }
}
