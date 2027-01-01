use crate::{Palette, surfaces};
use gpui::{
    AppContext, Bounds, Context, CursorStyle, Div, ElementId, ElementInputHandler, Entity,
    EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, Stateful, TextStyle, Window, canvas, div, prelude::*, px,
    transparent_black,
};
use pell_design::appearance::SurfaceRole;
use pell_views::presentation::{
    ClipboardCommand, Direction, Rejection,
    field::{Command, Field, Target},
};

mod accessibility;
mod layout;
mod native;
pub(crate) mod search;
use layout::{Layout, Update};

type PendingClipboard = (ClipboardCommand, std::sync::Arc<()>, gpui::Task<()>);

/// Use one entity per mounted input session. Keep it across repaints and moves
/// between presentations. Retire it when its semantic target changes.
pub(crate) struct TextField {
    model: Field,
    animation: crate::caret::animation::Animation,
    previous: Option<Layout>,
    update: Update,
    focus: FocusHandle,
    handler: Option<Entity<native::Native>>,
    viewport: Option<(Bounds<Pixels>, TextStyle)>,
    offset: Pixels,
    dragging: bool,
    composing: bool,
    text_size: Pixels,
    clipboard: Option<PendingClipboard>,
    pause: std::rc::Weak<()>,
    retired: bool,
    inline: bool,
    armed: bool,
}

pub(crate) enum Event {
    Change(String),
    Submit(String),
    Escape,
}

impl EventEmitter<Event> for TextField {}

impl TextField {
    /// A Find host can seed this with Finder's current query and QUERY_BYTES.
    /// On Change, call set_query with the current input session's Finder
    /// target. On Submit and Escape, obtain the corresponding fresh Finder
    /// intent. Preserve the field entity when moving between inline and
    /// panel Find, and replace it when binding another document.
    pub(crate) fn new(model: Field, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_blur(&focus, window, Self::end_input).detach();
        cx.observe_window_activation(window, |field, window, cx| {
            if window.is_window_active() {
                field.refresh_registration(window, cx);
            } else {
                field.end_input(window, cx);
            }
        })
        .detach();
        cx.on_focus(&focus, window, Self::refresh_registration)
            .detach();
        Self {
            model,
            animation: Default::default(),
            previous: None,
            update: Update::Snap,
            focus,
            handler: None,
            viewport: None,
            offset: px(0.),
            dragging: false,
            composing: false,
            text_size: px(14.),
            clipboard: None,
            pause: Default::default(),
            retired: false,
            inline: false,
            armed: false,
        }
    }

    fn reset_presentation(&mut self) {
        self.animation.cancel();
        self.previous = None;
        self.update = Update::Snap;
    }

    pub(crate) fn set_number(&mut self, n: u32, w: &mut Window, cx: &mut Context<Self>) {
        let value = n.to_string();
        self.edit(w, cx, |model, target| {
            model.select(target, 0, model.value().len())?;
            model.replace(&model.target(), None, &value)
        });
        self.caret_end(w, cx);
    }

    pub(crate) fn inline(mut self, armed: bool) -> Self {
        self.inline = true;
        self.armed = armed;
        if armed {
            self.model
                .select(&self.model.target(), self.model.value().len(), 0)
                .expect("whole value");
        }
        self
    }

