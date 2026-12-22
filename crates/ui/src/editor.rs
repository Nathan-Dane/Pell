mod clipboard;
mod drag;
mod layout;
mod native;

use super::{Host, Screen, frame::Insets};
use gpui::accesskit::{Node, NodeId, TextPosition, TextSelection};
use gpui::{
    Bounds, Context, CursorStyle, Div, ElementInputHandler, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Role, ScrollEvent, Stateful, Window, canvas, div, prelude::*,
    px,
};
use layout::{Layout, Measured, RowMetrics};
use native::Native;
use pell_views::presentation::{
    Affinity, Anchor, Direction, Presenter, Selection, SourceCapture, SourceChange, SourceCommand,
    SourceInput, Zoom, files::labels, source_rows,
};
use std::{cell::LazyCell, rc::Rc};

#[derive(Default)]
pub(super) struct SavedViewport {
    pub(super) offset: Point<Pixels>,
    metrics: Option<layout::ReadingPosition>,
    pub(super) follow: bool,
}

pub(super) struct Editor {
    focus: FocusHandle,
    handler: Option<gpui::Entity<Native>>,
    measured: Option<Measured>,
    #[cfg(windows)]
    displaced: Option<std::sync::Arc<gpui::LineLayout>>,
    bounds: Option<Bounds<Pixels>>,
    offset: Point<Pixels>,
    displayed_offset: Point<Pixels>,
    maximum: Point<Pixels>,
    insets: Insets,
    // Only an intentional scroll detaches the viewport from the caret.
    track_caret: bool,
    offset_metrics: Option<layout::ReadingPosition>,
    preferred_x: Option<Pixels>,
    drag: Option<drag::Drag>,
    clipboard: Option<clipboard::Pending>,
}

fn zoom_key(zoom: Zoom, key: &str) -> Option<Zoom> {
    Some(match key {
        "=" | "+" => zoom.larger(),
        "-" => zoom.smaller(),
        "0" => Zoom::default(),
        _ => return None,
    })
}

fn line_height(zoom: Zoom) -> Pixels {
    px(pell_design::SOURCE_LINE_HEIGHT * zoom.factor())
}

// Return whether to reveal even if nothing moved, as for a stationary Home or End.
fn dispatch_key_command(
    presenter: &mut Presenter,
    input: &SourceCapture,
    command: SourceCommand,
) -> bool {
    use SourceCommand::{DocumentEdge, LineEdge, Move};
    let movement = matches!(command, LineEdge(..) | DocumentEdge(..) | Move(..));
    presenter.source_command(input, command).is_ok() && movement
}

impl Editor {
    fn set_measured(&mut self, frame: Option<Measured>) {
        #[cfg(windows)]
        layout::retention::update(&mut self.displaced, self.measured.as_ref(), frame.as_ref());
        self.measured = frame;
    }

    // Events can consume a newly zoomed layout before the next paint.
    fn adopt_offset(&mut self, layout: &Layout, metrics: layout::ReadingPosition) -> bool {
        let changed = self.offset != layout.offset;
        self.offset = layout.offset;
        self.displayed_offset = layout.offset;
        self.offset_metrics = Some(metrics);
        self.maximum = layout.maximum;
        changed
    }

    pub fn new(window: &mut Window, cx: &mut Context<Host>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_blur(&focus, window, Host::end_input).detach();
        cx.observe_window_activation(window, |host, window, cx| {
            if !window.is_window_active() {
                host.end_input(window, cx);
            } else if host.editor.focus.is_focused(window) {
                host.focus_editor(window, cx);
            }
        })
        .detach();
        Self {
            focus,
            handler: None,
            measured: None,
            #[cfg(windows)]
            displaced: None,
            bounds: None,
            offset: Default::default(),
            displayed_offset: Default::default(),
            maximum: Default::default(),
            insets: Default::default(),
            track_caret: true,
            offset_metrics: None,
            preferred_x: None,
            drag: None,
            clipboard: None,
        }
    }

    pub(super) fn reset_viewport(&mut self) {
        self.drag = None;
        self.clipboard = None;
        self.preferred_x = None;
        self.handler = None;
        self.set_measured(None);
        self.bounds = None;
        self.offset_metrics = None;
        self.maximum = Default::default();
        self.offset = Default::default();
        self.displayed_offset = Default::default();
        self.track_caret = true;
    }

