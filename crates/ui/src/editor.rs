mod clipboard;
pub(crate) use clipboard::transfer;
mod drag;
mod layout;
mod native;

#[cfg(test)]
use super::content::frame_is_current;
use super::{Host, Screen, content::SourceFrame, frame::Insets};
use gpui::accesskit::{Node, NodeId, TextPosition, TextSelection};
use gpui::{
    Bounds, Context, Div, ElementInputHandler, FocusHandle, KeyDownEvent, MouseDownEvent, Pixels,
    Point, Role, Stateful, Window, canvas, div, prelude::*, px,
};
use layout::{Layout, Measured, RowMetrics};
use native::Native;
use pell_views::preferences::LineSpacing;
use pell_views::presentation::find::{Find, FindReply, Hits};
use pell_views::presentation::{
    Affinity, Anchor, Direction, Presenter, Selection, SourceCapture, SourceChange, SourceCommand,
    SourceInput, Zoom, source_rows,
};
use std::{cell::LazyCell, rc::Rc};

#[derive(Default)]
pub(super) struct SavedViewport {
    pub(super) offset: Point<Pixels>,
    metrics: Option<layout::ReadingPosition>,
    pub(super) follow: bool,
}

#[derive(Clone, Copy)]
struct SourceStyle {
    palette: crate::Palette,
    spacing: LineSpacing,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Placement {
    #[default]
    Programmatic,
    Keyboard,
    Pointer,
}

#[derive(Default)]
struct PaintEvent {
    capture: Option<SourceCapture>,
    deletion: Option<SourceCapture>,
    pointer: Option<crate::caret::settle::Pointer>,
    composing: bool,
    placement: Placement,
}

impl PaintEvent {
    fn retire(&mut self) {
        *self = Self::default();
    }

    fn observe(&mut self, input: &SourceCapture, after: &SourceCapture) {
        if after.change_from(input) != SourceChange::Unchanged {
            self.pointer = None;
            self.deletion = None;
            self.composing |= input.is_marked() || after.is_marked();
            self.capture = Some(after.clone());
            self.placement = Placement::Programmatic;
        }
    }

    fn keyboard(&mut self, input: &SourceCapture, delete: bool) {
        self.pointer = None;
        self.placement = Placement::Keyboard;
        self.deletion = (delete
            && !self.composing
            && !input.is_marked()
            && !input.selected().is_empty()
            && self.capture.as_ref().is_some_and(|after| {
                after.change_from(input) == SourceChange::Text
                    && after.selected() == (input.selected().start..input.selected().start)
            }))
        .then(|| input.clone());
    }

    fn press(&mut self, capture: Option<SourceCapture>) -> Option<drag::Drag> {
        self.pointer(capture.clone());
        capture.and_then(drag::Drag::new)
    }