    pub(crate) fn projected_text(&self) -> std::borrow::Cow<'_, str> {
        match self.model.submittable() {
            Some(value) => value.into(),
            None => self.model.projection().text.into(),
        }
    }

    pub(crate) fn armed(&self) -> bool {
        self.armed
    }

    pub(crate) fn newline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |model, target| {
            model.replace(target, None, "\n")
        });
    }

    pub(crate) fn caret_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_presentation();
        // Opening an empty cell leaves the selection at 0..0.
        self.armed = false;
        self.edit(window, cx, |model, target| {
            let end = model.value().len();
            model.select(target, end, end).map(|_| false)
        });
    }

    pub(crate) fn with_text_size(mut self, size: Pixels) -> Self {
        self.text_size = size;
        self
    }

    pub(crate) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn submittable(&self) -> Option<&str> {
        submission_value(
            &self.model,
            self.retired || self.composing,
            self.clipboard.as_ref().map(|(command, ..)| *command),
        )
    }

    pub(crate) fn clipboard_pending(&self) -> bool {
        self.clipboard.is_some()
    }

    pub(crate) fn pause_until_released(&mut self, ticket: &std::rc::Rc<()>) {
        self.pause = std::rc::Rc::downgrade(ticket);
    }

    fn paused(&self) -> bool {
        self.pause.strong_count() != 0
    }

    /// The committed text.
    pub(crate) fn value(&self) -> &str {
        self.model.value()
    }

    /// Whether an input method may still own Enter, Escape and arrow keys.
    pub(crate) fn composing(&self) -> bool {
        self.composing || self.model.submittable().is_none()
    }

    /// Whether a placeholder can show without covering committed or marked text.
    pub(crate) fn blank(&self) -> bool {
        self.model.projection().text.is_empty()
    }

    fn accepts_edits(&self) -> bool {
        !self.paused() && !self.retired && !self.composing()
    }

    pub(crate) fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accepts_edits() {
            self.edit(window, cx, select_all_text);
        }
    }

    /// Empty the committed text. Hosts leave Escape to an active composition.
    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accepts_edits() {
            self.edit(window, cx, |model, target| {
                model.command(target, Command::SelectAll)?;
                model.replace(&model.target(), None, "")
            });
        }
    }

    pub(crate) fn retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retired = true;
        self.end_input(window, cx);
    }

    fn active(&self, window: &Window) -> bool {
        !self.paused() && self.focused(window)
    }

    fn focused(&self, window: &Window) -> bool {
        !self.retired && window.is_window_active() && self.focus.is_focused(window)
    }

    fn refresh_registration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active(window) {
            cx.notify();
            #[cfg(windows)]
            if self.handler.is_none() {
                let field = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    if field
                        .upgrade()
                        .is_some_and(|field| field.read(cx).active(window))
                    {
                        window.draw(cx).clear(cx);
                    }
                });
            }
        }
    }

    pub(crate) fn end_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_presentation();
        self.handler = None;
        self.dragging = false;
        self.composing = false;
        self.clipboard = None;
        self.model.cancel();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Field, &Target) -> Result<bool, Rejection>,
    ) {
        self.edit_for_paint(window, cx, self.composing, edit);
    }

    fn edit_for_paint(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        composing: bool,
        edit: impl FnOnce(&mut Field, &Target) -> Result<bool, Rejection>,
    ) {
        let before = self.model.projection();
        if apply_edit(&self.pause, &mut self.model, &mut self.clipboard, edit) == Ok(true) {
            cx.emit(Event::Change(self.model.value().to_owned()));
        }
        let after = self.model.projection();
        self.update.observe(&before, &after, composing);
        if self.armed
            && (before.text != after.text
                || before.selection != after.selection
                || after.marked.is_some())
        {
            self.armed = false;
        }
        if self.inline {
            window.refresh();
        }
        if before.text != after.text || before.marked != after.marked {
            window.notify_text_input_changed(&self.focus);
        } else if before.selection != after.selection {
            window.notify_text_selection_changed(&self.focus);
        }
        cx.notify();
    }

    fn layout(&self, window: &Window, bounds: Option<Bounds<Pixels>>) -> Option<Layout> {
        let (last_bounds, style) = self.viewport.as_ref()?;
        Some(Layout::new(
            &self.model.projection(),
            bounds.unwrap_or(*last_bounds),
            self.offset,
            self.inline,
            style,
            window,
        ))
    }

    fn point_selection(
        &mut self,
        position: Point<Pixels>,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout(window, None) else {
            return;
        };
        let byte = layout.hit(position);
        let start = if extend {
            self.model.projection().selection.anchor.byte
        } else {
            byte
        };
        self.edit(window, cx, |model, target| {
            model.select(target, start, byte).map(|()| false)
        });
        self.update.pointer();
    }

    /// Take focus from a press, without moving the caret.
    fn begin_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.retired {
            return;
        }
        window.focus(&self.focus, cx);
        self.refresh_registration(window, cx);
        window.request_virtual_keyboard();
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused() || self.retired {
            return;
        }
        self.begin_input(window, cx);
        if self.armed && event.click_count == 1 {
            return;
        }
        self.armed = false;
        if self.accepts_edits() {
            self.point_selection(event.position, event.modifiers.shift, window, cx);
            self.dragging = true;
        }
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && self.active(window) && event.dragging() && self.accepts_edits() {
            self.point_selection(event.position, true, window, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active(window) {
            return;
        }
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let m = stroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        let command = match key {
            "a" if primary && !m.alt => Some(Command::SelectAll),
            "left" if !m.alt && !m.control => Some(if m.platform {
                Command::Edge(Direction::Previous, m.shift)
            } else {
                Command::Move(Direction::Previous, m.shift)
            }),
            "right" if !m.alt && !m.control => Some(if m.platform {
                Command::Edge(Direction::Next, m.shift)
            } else {
                Command::Move(Direction::Next, m.shift)
            }),
            "home" if !m.alt => Some(Command::Edge(Direction::Previous, m.shift)),
            "end" if !m.alt => Some(Command::Edge(Direction::Next, m.shift)),
            "backspace" if !m.alt && !m.control && !m.platform => {
                Some(Command::Delete(Direction::Previous))
            }
            "delete" if !m.alt && !m.control && !m.platform => {
                Some(Command::Delete(Direction::Next))
            }
            _ => None,
        };
        let clipboard = if primary && !m.alt && !m.shift {
            match key {
                "c" => Some(ClipboardCommand::Copy),
                "x" => Some(ClipboardCommand::Cut),
                "v" => Some(ClipboardCommand::Paste),
                _ => None,
            }
        } else {
            None
        };
        let terminal = matches!(key, "enter" | "escape");
        if !terminal && command.is_none() && clipboard.is_none() {
            return;
        }
        if !self.accepts_edits() {
            // The native service can handle its keys. The card guards Escape
            // separately while this field has focus.
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if let Some(Command::SelectAll) = command {
            self.select_all(window, cx);
            self.update.navigate();
        } else if let Some(command) = command {
            self.edit(window, cx, |model, target| model.command(target, command));
            self.update.navigate();
        } else if !event.is_held {
            match key {
                "enter" => {
                    if let Some(value) = self.submittable() {
                        cx.emit(Event::Submit(value.to_owned()));
                    }
                }
                "escape" => cx.emit(Event::Escape),
                _ => {
                    if let Some(command) = clipboard {
                        self.exchange_clipboard(command, window, cx);
                    }
                }
            }
        }
    }

    fn exchange_clipboard(
        &mut self,
        command: ClipboardCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ClipboardCommand::{Copy, Cut, Paste};
        use std::sync::Arc;

        let Some(clipboard) = pell_platform::Clipboard::for_window(window) else {
            return;
        };
        if self.clipboard.is_some() {
            return;
        }
        let (write, limit) = match command {
            Paste => {
                let Some(limit) = self.model.paste_budget() else {
                    return;
                };
                (None, limit)
            }
            Copy | Cut => {
                let input = self.model.projection();
                let selected = input.selected();
                if selected.is_empty() {
                    return;
                }
                (
                    Some(input.text[selected.clone()].to_owned()),
                    selected.len(),
                )
            }
        };
        let target = self.model.target();
        let pending = Arc::new(());
        let ticket = Arc::downgrade(&pending);
        let queued = ticket.clone();
        let job = cx.background_spawn(async move {
            use pell_views::presentation::ClipboardReply;
            let result = match crate::editor::transfer(&queued, clipboard, write.as_deref(), limit)?
            {
                ClipboardReply::Written(s) | ClipboardReply::Read(s) => s,
                _ => return None,
            };
            match command {
                Paste => Some(result),
                Cut if write.as_deref() == Some(result.as_str()) => Some(String::new()),
                Copy | Cut => None,
            }
        });
        let task = cx.spawn_in(window, async move |field, cx| {
            let text = job.await;
            let _ = field.update_in(cx, |field, window, cx| {
                if ticket.upgrade().is_none() {
                    return;
                }
                field.clipboard = None;
                if let Some(text) = text.filter(|_| field.active(window)) {
                    field.edit(window, cx, |model, _| model.replace(&target, None, &text));
                }
            });
        });
        self.clipboard = Some((command, pending, task));
    }

    pub(crate) fn element(
        entity: &Entity<Self>,
        id: impl Into<ElementId>,
        label: &'static str,
        p: Palette,
        keyboard_focus: bool,
        cx: &gpui::App,
    ) -> Stateful<Div> {
        Self::mount(entity, id, label, p, keyboard_focus, true, cx)
    }

    pub(crate) fn hidden_input(
        entity: &Entity<Self>,
        id: impl Into<ElementId>,
        label: &'static str,
        p: Palette,
        cx: &gpui::App,
    ) -> Stateful<Div> {
        Self::mount(entity, id, label, p, false, false, cx)
    }

    fn mount(
        entity: &Entity<Self>,
        id: impl Into<ElementId>,
        label: &'static str,
        p: Palette,
        keyboard_focus: bool,
        visible: bool,
        cx: &gpui::App,
    ) -> Stateful<Div> {
        let field = entity.read(cx);
        let target = field.model.target();
        let focus = field.focus.clone();
        let projection = field.model.projection();
        let text_size = field.text_size;
        let painted = entity.clone();
        let entity = entity.clone();
        let radius = surfaces::recipe(p, SurfaceRole::Field).geometry.radius;
        let content = canvas(
            move |bounds, window, cx| {
                let mut style = window.text_style();
                style.font_size = text_size.into();
                let layout = Layout::new(
                    &projection,
                    bounds,
                    painted.read(cx).offset,
                    painted.read(cx).inline,
                    &style,
                    window,
                );
                (painted, projection, style, layout)
            },
            move |bounds, (entity, projection, style, mut layout), window, cx| {
                // Keep the native registration and caret intact across a session pause.
                let active = entity.read(cx).focused(window);
                if active {
                    let handler = entity.update(cx, |field, cx| {
                        field
                            .handler
                            .get_or_insert_with(|| cx.new(|_| native::Native(entity.downgrade())))
                            .clone()
                    });
                    window.handle_input(
                        &entity.read(cx).focus,
                        ElementInputHandler::new(bounds, handler),
                        cx,
                    );
                    let field = entity.read(cx);
                    if field.viewport.as_ref().map(|(bounds, _)| *bounds) != Some(bounds)
                        || field.offset != layout.offset
                    {
                        window.invalidate_character_coordinates();
                    }
                }
                let field = entity.read(cx);
                let current = field.model.is_current(&target);
                let presenting = current && active && visible && !field.armed;
                if visible && !field.armed && current {
                    entity.update(cx, |field, cx| {
                        layout.paint(&projection, presenting.then_some(&*field), p, window, cx);
                    });
                }
                if active {
                    let drag = entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase.capture() && drag.read(cx).dragging {
                            drag.update(cx, |field, cx| field.drag(event, window, cx));
                        }
                    });
                    let release = entity.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase.capture()
                            && event.button == MouseButton::Left
                            && release.read(cx).dragging
                        {
                            release.update(cx, |field, _| field.dragging = false);
                        }
                    });
                }
                entity.update(cx, |field, _| {
                    if !current {
                        return;
                    }
                    if presenting {
                        field.update = Update::Same;
                    } else {
                        field.reset_presentation();
                    }
                    field.viewport = Some((bounds, style));
                    field.offset = layout.offset;
                    if presenting {
                        field.previous = Some(layout);
                    }
                });
            },
        )
        .size_full();
        let press = entity.clone();
        let key = entity;
        let face = if field.inline {
            div()
                .id(id)
                .relative()
                .size_full()
                .text_color(gpui::rgb(p.ink))
        } else {
            field_face(div().id(id), p)
        };
        accessibility::actions(face, &key, field)
            .track_focus(&focus)
            .role(Role::TextInput)
            .aria_label(label)
            .aria_value(field.model.value().to_owned())
            .cursor(CursorStyle::IBeam)
            .child(content)
            .when(keyboard_focus, |face| {
                face.child(surfaces::focus_cue(
                    &focus,
                    radius,
                    p.theme.focus_ring().stroke,
                ))
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                press.update(cx, |field, cx| field.press(event, window, cx))
            })
            .on_key_down(move |event, window, cx| {
                key.update(cx, |field, cx| field.key(event, window, cx))
            })
    }

    /// The same face and text without focus, input or an accessible node.
    pub(crate) fn paint_only(entity: &Entity<Self>, p: Palette, cx: &gpui::App) -> Div {
        let field = entity.read(cx);
        field.animation.cancel();
        let projection = field.model.projection();
        let (offset, text_size) = (field.offset, field.text_size);
        field_face(div(), p).child(
            canvas(
                move |bounds, window, _| {
                    let mut style = window.text_style();
                    style.font_size = text_size.into();
                    let layout = Layout::new(&projection, bounds, offset, false, &style, window);
                    (projection, layout)
                },
                move |_, (projection, mut layout), window, cx| {
                    layout.paint(&projection, None, p, window, cx);
                },
            )
            .size_full(),
        )
    }
}