    pub(super) fn exchange(&mut self, saved: &mut SavedViewport) {
        self.set_measured(None);
        std::mem::swap(&mut self.offset, &mut saved.offset);
        std::mem::swap(&mut self.offset_metrics, &mut saved.metrics);
        std::mem::swap(&mut self.track_caret, &mut saved.follow);
        self.displayed_offset = self.offset;
        self.bounds = None;
        self.preferred_x = None;
        self.drag = None;
    }

    /// Whether the last painted text was scrolled away from its left edge.
    pub(super) fn scrolled_sideways(&self) -> bool {
        self.displayed_offset.x > px(0.)
    }

    pub(super) fn reveal(&mut self) {
        self.track_caret = true;
    }

    fn active(&self, window: &Window) -> bool {
        window.is_window_active() && self.focus.is_focused(window)
    }

    pub(super) fn reveal_change(
        &mut self,
        before: &SourceCapture,
        after: &SourceCapture,
    ) -> SourceChange {
        let change = after.change_from(before);
        #[cfg(windows)]
        if before.is_marked() || after.is_marked() {
            self.displaced = None;
        }
        if change != SourceChange::Unchanged {
            self.clipboard = None;
            self.track_caret = true;
        }
        change
    }

    pub fn render(
        &mut self,
        presenter: &Presenter,
        insets: Insets,
        inert: bool,
        layer: crate::surfaces::Layer,
        window: &Window,
        cx: &mut Context<Host>,
    ) -> Stateful<Div> {
        let moved = self.insets != insets;
        self.insets = insets;
        let entity = cx.entity();
        let eligible = !inert && self.active(window);
        let registered = native::registration(&mut self.handler, eligible, || {
            cx.new(|_| Native(entity.downgrade()))
        })
        .map(|handler| handler.entity_id());
        let focus = self.focus.clone();
        let input = presenter.source_capture().expect("active source");
        let label = input.label();
        let selection = input.selection();
        // Keep the chosen rows with this capture even if the editor changes before prepaint.
        let reused = self
            .measured
            .as_ref()
            .filter(|_| registered.is_some())
            .and_then(|frame| frame.reusable_rows(presenter, &input, window));
        let (rows, value) = frame_content(
            reused,
            !inert && window.is_a11y_active(),
            || presenter.source_input().expect("active source"),
            |full| RowMetrics::measure(full, window),
        );
        let blank = rows.is_blank(&input);
        // The parent publishes synthetic children after canvas prepaint.
        let measured = value.as_ref().map(|_| Rc::new(std::cell::OnceCell::new()));
        let access = measured.clone();
        let scale = window.scale_factor();
        let surface = canvas(
            move |bounds, window, cx| {
                let editor = &entity.read(cx).editor;
                let scroll = (editor.offset, editor.track_caret);
                let frame = Measured::new(input, bounds, editor, window, rows);
                if let Some(measured) = measured {
                    measured.get_or_init(|| frame.layout.clone());
                }
                (frame, entity, scroll)
            },
            move |bounds, (frame, entity, scroll), window, cx| {
                if !inert {
                    drag::listen(&entity, window);
                }
                let host = entity.read(cx);
                let editor = &host.editor;
                let active = !inert && host.capture(window).is_some();
                let layout = &frame.layout;
                // Invalidation schedules a frame. Only request one when the
                // registered editor's viewport actually moved or resized.
                if active
                    && registered.is_some()
                    && registered == editor.handler.as_ref().map(|h| h.entity_id())
                    && (moved || editor.bounds != Some(bounds) || editor.offset != layout.offset)
                {
                    window.invalidate_character_coordinates();
                }
                let source = layout.paint(&frame.input, active, &layer, window, cx);
                entity.update(cx, |host, cx| {
                    // A tab switch can retain focus while retiring this frame's handler.
                    // Queue the live adapter, but keep the render identity for geometry.
                    if let Some(handler) =
                        native::registration(&mut host.editor.handler, active, || {
                            cx.new(|_| Native(entity.downgrade()))
                        })
                        .cloned()
                    {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, handler), cx);
                    }
                    // Compare the scroll used for placement, before clamping or caret reveal.
                    // A superseded canvas must leave even the newer native metrics alone.
                    if scroll != (host.editor.offset, host.editor.track_caret)
                        || host.editor.insets != insets
                        || registered != host.editor.handler.as_ref().map(|h| h.entity_id())
                        || !frame_is_current(inert, host.modal_open(), host.dialog.is_some())
                        || registered.is_some() != host.input_presenter(window).is_some()
                    {
                        return;
                    }
                    let Some(Screen::Example(presenter)) = host.sessions.active_mut() else {
                        return;
                    };
                    if presenter
                        .adopt_source_frame(&frame.input, frame.reading)
                        .is_err()
                    {
                        return;
                    }
                    if let Some(source) = source {
                        layer.publish(source);
                    }
                    host.editor.bounds = Some(bounds);
                    host.editor.adopt_offset(&frame.layout, frame.metrics);
                    host.editor
                        .set_measured(registered.is_some().then_some(frame));
                });
            },
        )
        .size_full();
        if inert {
            return div().id("inactive-editor").size_full().child(surface);
        }
        super::frame::AccessibleFocus::Source
            .track(div().id("sample-editor"), &self.focus, cx)
            .role(Role::MultilineTextInput)
            .aria_label(label)
            .when(blank, |editor| {
                editor.aria_placeholder(labels::START_WRITING)
            })
            .when_some(value.zip(access), |editor, (value, access)| {
                editor
                    .aria_value(value.clone())
                    .a11y_synthetic_children(move |builder| {
                        super::viewport::report_beside_dock(
                            builder.parent_node(),
                            insets.leading,
                            scale,
                        );
                        report_selection(
                            builder,
                            &value,
                            selection,
                            access.get().map(AsRef::as_ref),
                            scale,
                        )
                    })
            })
            .size_full()
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
            .on_scroll(cx.listener(Host::scroll_source))
            .on_mouse_down(MouseButton::Left, cx.listener(Host::place_caret))
            .on_key_down(cx.listener(Host::editor_key))
            .child(surface)
    }

    pub(super) fn paint_only(
        &self,
        input: SourceInput,
        insets: Insets,
        caption_mask: Option<Bounds<Pixels>>,
    ) -> Div {
        let offset = self.displayed_offset;
        let metrics = self.offset_metrics;
        div().size_full().overflow_hidden().child(
            canvas(
                move |bounds, window, _| {
                    Layout::with_viewport(&input, bounds, insets, offset, metrics, window)
                        .clear_passive_caption(caption_mask)
                },
                |_, layout, window, cx| layout.paint_passive(window, cx),
            )
            .size_full(),
        )
    }
}

