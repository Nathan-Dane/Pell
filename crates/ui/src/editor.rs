mod clipboard;
mod layout;
mod native;

use super::{Host, LIGHT, Screen};
use gpui::{
    Bounds, Context, CursorStyle, Div, ElementInputHandler, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Role, Window, canvas, div, prelude::*, px, rgb,
};
use layout::Layout;
use native::Native;
use pell_views::presentation::{
    Affinity, Anchor, Direction, Presenter, Selection, SourceCommand, SourceInput,
};

pub(super) struct Editor {
    focus: FocusHandle,
    handler: Option<gpui::Entity<Native>>,
    bounds: Option<Bounds<Pixels>>,
    offset: Point<Pixels>,
}

impl Editor {
    pub fn new(window: &mut Window, cx: &mut Context<Host>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_blur(&focus, window, Host::end_input).detach();
        cx.observe_window_activation(window, |host, window, cx| {
            if !window.is_window_active() {
                host.end_input(window, cx);
            }
        })
        .detach();
        Self {
            focus,
            handler: None,
            bounds: None,
            offset: Default::default(),
        }
    }

    fn active(&self, window: &Window) -> bool {
        window.is_window_active() && self.focus.is_focused(window)
    }

    pub fn render(&mut self, input: SourceInput, window: &Window, cx: &mut Context<Host>) -> Div {
        let entity = cx.entity();
        let handler = self.active(window).then(|| {
            self.handler
                .get_or_insert_with(|| cx.new(|_| Native(entity.downgrade())))
                .clone()
        });
        let focus = self.focus.clone();
        let label = input.label;
        let selection = input.selection;
        let value = gpui::SharedString::from(input.text.clone());
        let surface = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if let Some(handler) = handler {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, handler), cx);
                }
                let editor = &entity.read(cx).editor;
                let layout = Layout::new(&input, bounds, editor, window);
                // Invalidation schedules a frame. Only request one when the
                // registered editor's viewport actually moved or resized.
                if editor.active(window)
                    && (editor.bounds != Some(bounds) || editor.offset != layout.offset)
                {
                    window.invalidate_character_coordinates();
                }
                layout.paint(&input, editor.active(window), window, cx);
                entity.update(cx, |host, _| {
                    host.editor.bounds = Some(bounds);
                    host.editor.offset = layout.offset;
                });
            },
        )
        .size_full();
        div().flex_1().min_h(px(0.)).min_w(px(0.)).child(
            div()
                .id("sample-editor")
                .track_focus(&self.focus)
                .role(Role::MultilineTextInput)
                .aria_label(label)
                .aria_value(value.clone())
                .a11y_synthetic_children(move |builder| {
                    report_selection(builder, &value, selection)
                })
                .size_full()
                .cursor(CursorStyle::IBeam)
                .border_2()
                .rounded_lg()
                .border_color(rgb(LIGHT.line))
                .focus(|style| style.border_color(rgb(LIGHT.accent)))
                .p_2()
                .overflow_hidden()
                // Capture before the focusable surface handles mouse down.
                // Returning here in the same frame can coalesce the blur.
                .on_mouse_down_out(cx.listener(|host, _, window, cx| host.end_input(window, cx)))
                .on_mouse_down(MouseButton::Left, cx.listener(Host::place_caret))
                .on_key_down(cx.listener(Host::editor_key))
                .child(surface),
        )
    }
}

// AccessKit positions refer to characters in text runs, not UTF-16 offsets.
// Report the projected selection, including the empty row after a final LF.
// This supplies readback only, without advertising SetTextSelection support.
fn report_selection(builder: &mut gpui::A11ySubtreeBuilder, text: &str, selection: Selection) {
    use gpui::accesskit::{Node, TextPosition, TextSelection};
    let mut start = 0;
    for (row, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        let next = (end + 1).min(text.len());
        let mut lengths: Vec<_> = line.chars().map(|ch| ch.len_utf8() as u8).collect();
        if next > end {
            if line.ends_with('\r') {
                lengths.pop();
                lengths.push(2);
            } else {
                lengths.push(1);
            }
        }
        let mut node = Node::new(Role::TextRun);
        node.set_value(&text[start..next]);
        node.set_character_lengths(lengths);
        let id = builder.synthetic_node_id(row);
        if !builder.push_child(id, node) {
            return;
        }
        start = next;
    }
    let position = |anchor: Anchor| {
        let prefix = &text[..anchor.byte];
        let line = prefix.rsplit('\n').next().unwrap_or_default();
        let line = if text[anchor.byte..].starts_with('\n') {
            line.strip_suffix('\r').unwrap_or(line)
        } else {
            line
        };
        TextPosition {
            node: builder.synthetic_node_id(prefix.matches('\n').count()),
            character_index: line.chars().count(),
        }
    };
    let selection = TextSelection {
        anchor: position(selection.anchor),
        focus: position(selection.head),
    };
    builder.parent_node().set_text_selection(selection);
}