    fn pointer(&mut self, capture: Option<SourceCapture>) {
        self.deletion = None;
        self.capture = capture;
        self.placement = Placement::Pointer;
    }
}

// Borrow the host's current episode at canvas paint, even while the field owns focus.
type FindInput = fn(&Host) -> Option<(&Find, &Rc<FindReply>)>;

pub(super) struct Editor {
    pub(crate) find: Option<FindInput>,
    pub(crate) find_cover: Option<pell_design::placement::browser::Area>,
    pub(crate) find_hit: Option<pell_design::placement::browser::Area>,
    pub(crate) slot: crate::caret::animation::Slot,
    animation: crate::caret::animation::Animation,
    event: PaintEvent,
    style: SourceStyle,
    focus: FocusHandle,
    handler: Option<gpui::Entity<Native>>,
    measured: Option<Measured>,
    #[cfg(windows)]
    displaced: Option<std::sync::Arc<gpui::LineLayout>>,
    bounds: Option<Bounds<Pixels>>,
    offset: Point<Pixels>,
    displayed_offset: Point<Pixels>,
    maximum: Point<Pixels>,
    pub(super) insets: Insets,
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

fn line_height(zoom: Zoom, spacing: LineSpacing) -> Pixels {
    let base = match spacing {
        LineSpacing::Compact => 20.,
        LineSpacing::Standard => pell_design::SOURCE_LINE_HEIGHT,
        LineSpacing::Relaxed => 29.,
    };
    px(base * zoom.factor())
}

// A selection count changes the bottom reveal margin without moving text.
// View still carries the resulting scroll, bounds and clip into motion.
fn motion_insets_changed(before: Insets, after: Insets) -> bool {
    Insets {
        below: after.below,
        ..before
    } != after
}

fn cancel_motion(eligible: bool, before: Insets, after: Insets) -> bool {
    !eligible || motion_insets_changed(before, after)
}

fn place_selection(p: &mut Presenter, input: &SourceCapture, byte: usize, extend: bool) {
    let head = at(byte);
    let anchor = if extend {
        input.selection().anchor
    } else {
        head
    };
    let _ = p.select_source(input, Selection { anchor, head });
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
    pub(super) fn set_style(&mut self, palette: crate::Palette, spacing: LineSpacing) {
        self.style = SourceStyle { palette, spacing };
    }

    fn set_measured(&mut self, frame: Option<Measured>) {
        #[cfg(windows)]
        layout::retention::update(&mut self.displaced, self.measured.as_ref(), frame.as_ref());
        if frame.is_none() {
            self.animation.cancel();
        }
        self.event.retire();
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
        cx.on_focus(&focus, window, |host, _, _| host.interrupt_find())
            .detach();
        cx.observe_window_activation(window, |host, window, cx| {
            if !window.is_window_active() {
                host.end_input(window, cx);
            } else if host.editor.focus.is_focused(window) {
                host.focus_editor(window, cx);
            }
        })
        .detach();
        Self {
            find: None,
            find_cover: None,
            find_hit: None,
            slot: crate::caret::animation::Slot::observe(window),
            animation: Default::default(),
            event: PaintEvent::default(),
            style: SourceStyle {
                palette: crate::window_palette(window),
                spacing: LineSpacing::default(),
            },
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
        self.animation.cancel();
        self.event.capture = None;
        self.event.deletion = None;
        self.event.pointer = None;
        self.track_caret = true;
    }

    pub(super) fn active(&self, window: &Window) -> bool {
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
        let previous = self.insets;
        let moved = self.insets != insets;
        self.insets = insets;
        let entity = cx.entity();
        let eligible = !inert && self.active(window);
        if cancel_motion(eligible, previous, insets) {
            self.animation.cancel();
        }
        let registered = native::registration(&mut self.handler, eligible, || {
            cx.new(|_| Native::new(entity.downgrade()))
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
            .and_then(|frame| {
                frame.reusable_rows(presenter, &input, self.style.palette.ink, window)
            });
        let retained_rows = reused.is_some();
        let (rows, value) = frame_content(
            reused,
            !inert && window.is_a11y_active(),
            || presenter.source_input().expect("active source"),
            |full| RowMetrics::measure(full, self.style.palette.ink, window),
        );
        // The source canvas fills the client, including the area behind a dock.
        // Reuse its rows to place the island in the same frame as the reveal.
        if self.find_cover.is_some() {
            let bounds = Bounds::new(Point::default(), window.viewport_size());
            self.find_hit = Layout::for_editor(&input, bounds, self, rows.clone())
                .visible_rects(input.selected())
                .next()
                .map(|hit| pell_design::placement::browser::Area {
                    left: hit.left().as_f32(),
                    top: hit.top().as_f32(),
                    width: hit.size.width.as_f32(),
                    height: hit.size.height.as_f32(),
                });
        }
        let blank = rows.is_blank(&input);
        // The parent publishes synthetic children after canvas prepaint.
        let measured = value.as_ref().map(|_| Rc::new(std::cell::OnceCell::new()));
        let access = measured.clone();
        let scale = window.scale_factor();
        let source_frame = SourceFrame {
            insets,
            inert,
            moved,
            registered,
            scale,
        };
        let surface = canvas(
            move |bounds, window, cx| {
                let editor = &entity.read(cx).editor;
                let scroll = editor.scroll_position();
                let frame = Measured::new(input, bounds, editor, window, rows);
                if let Some(measured) = measured {
                    measured.get_or_init(|| frame.layout.clone());
                }
                (frame, entity, scroll)
            },
            move |bounds, (mut frame, entity, scroll), window, cx| {
                if !inert {
                    drag::listen(&entity, window);
                }
                let host = entity.read(cx);
                let editor = &host.editor;
                let active = !inert && host.capture(window).is_some();
                let layout = &frame.layout;
                // Invalidation schedules a frame. Only request one when the
                // registered editor's viewport actually moved or resized.
                if source_frame.needs_coordinate_refresh(
                    active,
                    editor.handler_id(),
                    editor.bounds != Some(bounds)
                        || editor.offset != layout.offset
                        || editor
                            .offset_metrics
                            .is_some_and(|metrics| metrics.height != layout.height),
                ) {
                    window.invalidate_character_coordinates();
                }
                // Native registration below can replace a retired handler. Do
                // not let that make a superseded projection a motion target.
                let current = source_frame.is_current(host, scroll, window)
                    && source_frame.scale == window.scale_factor()
                    && layout.height
                        == line_height(frame.input.viewport().zoom, editor.style.spacing);
                let motion = host
                    .input_presenter(window)
                    .filter(|_| active && current && !host.sessions.is_terminal())
                    .and_then(|presenter| {
                        frame.sample(editor, presenter, retained_rows, window, cx)
                    });
                let find_reply = editor.find.and_then(|read| {
                    if !current || inert || host.sessions.is_terminal() {
                        return None;
                    }
                    let (find, reply) = read(host)?;
                    let Screen::Example(presenter) = host.sessions.active()? else {
                        return None;
                    };
                    layout::find_ranges(presenter, &frame.input, find, reply)?;
                    Some(Rc::clone(reply))
                });
                // Paint needs mutable app access, so borrow only from the validated reply.
                let find = find_reply.as_ref().and_then(|reply| match reply.hits() {
                    Hits::Text(ranges) => Some(ranges.as_slice()),
                    Hits::Cells(_) => None,
                });
                let source =
                    frame
                        .layout
                        .paint(&frame.input, motion.as_ref(), find, &layer, window, cx);
                drop(find_reply);
                entity.update(cx, |host, cx| {
                    // A tab switch can retain focus while retiring this frame's handler.
                    // Queue the live adapter, but keep the render identity for geometry.
                    if let Some(handler) =
                        native::registration(&mut host.editor.handler, active, || {
                            cx.new(|_| Native::new(entity.downgrade()))
                        })
                        .cloned()
                    {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, handler), cx);
                    }
                    if !current
                        || !source_frame.is_current(host, scroll, window)
                        || frame.layout.height
                            != line_height(frame.input.viewport().zoom, host.editor.style.spacing)
                    {
                        return;
                    }
                    if host
                        .sessions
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
        let readback = value.zip(access).map(|(value, layout)| Readback {
            value,
            layout,
            selection,
        });
        source_frame
            .mount(&self.focus, label, blank, readback, surface, cx)
            .capture_any_mouse_down(cx.listener(|host, _, _, _| host.interrupt_find()))
    }

    pub(super) fn handler_id(&self) -> Option<gpui::EntityId> {
        self.handler.as_ref().map(|h| h.entity_id())
    }

    pub(super) fn scroll_position(&self) -> (Point<Pixels>, bool) {
        (self.offset, self.track_caret)
    }

    pub(super) fn scroll_by(&mut self, delta: Point<Pixels>) -> bool {
        let next = layout::clamp_offset(self.offset - delta, self.maximum);
        if next == self.offset {
            return false;
        }
        self.offset = next;
        self.track_caret = false;
        true
    }

    pub(super) fn scroll_line_height(&self) -> Pixels {
        self.offset_metrics.map_or_else(
            || line_height(Zoom::default(), self.style.spacing),
            |p| p.height,
        )
    }

    pub(super) fn paint_only(
        &self,
        input: SourceInput,
        insets: Insets,
        caption_mask: Option<Bounds<Pixels>>,
        layer: crate::surfaces::Layer,
    ) -> Div {
        self.animation.cancel();
        let offset = self.displayed_offset;
        let metrics = self.offset_metrics;
        let style = self.style;
        div().size_full().overflow_hidden().child(
            canvas(
                move |bounds, window, _| {
                    Layout::with_viewport(&input, bounds, insets, offset, metrics, style, window)
                        .clear_passive_caption(caption_mask)
                },
                move |_, layout, window, cx| layout.paint_passive(&layer, window, cx),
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
    let value = accessible.then(|| {
        rows.accessible
            .get_or_init(|| gpui::SharedString::from(accessible_text(&full.text)))
            .clone()
    });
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

pub(super) struct Readback {
    pub value: gpui::SharedString,
    selection: Selection,
    layout: Rc<std::cell::OnceCell<Rc<Layout>>>,
}

impl Readback {
    // AccessKit positions refer to characters in text runs, not UTF-16 offsets.
    // This supplies readback only, without advertising SetTextSelection support.
    pub fn report(&self, builder: &mut gpui::A11ySubtreeBuilder, scale: f32) {
        let layout = self.layout.get();
        let reported = text_runs(&self.value, self.selection, |index, mut node| {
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

// Admission excludes preedit. A blur still retires the native handler,
// but must not replace the checked source target.
pub(super) fn retire_source(sessions: &mut pell_views::window::WindowSessions) -> Option<bool> {
    if sessions.checking_close() {
        return None;
    }
    let Screen::Example(presenter) = sessions.active_mut()? else {
        return None;
    };
    let input = presenter.source_capture()?;
    presenter
        .cancel_source(&input)
        .expect("current source input");
    Some(input.is_marked())
}

impl Host {
    /// Focus the text, or Files while it covers the text.
    pub(super) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let cover = self.cover_focus(cx);
        let cell = self
            .table_cell_input()
            .map(|input| input.read(cx).focus().clone());
        let focus = if self.table_surface().is_some() {
            cell.as_ref().unwrap_or(&self.grid_focus)
        } else {
            &self.editor.focus
        };
        self.focus_control(cover.as_ref().unwrap_or(focus), window, cx);
    }

    pub(crate) fn reveal_find_source(&mut self, window: &mut Window) {
        self.editor.clipboard = None;
        self.editor.drag = None;
        self.editor.preferred_x = None;
        self.editor.reveal();
        if self.editor.active(window) {
            window.notify_text_selection_changed(&self.editor.focus);
        }
    }

    pub(super) fn end_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_table(window, cx);
        self.editor.set_measured(None);
        self.editor.drag = None;
        self.editor.preferred_x = None;
        self.editor.clipboard = None;
        native::retire(&mut self.editor.handler, || {
            if let Some(marked) = retire_source(&mut self.sessions) {
                self.editor.track_caret |= marked;
                cx.notify();
            }
        });
    }

    /// Whether a menu, sheet or decision keeps input from the text.
    pub(super) fn input_blocked(&self) -> bool {
        self.modal_open() || self.dialog.is_some()
    }

    pub(super) fn input_presenter(&self, window: &Window) -> Option<&Presenter> {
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
        self.stop_for_input(cx);
        let Some(Screen::Example(presenter)) = self.sessions.active_mut() else {
            return;
        };
        change(presenter, &input);
        self.notify_input(&input, window, cx);
    }

    fn notify_input(&mut self, input: &SourceCapture, window: &mut Window, cx: &mut Context<Self>) {
        self.interrupt_find();
        // A caret move or the start of a drag also claims focus, even
        // when the document revision stays the same.
        self.sessions.yield_focus();
        self.editor.preferred_x = None;
        self.press = None;
        if let Some(after) = self.capture(window) {
            self.editor.event.observe(input, &after);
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

    pub(super) fn drag_after_scroll(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.drag.is_some() {
            self.drag_to(position, false, window, cx);
        }
    }

    pub(super) fn place_caret(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_blocked() {
            return;
        }
        self.press = None;
        self.editor.drag = None;
        self.focus_control(&self.editor.focus, window, cx);
        let Some((byte, previous)) = self.input_presenter(window).and_then(|presenter| {
            let input = presenter.source_capture()?;
            let byte = Layout::for_interaction(presenter, &input, &self.editor, window)?
                .hit(event.position)?;
            Some((byte, self.editor.event.live_pointer(presenter)))
        }) else {
            return;
        };
        self.move_to(byte, event.modifiers.shift, window, cx);
        // A quick release can clear the drag before the next paint.
        let capture = self.capture(window);
        self.editor.drag = self.editor.event.press(capture);
        self.editor
            .remember_pointer(previous, !event.modifiers.shift);
        // Keep the pressed row under the pointer until this becomes
        // either a completed click or an intentional drag.
        if self.editor.drag.is_some() {
            self.editor.track_caret = false;
        }
    }

    fn move_to(&mut self, byte: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.update_input(window, cx, |p, input| {
            place_selection(p, input, byte, extend);
        });
    }

    pub(super) fn editor_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                    let previous = self.editor.event.live_pointer(presenter);
                    self.move_to(byte, mods.shift, window, cx);
                    self.editor.event.vertical(&input, mods.shift, previous);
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
        let delete = matches!(command, Delete(_));
        let reveal = dispatch_key_command(presenter, &input, command);
        self.notify_input(&input, window, cx);
        self.editor.event.keyboard(&input, delete);
        self.editor.track_caret |= reveal;
        window.prevent_default();
        cx.stop_propagation();
    }
}

#[cfg(any(windows, test))]
fn needs_input_draw(was_focused: bool, focused: bool, registered: bool) -> bool {
    focused && (!was_focused || !registered)
}

#[cfg(feature = "native-checks")]
pub(super) fn composing_source_survives_close_until_unmark_before_x(name: &'static str) {
    crate::desktop::exercise_composing_close(
        name,
        pell_views::window::WindowSessions::new(Screen::Example(Presenter::untitled())),
        |host, _| host.editor.handler.clone().expect("registered source"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_keeps_motion_for_bottom_clearance_only_while_active() {
        let idle = Insets {
            below: px(64.),
            end: px(132.),
            ..Default::default()
        };
        let selected = Insets {
            below: px(79.),
            ..idle
        };
        assert!(idle != selected);
        assert!(!cancel_motion(true, idle, selected));
        assert!(!cancel_motion(true, selected, idle));
        assert!(cancel_motion(false, idle, selected));
        assert!(cancel_motion(false, idle, idle));
        for other in [
            Insets {
                leading: px(1.),
                ..selected
            },
            Insets {
                side: px(1.),
                ..selected
            },
            Insets {
                start: px(1.),
                ..selected
            },
            Insets {
                end: px(133.),
                ..selected
            },
            Insets {
                above: px(1.),
                ..selected
            },
        ] {
            assert!(cancel_motion(true, idle, other));
            assert!(cancel_motion(true, selected, other));
        }
    }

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