fn field_face<E: Styled>(element: E, p: Palette) -> E {
    surfaces::paint(element, surfaces::recipe(p, SurfaceRole::Field))
        .relative()
        .flex_none()
        .w_full()
        .h(px(pell_design::CONTROL_HEIGHT))
        .border_2()
        .border_color(transparent_black())
        .px(px(8.))
        .text_color(gpui::rgb(p.ink))
}

fn select_all_text(model: &mut Field, target: &Target) -> Result<bool, Rejection> {
    model.command(target, Command::SelectAll)
}

fn apply_edit(
    pause: &std::rc::Weak<()>,
    model: &mut Field,
    clipboard: &mut Option<PendingClipboard>,
    edit: impl FnOnce(&mut Field, &Target) -> Result<bool, Rejection>,
) -> Result<bool, Rejection> {
    if pause.strong_count() != 0 {
        return Err(Rejection::Stale);
    }
    *clipboard = None;
    let target = model.target();
    edit(model, &target)
}

fn submission_value(
    model: &Field,
    inactive: bool,
    clipboard: Option<ClipboardCommand>,
) -> Option<&str> {
    if inactive
        || matches!(
            clipboard,
            Some(ClipboardCommand::Paste | ClipboardCommand::Cut)
        )
    {
        return None;
    }
    model.submittable()
}