fn at(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

impl Host {
    pub(super) fn end_input(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        native::retire(&mut self.editor.handler, || {
            if let Screen::Example(presenter) = &mut self.screen
                && let Some(input) = presenter.source_input()
            {
                presenter
                    .cancel_source(&input)
                    .expect("current sample input");
                cx.notify();
            }
        });
    }

    fn input(&self, window: &Window) -> Option<SourceInput> {
        let Screen::Example(presenter) = &self.screen else {
            return None;
        };
        if !self.editor.active(window) {
            return None;
        }
        presenter.source_input()
    }

    fn update_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Presenter, &SourceInput),
    ) {
        let Some(input) = self.input(window) else {
            return;
        };
        let Screen::Example(presenter) = &mut self.screen else {
            return;
        };
        change(presenter, &input);
        self.notify_input(&input, window, cx);
    }

    fn notify_input(&self, input: &SourceInput, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(after) = self.input(window) {
            if after.text != input.text || after.marked != input.marked {
                window.notify_text_input_changed(&self.editor.focus);
            } else if after.selection != input.selection {
                window.notify_text_selection_changed(&self.editor.focus);
            }
        }
        // A refused edit may still have changed the status.
        cx.notify();
    }

    fn place_caret(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.editor.focus, cx);
        // WM_CHAR can arrive without a key event to flush the focus change.
        // Install the new handler after mouse dispatch releases the host,
        // before Windows delivers the next message. Never reuse the old one.
        #[cfg(windows)]
        if self.editor.handler.is_none() {
            let focus = self.editor.focus.clone();
            window.defer(cx, move |window, cx| {
                if window.is_window_active() && focus.is_focused(window) {
                    window.draw(cx).clear(cx);
                }
            });
        }
        let Some(input) = self.input(window) else {
            return;
        };
        let Some(bounds) = self.editor.bounds else {
            return;
        };
        let Some(byte) = Layout::new(&input, bounds, &self.editor, window).hit(event.position)
        else {
            return;
        };
        self.move_to(byte, event.modifiers.shift, window, cx);
    }

    fn move_to(&mut self, byte: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.update_input(window, cx, |p, input| {
            let head = at(byte);
            let anchor = if extend { input.selection.anchor } else { head };
            let _ = p.select_source(input, Selection { anchor, head });
        });
    }

    fn editor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use Direction::{Next, Previous};
        use SourceCommand::*;
        let key = &event.keystroke;
        let mods = key.modifiers;
        if key.key == "tab"
            && !mods.alt
            && !mods.platform
            && !mods.control
            && self.editor.active(window)
        {
            // Tab traversal belongs to the surface. Retire before it moves
            // focus, even if Shift-Tab returns here before the next paint.
            self.end_input(window, cx);
            return;
        }
        if mods.alt {
            return;
        }
        let Some(input) = self.input(window) else {
            return;
        };
        if input.marked.is_some() {
            return;
        }
        let shortcut = if cfg!(target_os = "macos") {
            mods.platform && !mods.control
        } else {
            mods.control && !mods.platform
        };
        if shortcut
            && !mods.shift
            && let Some(command) = clipboard::shortcut(&key.key)
        {
            self.clipboard(&input, command, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let command = if shortcut {
            match key.key.as_str() {
                "a" if !mods.shift => SelectAll,
                "z" if mods.shift => Redo,
                "z" => Undo,
                "y" if !mods.shift => Redo,
                _ => return,
            }
        } else if !mods.platform && !mods.control {
            match key.key.as_str() {
                "left" => Move(Previous, mods.shift),
                "right" => Move(Next, mods.shift),
                "backspace" => Delete(Previous),
                "delete" => Delete(Next),
                "enter" => Newline,
                "up" | "down" => {
                    let Some(bounds) = self.editor.bounds else {
                        return;
                    };
                    let layout = Layout::new(&input, bounds, &self.editor, window);
                    let byte = layout.vertical(input.selection.head.byte, key.key == "up");
                    self.move_to(byte, mods.shift, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
        } else {
            return;
        };
        self.update_input(window, cx, |p, input| {
            let _ = p.source_command(input, command);
        });
        window.prevent_default();
        cx.stop_propagation();
    }
}