fn frame_content(
    reused: Option<Rc<RowMetrics>>,
    accessible: bool,
    project: impl FnOnce() -> SourceInput,
    measure: impl FnOnce(&SourceInput) -> Rc<RowMetrics>,
) -> (Rc<RowMetrics>, Option<gpui::SharedString>) {
    let full = LazyCell::new(project);
    let rows = reused.unwrap_or_else(|| measure(&full));
    let value = accessible.then(|| gpui::SharedString::from(accessible_text(&full.text)));
    (rows, value)
}

// AccessKit recognizes LF and CRLF as hard breaks. Project lone CR as LF
// in both the parent and its runs, preserving byte and UTF-16 offsets.
fn accessible_text(text: &str) -> String {
    let mut value = String::with_capacity(text.len());
    for row in source_rows(text) {
        if &text[row.end..row.next] == "\r" {
            value.push_str(&text[row.start..row.end]);
            value.push('\n');
        } else {
            value.push_str(&text[row.start..row.next]);
        }
    }
    value
}

// AccessKit positions refer to characters in text runs, not UTF-16 offsets.
// This supplies readback only, without advertising SetTextSelection support.
fn report_selection(
    builder: &mut gpui::A11ySubtreeBuilder,
    text: &str,
    selection: Selection,
    layout: Option<&Layout>,
    scale: f32,
) {
    let reported = text_runs(text, selection, |index, mut node| {
        if let Some(layout) = layout {
            layout.describe_row(index, &mut node, scale);
        }
        let id = builder.synthetic_node_id(index);
        builder.push_child(id, node).then_some(id)
    });
    if let Some(selection) = reported {
        builder.parent_node().set_text_selection(selection);
    }
}