#[cfg(feature = "native-checks")]
pub(super) fn composing_cell_survives_close_until_unmark_before_x(name: &'static str) {
    crate::desktop::exercise_composing_close(
        name,
        pell_views::presentation::gallery_table::small_session(),
        |host, cx| {
            host.table_cell_input()
                .expect("cell")
                .read(cx)
                .handler
                .clone()
                .expect("registered cell")
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_pause_preserves_cell_input_and_releases_replaced_fields() {
        use std::rc::Rc;
        for text in ["x", "字", "pasted text"] {
            let mut field = Field::cell("old").expect("cell");
            field.select(&field.target(), 0, 3).expect("select");
            let target = field.target();
            let pause = Rc::new(());
            let first = Rc::downgrade(&pause);
            let replacement = Rc::downgrade(&pause);
            let input = |model: &mut Field, target: &Target| {
                if text == "字" {
                    model.mark(target, None, text, None).map(|_| false)
                } else {
                    model.replace(target, None, text)
                }
            };
            for ticket in [&first, &replacement] {
                assert_eq!(
                    apply_edit(ticket, &mut field, &mut None, input),
                    Err(Rejection::Stale)
                );
                assert!(field.is_current(&target));
                assert_eq!(field.submittable(), Some("old"));
                assert_eq!(field.projection().selected(), 0..3);
            }
            drop(pause);
            assert_eq!(first.strong_count(), 0);
            apply_edit(&replacement, &mut field, &mut None, input).expect("resumed");
            assert_eq!(field.projection().text, text);
        }
    }

    #[test]
    fn select_all_retires_clipboard_work_without_changing_text() {
        use std::sync::Arc;

        for (value, command) in [
            ("a字🙂", ClipboardCommand::Cut),
            ("", ClipboardCommand::Paste),
        ] {
            let mut model = Field::new(value, 24).expect("query");
            if !value.is_empty() {
                model
                    .select(&model.target(), 0, 1)
                    .expect("partial selection");
            }
            let stale = model.target();
            let pending = Arc::new(());
            let ticket = Arc::downgrade(&pending);
            let mut clipboard = Some((command, pending, gpui::Task::ready(())));
            assert_eq!(submission_value(&model, false, Some(command)), None);
            assert_eq!(
                apply_edit(
                    &Default::default(),
                    &mut model,
                    &mut clipboard,
                    select_all_text
                ),
                Ok(false)
            );
            assert!(ticket.upgrade().is_none());
            assert!(clipboard.is_none());
            assert_eq!(model.replace(&stale, None, "late"), Err(Rejection::Stale));
            assert_eq!(model.projection().selected(), 0..value.len());
            assert_eq!(model.submittable(), Some(value));
        }
    }

    #[test]
    fn select_all_preserves_preedit_and_rejects_stale_targets() {
        let mut model = Field::new("query", 24).expect("query");
        let stale = model.target();
        model.mark(&stale, None, "字", None).expect("preedit");
        let current = model.target();
        let before = model.projection();
        assert_eq!(select_all_text(&mut model, &stale), Err(Rejection::Stale));
        assert_eq!(select_all_text(&mut model, &current), Ok(false));
        assert!(model.is_current(&current));
        let after = model.projection();
        assert_eq!(after.text, before.text);
        assert_eq!(after.marked, before.marked);
        assert_eq!(after.selection, before.selection);
    }

    #[test]
    fn copy_press_during_composition_must_be_refused_before_blur() {
        let mut model = Field::new("copy.md", 24).expect("filename");
        model
            .mark(&model.target(), None, "字", None)
            .expect("preedit");
        // Even if blur makes the committed name available again, this press
        // must never reach the focus transfer or arm a button click.
        assert_eq!(submission_value(&model, false, None), None);
        model.cancel();
        assert_eq!(submission_value(&model, false, None), Some("copy.md"));
        assert_eq!(submission_value(&model, true, None), None);
    }

    #[test]
    fn immediate_enter_waits_for_text_changing_clipboard_work() {
        let mut model = Field::new("copy.md", 24).expect("filename");
        let target = model.target();
        assert_eq!(
            submission_value(&model, false, Some(ClipboardCommand::Paste)),
            None
        );
        assert_eq!(
            submission_value(&model, false, Some(ClipboardCommand::Cut)),
            None
        );
        assert_eq!(
            submission_value(&model, false, Some(ClipboardCommand::Copy)),
            Some("copy.md")
        );
        assert_eq!(model.replace(&target, Some(0..7), "new.md"), Ok(true));
        assert_eq!(submission_value(&model, false, None), Some("new.md"));
    }
}
