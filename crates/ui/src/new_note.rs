use super::{Host, Icon, Palette, Screen, island};
use gpui::{Context, Div, KeyDownEvent, Window, prelude::*, px};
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
        if !primary || m.alt || self.dialog.is_some() || self.panel.is_some() {
            return false;
        }
        if self.files.is_some() && (key.key == "s" || key.key == "o" && !m.shift) {
            if !event.is_held {
                self.pick_file(key.key == "s", window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if m.shift || key.key != "n" {
            return false;
        }
        let item = match &self.screen {
            Screen::Example(p) => p.present().new_note,
            Screen::Inspection(i) => Some(i.new_note()),
        };
        let Some(intent) = item.and_then(|c| c.activation) else {
            return false;
        };
        if !event.is_held {
            self.request_new(intent, window, cx);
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
        if self.panel.is_some() || self.dialog.is_some() || !intent.is_new() {
            return;
        }
        match &self.screen {
            Screen::Example(p) if p.accepts_document_intent(intent) => {}
            Screen::Inspection(i) if i.accepts_new(intent) => {}
            _ => return,
        }
        self.press = None;
        self.end_input(window, cx);
        if let Screen::Example(p) = &mut self.screen
            && let Some(request) = p.request_new()
        {
            self.show_confirmation(request, window, cx);
            cx.notify();
            return;
        }
        self.start_untitled(window, cx);
    }

    pub(super) fn start_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.is_none() && matches!(self.screen, Screen::Inspection(_)) {
            pell_platform::guard_close(window, cx, Host::request_close);
        }
        self.dialog = None;
        self.press = None;
        self.note_focus = None;
        self.tab_navigation = false;
        self.editor.reset_viewport();
        self.screen = Screen::Example(Presenter::untitled());
        self.focus_editor(window, cx);
        cx.notify();
    }
}