fn text_runs(
    text: &str,
    selection: Selection,
    mut push: impl FnMut(usize, Node) -> Option<NodeId>,
) -> Option<TextSelection> {
    let mut anchor = None;
    let mut focus = None;
    for (index, row) in source_rows(text).enumerate() {
        let line = &text[row.start..row.end];
        let mut lengths: Vec<_> = line.chars().map(|ch| ch.len_utf8() as u8).collect();
        if row.next > row.end {
            lengths.push((row.next - row.end) as u8);
        }
        let mut node = Node::new(Role::TextRun);
        node.set_value(&text[row.start..row.next]);
        node.set_character_lengths(lengths);
        let id = push(index, node)?;
        let position = |byte: usize| TextPosition {
            node: id,
            character_index: line[..row.column(byte)].chars().count(),
        };
        if anchor.is_none() && !row.precedes(selection.anchor.byte) {
            anchor = Some(position(selection.anchor.byte));
        }
        if focus.is_none() && !row.precedes(selection.head.byte) {
            focus = Some(position(selection.head.byte));
        }
    }
    Some(TextSelection {
        anchor: anchor?,
        focus: focus?,
    })
}

fn at(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

impl Host {
    /// Focus the text, or Files while it covers the text.
    pub(super) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let cover = self.cover_focus(cx);
        self.focus_control(cover.as_ref().unwrap_or(&self.editor.focus), window, cx);
    }

    pub(super) fn end_input(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.set_measured(None);
        self.editor.drag = None;
        self.editor.preferred_x = None;
        self.editor.clipboard = None;
        native::retire(&mut self.editor.handler, || {
            if let Some(Screen::Example(presenter)) = self.sessions.active_mut()
                && let Some(input) = presenter.source_capture()
            {
                presenter
                    .cancel_source(&input)
                    .expect("current source input");
                self.editor.track_caret |= input.is_marked();
                cx.notify();
            }
        });
    }

    /// Whether a menu, sheet or decision keeps input from the text.
    fn input_blocked(&self) -> bool {
        self.modal_open() || self.dialog.is_some()
    }

    fn input_presenter(&self, window: &Window) -> Option<&Presenter> {
        let Some(Screen::Example(presenter)) = self.sessions.active() else {
            return None;
        };
        if self.input_blocked() || !self.editor.active(window) {
            return None;
        }
        Some(presenter)
    }

    fn capture(&self, window: &Window) -> Option<SourceCapture> {
        self.input_presenter(window)?.source_capture()
    }

    fn update_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Presenter, &SourceCapture),
    ) {
        let Some(input) = self.capture(window) else {
            return;
        };
        let Some(Screen::Example(presenter)) = self.sessions.active_mut() else {
            return;
        };
        change(presenter, &input);
        self.notify_input(&input, window, cx);
    }

    fn notify_input(&mut self, input: &SourceCapture, window: &mut Window, cx: &mut Context<Self>) {
        // A caret move or the start of a drag also claims focus, even
        // when the document revision stays the same.
        self.sessions.yield_focus();
        self.editor.preferred_x = None;
        self.press = None;
        if let Some(after) = self.capture(window) {
            match self.editor.reveal_change(input, &after) {
                SourceChange::Text => window.notify_text_input_changed(&self.editor.focus),
                SourceChange::Selection => window.notify_text_selection_changed(&self.editor.focus),
                SourceChange::Unchanged => {}
            }
        }
        // A refused edit may still have changed the status.
        cx.notify();
    }

    pub(super) fn focus_control(
        &self,
        target: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_focus(window, cx, |window, cx| {
            window.focus(target, cx);
        });
    }

    pub(super) fn change_focus(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Window, &mut Context<Self>),
    ) {
        #[cfg(windows)]
        let was_focused = self.editor.focus.is_focused(window);
        change(window, cx);
        // WM_CHAR can arrive without a key event to flush the focus change.
        // Reinstall input after dispatch releases the host and before the next
        // message. A blurred draw clears the slot even if on_blur hasn't run.
        #[cfg(windows)]
        if needs_input_draw(
            was_focused,
            self.editor.focus.is_focused(window),
            self.editor.handler.is_some(),
        ) {
            let focus = self.editor.focus.clone();
            window.defer(cx, move |window, cx| {
                if window.is_window_active() && focus.is_focused(window) {
                    window.draw(cx).clear(cx);
                }
            });
        }
    }

    fn scroll_source(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_blocked() {
            return;
        }
        let mut delta = event.delta.pixel_delta(
            self.editor
                .offset_metrics
                .map_or_else(|| line_height(Zoom::default()), |p| p.height),
        );
        if event.modifiers.shift && delta.x == px(0.) {
            delta = gpui::point(delta.y, px(0.));
        }
        let editor = &mut self.editor;
        let next = layout::clamp_offset(editor.offset - delta, editor.maximum);
        if next != editor.offset {
            editor.offset = next;
            editor.track_caret = false;
            if editor.active(window) {
                window.invalidate_character_coordinates();
            }
            if editor.drag.is_some() {
                self.drag_to(event.position, false, window, cx);
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn place_caret(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_blocked() {
            return;
        }
        self.press = None;
        self.editor.drag = None;
        self.focus_control(&self.editor.focus, window, cx);
        let Some(byte) = self.input_presenter(window).and_then(|presenter| {
            let input = presenter.source_capture()?;
            Layout::for_interaction(presenter, &input, &self.editor, window)?.hit(event.position)
        }) else {
            return;
        };
        self.move_to(byte, event.modifiers.shift, window, cx);
        self.editor.drag = self.capture(window).and_then(drag::Drag::new);
        // Keep the pressed row under the pointer until this becomes
        // either a completed click or an intentional drag.
        if self.editor.drag.is_some() {
            self.editor.track_caret = false;
        }
    }

    fn move_to(&mut self, byte: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.update_input(window, cx, |p, input| {
            let head = at(byte);
            let anchor = if extend {
                input.selection().anchor
            } else {
                head
            };
            let _ = p.select_source(input, Selection { anchor, head });
        });
    }

    fn editor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use Direction::{Next, Previous};
        use SourceCommand::*;
        self.editor.drag = None;
        let key = &event.keystroke;
        let mods = key.modifiers;
        if super::is_traversal(key) && self.editor.active(window) {
            // Tab traversal belongs to the surface. Retire before it moves
            // focus, even if Shift-Tab returns here before the next paint.
            self.end_input(window, cx);
            return;
        }
        if mods.alt {
            return;
        }
        let Some(presenter) = self.input_presenter(window) else {
            return;
        };
        let Some(input) = presenter.source_capture() else {
            return;
        };
        let shortcut = if cfg!(target_os = "macos") {
            mods.platform && !mods.control
        } else {
            mods.control && !mods.platform
        };
        if shortcut
            && !mods.shift
            && !input.is_marked()
            && let Some(command) = clipboard::shortcut(&key.key)
        {
            self.clipboard(&input, command, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if input.is_marked() {
            return;
        }
        if shortcut && let Some(zoom) = zoom_key(input.viewport().zoom, &key.key) {
            if zoom != input.viewport().zoom
                && let Some(Screen::Example(presenter)) = self.sessions.active_mut()
                && presenter.zoom_source(&input, zoom).is_ok()
            {
                #[cfg(windows)]
                {
                    self.editor.displaced = None;
                }
                self.editor.preferred_x = None;
                window.invalidate_character_coordinates();
                cx.notify();
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let command = if shortcut {
            match key.key.as_str() {
                "home" => DocumentEdge(Previous, mods.shift),
                "end" => DocumentEdge(Next, mods.shift),
                "left" if cfg!(target_os = "macos") => LineEdge(Previous, mods.shift),
                "right" if cfg!(target_os = "macos") => LineEdge(Next, mods.shift),
                "up" if cfg!(target_os = "macos") => DocumentEdge(Previous, mods.shift),
                "down" if cfg!(target_os = "macos") => DocumentEdge(Next, mods.shift),
                "a" if !mods.shift => SelectAll,
                "z" if mods.shift => Redo,
                "z" => Undo,
                "y" if !mods.shift => Redo,
                _ => return,
            }
        } else if !mods.platform && !mods.control {
            match key.key.as_str() {
                "home" => LineEdge(Previous, mods.shift),
                "end" => LineEdge(Next, mods.shift),
                "left" => Move(Previous, mods.shift),
                "right" => Move(Next, mods.shift),
                "backspace" => Delete(Previous),
                "delete" => Delete(Next),
                "enter" => Newline,
                "up" | "down" | "pageup" | "pagedown" => {
                    let Some(mut layout) =
                        Layout::for_interaction(presenter, &input, &self.editor, window)
                    else {
                        return;
                    };
                    let (byte, column, page_y) = layout.vertical(
                        input.selection().head.byte,
                        matches!(key.key.as_str(), "up" | "pageup"),
                        matches!(key.key.as_str(), "pageup" | "pagedown"),
                        self.editor.preferred_x,
                    );
                    self.move_to(byte, mods.shift, window, cx);
                    if let Some(y) = page_y {
                        layout.offset.y = y;
                        let (metrics, _) = layout.reading_position(input.binding());
                        if self.editor.adopt_offset(&layout, metrics) {
                            window.invalidate_character_coordinates();
                        }
                    }
                    self.editor.preferred_x = Some(column);
                    self.editor.track_caret = true;
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
        } else {
            return;
        };
        let Some(Screen::Example(presenter)) = self.sessions.active_mut() else {
            return;
        };
        let reveal = dispatch_key_command(presenter, &input, command);
        self.notify_input(&input, window, cx);
        self.editor.track_caret |= reveal;
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// Whether a painted frame may update the editor's bounds and reading place.
/// An inert frame still can while the menu or sheet above it is open. A frame
/// from before that changed cannot, nor can the backdrop of a decision.
fn frame_is_current(inert: bool, modal: bool, decision: bool) -> bool {
    inert == modal && !decision
}

#[cfg(any(windows, test))]
fn needs_input_draw(was_focused: bool, focused: bool, registered: bool) -> bool {
    focused && (!was_focused || !registered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_back_to_editor_refreshes_even_a_retained_handler() {
        for registered in [false, true] {
            assert!(needs_input_draw(false, true, registered));
            assert!(!needs_input_draw(true, false, registered));
            assert!(!needs_input_draw(false, false, registered));
        }
        assert!(needs_input_draw(true, true, false));
        assert!(!needs_input_draw(true, true, true));
    }

    #[test]
    fn frames_beneath_a_sheet_keep_the_editor_geometry_current() {
        // Resizing under a menu or sheet updates the inert text's bounds.
        assert!(frame_is_current(true, true, false));
        assert!(frame_is_current(false, false, false));
        // Opening or closing the sheet retires the frame before the change.
        assert!(!frame_is_current(false, true, false));
        assert!(!frame_is_current(true, false, false));
        for (inert, modal) in [(true, true), (false, false)] {
            assert!(!frame_is_current(inert, modal, true));
        }
    }

    #[test]
    fn stationary_movement_reveals_the_caret_only_for_a_live_target() {
        let mut presenter = Presenter::untitled();
        let before = presenter.source_capture().expect("source");
        let home = || SourceCommand::DocumentEdge(Direction::Previous, false);
        assert!(dispatch_key_command(&mut presenter, &before, home()));
        let after = presenter.source_capture().expect("source");
        assert_eq!(after.change_from(&before), SourceChange::Unchanged);
        assert!(!dispatch_key_command(&mut presenter, &before, home()));
        assert!(!dispatch_key_command(
            &mut presenter,
            &after,
            SourceCommand::Newline
        ));
        assert_eq!(presenter.source_input().expect("source").text, "\n");
    }

    #[test]
    fn accessible_runs_expose_hard_breaks_and_keep_directed_positions() {
        let value = accessible_text("🌱\r\nx\ry\n");
        assert_eq!(value, "🌱\r\nx\ny\n");
        let selection = Selection {
            anchor: at(8),
            head: at(5),
        };
        let mut runs = Vec::new();
        let reported = text_runs(&value, selection, |index, node| {
            runs.push(node);
            Some(NodeId(index as u64))
        })
        .expect("selection");
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].value(), Some("🌱\r\n"));
        assert_eq!(runs[0].character_lengths(), &[4, 2]);
        assert_eq!(runs[1].value(), Some("x\n"));
        assert_eq!(runs[1].character_lengths(), &[1, 1]);
        assert_eq!(runs[2].value(), Some("y\n"));
        assert_eq!(runs[3].value(), Some(""));
        assert_eq!(reported.anchor.node, NodeId(2));
        assert_eq!(reported.anchor.character_index, 0);
        assert_eq!(reported.focus.node, NodeId(0));
        assert_eq!(reported.focus.character_index, 1);
    }
}
