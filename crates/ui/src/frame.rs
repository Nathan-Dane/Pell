use super::{ControlId, Host, Icon, Palette, Screen, application, heading, island};
use gpui::{
    Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, KeyboardButton,
    MouseButton, Pixels, Size, Stateful, Window, div, prelude::*, px, rgb, size,
};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET, NOTE_LINE_HEIGHT, NOTE_SIZE};
use pell_views::presentation::{Content, Intent, Line, Presentation, Presenter, SourceInput};

use super::viewport::mount;
pub(super) use super::viewport::{CLEAR, Insets};
use pell_design::placement::{self, EDGE};
pub(super) use pell_design::placement::{GROUP, TOP};

pub(super) const IDENTITY: f32 = 96.;
const TASK_FOCUS_GAP: f32 = 4.;
const MESSAGE_PAD: f32 = 10.;
const MESSAGE_LINE: f32 = 16.;
const MESSAGE_SIZE: f32 = 12.;
const MESSAGE_INSET: f32 = 8.;
const HISTORY_WIDTH: f32 = 2. * CONTROL_HEIGHT + super::BUTTON_GAP + 2. * ISLAND_INSET;

struct Frame {
    insets: Insets,
    history_left: Pixels,
    history_bottom: Pixels,
}

fn arrange(client: Size<Pixels>, has_view: bool, history: Pixels, message: Size<Pixels>) -> Frame {
    let layout = placement::document(
        client.width.into(),
        has_view,
        history.into(),
        message.width.into(),
        message.height.into(),
    );
    Frame {
        insets: layout.insets.into(),
        history_left: px(layout.history_left),
        history_bottom: px(layout.history_bottom),
    }
}

fn label_width(window: &Window, text: &'static str, run: &gpui::TextRun) -> Pixels {
    window
        .text_system()
        .shape_line(
            text.into(),
            px(MESSAGE_SIZE),
            std::slice::from_ref(run),
            None,
        )
        .width
        .ceil()
}

fn fits_inline(width: Pixels, message: Pixels) -> bool {
    placement::fits_inline(width.into(), HISTORY_WIDTH, message.into())
}

fn measure_message(
    window: &Window,
    labels: [&'static str; 2],
    status_weight: FontWeight,
) -> (Size<Pixels>, bool) {
    let style = window.text_style();
    let mut runs = labels.map(|text| style.to_run(text.len()));
    runs[0].font.weight = status_weight;
    let pad = px(2. * MESSAGE_PAD);
    let width = window.viewport_size().width;
    let available = px(placement::notice_wrap_width(width.into(), pad.into()));
    let inline = label_width(window, labels[0], &runs[0])
        + label_width(window, "·", &style.to_run("·".len()))
        + label_width(window, labels[1], &runs[1])
        + px(12.)
        + pad;
    if fits_inline(width, inline) {
        return (size(inline, px(MESSAGE_LINE + 2. * MESSAGE_INSET)), true);
    }
    let mut width = px(0.);
    let mut height = px(2. * MESSAGE_INSET);
    for (text, run) in labels.into_iter().zip(&runs) {
        let lines = window
            .text_system()
            .shape_text(
                text.into(),
                px(MESSAGE_SIZE),
                std::slice::from_ref(run),
                Some(available),
                None,
            )
            .expect("shape document disclosure");
        for line in lines {
            let measured = line.size(px(MESSAGE_LINE));
            width = width.max(measured.width.ceil().min(available));
            height += measured.height;
        }
    }
    (size(width + pad, height), false)
}

// GPUI delivers mouse and keyboard clicks to the latest listener after redraw.
// Keep the original intent until release, independently of the rendered button.
pub(super) struct Press {
    id: ControlId,
    intent: Intent,
    key: Option<KeyboardButton>,
}

impl Press {
    // Return true to suppress GPUI's default key-down handling. It would
    // refresh the focus generation on repeat, masking a focus round trip.
    fn key_down(
        pending: &mut Option<Self>,
        event: &KeyDownEvent,
        id: ControlId,
        intent: Intent,
        available: bool,
    ) -> bool {
        if event.keystroke.modifiers.modified() {
            return false;
        }
        let key = match event.keystroke.key.as_str() {
            "space" => KeyboardButton::Space,
            "enter" => KeyboardButton::Enter,
            _ => return false,
        };
        if super::repeated_activation(event) {
            return true;
        }
        *pending = available.then_some(Self {
            id,
            intent,
            key: Some(key),
        });
        !available
    }

    fn click(
        pending: &mut Option<Self>,
        presenter: &Presenter,
        id: ControlId,
        intent: Intent,
        event: &ClickEvent,
        focused: bool,
    ) -> Option<Intent> {
        let press = pending.take();
        let key = match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => None,
            ClickEvent::Mouse(_) => return None,
            ClickEvent::Keyboard(click) => Some(click.button),
            ClickEvent::Touch(_) => {
                return presenter.accepts_document_intent(intent).then_some(intent);
            }
        };
        press
            .filter(|press| press.key == key)?
            .release(presenter, id, focused)
    }

    fn release(self, presenter: &Presenter, id: ControlId, focused: bool) -> Option<Intent> {
        (focused && self.id == id && presenter.accepts_document_intent(self.intent))
            .then_some(self.intent)
    }
}

#[derive(Clone, Copy)]
pub(super) enum AccessibleFocus {
    Application,
    Source,
    Button(Intent),
}

impl AccessibleFocus {
    fn begin(
        self,
        presenter: &Presenter,
        already_focused: bool,
        press: &mut Option<Press>,
    ) -> bool {
        let available = match self {
            Self::Application => presenter.is_editable(),
            Self::Source => presenter.source_input().is_some(),
            Self::Button(intent) => presenter.accepts_document_intent(intent),
        };
        if already_focused || !available {
            return false;
        }
        // GPUI can coalesce a departure and return before blur observers run.
        *press = None;
        true
    }

    pub(super) fn track(
        self,
        element: Stateful<Div>,
        focus: &FocusHandle,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        let host = cx.weak_entity();
        let focus = focus.clone();
        element.track_focus(&focus).on_a11y_action(
            gpui::accesskit::Action::Focus,
            move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.dialog.is_none()
                        && host.panel.is_none()
                        && let Screen::Example(presenter) = &host.screen
                        && self.begin(presenter, focus.is_focused(window), &mut host.press)
                    {
                        // Even a return to Source can precede the previous blur.
                        host.end_input(window, cx);
                        // A matching action listener replaces GPUI's default Focus.
                        host.focus_control(&focus, window, cx);
                    }
                });
            },
        )
    }
}

#[derive(PartialEq)]
pub(super) struct NoteFocus {
    id: ControlId,
    size: Size<Pixels>,
    insets: Insets,
}

fn reveal_task(task: Bounds<Pixels>, client: Bounds<Pixels>, insets: Insets) -> Pixels {
    let top = client.top() + insets.above;
    let last_top = client.bottom() - insets.below - task.size.height;
    task.top().clamp(top, last_top.max(top)) - task.top()
}

// Keep a surviving invoker. Otherwise choose a visible enabled neighbor.
// None denotes the Source editor.
fn focus_target(view: &Presentation, invoker: Option<ControlId>) -> Option<ControlId> {
    let redo = match &view.content {
        Content::Note { lines, redo, .. } => {
            if lines.iter().any(|line| {
                matches!(line, Line::Task(item) if Some(item.id) == invoker && item.activation.is_some())
            }) {
                return invoker;
            }
            redo
        }
        Content::Source { redo, .. } => redo,
        Content::Gallery { .. } => return None,
    };
    for (item, counterpart) in [(&view.undo, redo), (redo, &view.undo)] {
        if Some(item.id) == invoker {
            if item.activation.is_some() {
                return invoker;
            }
            if counterpart.activation.is_some() {
                return Some(counterpart.id);
            }
        }
    }
    if matches!(view.content, Content::Note { .. }) {
        return view
            .view_destination()
            .filter(|item| item.activation.is_some())
            .map(|item| item.id);
    }
    None
}

pub(super) fn document_button(
    element: Stateful<Div>,
    id: ControlId,
    intent: Intent,
    cx: &Context<Host>,
) -> Stateful<Div> {
    element
        .capture_any_mouse_down(cx.listener(
            move |host, event: &gpui::MouseDownEvent, window, cx| {
                host.begin_press(id, intent, event.button, window, cx);
            },
        ))
        .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, _| {
            let available = window.is_window_active()
                && host.dialog.is_none()
                && host.panel.is_none()
                && host
                    .buttons
                    .get(&id)
                    .is_some_and(|focus| focus.is_focused(window))
                && matches!(&host.screen, Screen::Example(p) if p.accepts_document_intent(intent));
            if Press::key_down(&mut host.press, event, id, intent, available) {
                window.prevent_default();
            }
        }))
        .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
            let Screen::Example(presenter) = &host.screen else {
                return;
            };
            let focused = (!event.is_keyboard() || window.is_window_active())
                && host
                    .buttons
                    .get(&id)
                    .is_some_and(|focus| focus.is_focused(window));
            if let Some(original) =
                Press::click(&mut host.press, presenter, id, intent, event, focused)
            {
                host.activate(id, original, window, cx);
            }
        }))
}

impl Host {
    pub(super) fn focus_document(
        &mut self,
        view: &Presentation,
        invoker: Option<ControlId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = focus_target(view, invoker) {
            window.focus(self.button_focus(id, cx), cx);
        } else {
            self.focus_editor(window, cx);
        }
    }

    fn begin_press(
        &mut self,
        id: ControlId,
        intent: Intent,
        button: MouseButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press = None;
        if self.dialog.is_none()
            && self.panel.is_none()
            && let Screen::Example(presenter) = &self.screen
            && presenter.accepts_document_intent(intent)
        {
            // Overlay presses are inside the full-client editor. Retire its
            // handler before GPUI transfers focus in the bubble phase.
            self.end_input(window, cx);
            if button == MouseButton::Left {
                self.press = Some(Press {
                    id,
                    intent,
                    key: None,
                });
            }
        } else {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn document_frame(
        &mut self,
        p: Palette,
        view: Presentation,
        input: Option<SourceInput>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let destination = view.view_destination();
        self.islands = super::chrome::Islands {
            new_note: view.new_note.is_some(),
            identity: view.identity.is_some(),
            view: destination.is_some(),
        };
        let notice = view.notice.expect("editable document disclosure");
        let (lines, redo, status) = match view.content {
            Content::Note {
                lines,
                redo,
                status,
            } => (Some(lines), redo, status),
            Content::Source { redo, status, .. } => (None, redo, status),
            Content::Gallery { .. } => unreachable!("catalog has its own surface"),
        };
        let history = [view.undo, redo];
        let current = if lines.is_some() {
            Icon::Note
        } else {
            Icon::Source
        };
        let (status_color, status_weight) = if view.status_is_refusal {
            (p.ink, FontWeight::MEDIUM)
        } else {
            (p.quiet, FontWeight::NORMAL)
        };
        let (message, inline) = measure_message(window, [status, notice], status_weight);
        let chrome = self.chrome(window);
        let mut frame = arrange(
            window.viewport_size(),
            view.new_note.is_some() || destination.is_some(),
            px(HISTORY_WIDTH),
            message,
        );
        frame.insets.clear_top(chrome.depth);
        let body = if let Some(lines) = lines {
            self.note(p, lines, frame.insets, window, cx)
        } else {
            self.note_focus = None;
            self.editor.render(
                input.expect("active source"),
                frame.insets,
                self.panel.is_some(),
                window,
                cx,
            )
        };
        let root = AccessibleFocus::Application
            .track(application("document", p), &self.focus, cx)
            .capture_key_down(cx.listener(|host, event: &gpui::KeyDownEvent, _, _| {
                if event.keystroke.key == "tab" {
                    host.press = None;
                }
            }));
        let menu = view
            .new_note
            .as_ref()
            .and_then(|item| item.activation)
            .filter(|_| self.files.is_some() && self.panel.is_none());
        let file_id = ("file-state", 0);
        mount(root, body)
            .when_some(view.new_note, |root, new| {
                root.child(self.new_button(p, new, window, cx))
            })
            .when_some(
                view.identity.filter(|_| chrome.show_identity),
                |root, file| {
                    root.child(
                        super::button(
                            self.tab_navigation,
                            cx,
                            p,
                            ("file-state", self.file_lifecycle.generation()),
                            pell_views::presentation::files::labels::TITLE,
                            if menu.is_some() {
                                super::ButtonKind::Normal
                            } else {
                                super::ButtonKind::Disabled
                            },
                        )
                        .absolute()
                        .top(px(TOP))
                        .right(chrome.trailing)
                        .text_color(rgb(p.ink))
                        .aria_description(file.title)
                        .when_some(menu, |button, intent| {
                            let focus = self.button_focus(file_id, cx);
                            let button = AccessibleFocus::Button(intent).track(button, focus, cx);
                            document_button(button, file_id, intent, cx)
                        })
                        .h(px(GROUP))
                        .w(px(IDENTITY))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .bg(rgb(p.card))
                        .rounded(px(pell_design::ISLAND_RADIUS))
                        .text_size(px(pell_design::LABEL_SIZE))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .when(file.modified, |dot| dot.bg(rgb(p.accent))),
                        )
                        .child(div().min_w_0().truncate().child(file.name)),
                    )
                },
            )
            .when_some(destination, |root, item| {
                root.child(
                    island(p)
                        .absolute()
                        .top(px(TOP))
                        .right(chrome.trailing)
                        .child(
                            self.tracked_button(p, item, Some(current), cx)
                                .min_w(chrome.button)
                                .w(chrome.button),
                        ),
                )
            })
            .child(
                island(p)
                    .absolute()
                    .left(frame.history_left)
                    .bottom(frame.history_bottom)
                    .flex_nowrap()
                    .children(
                        history
                            .into_iter()
                            .zip([Icon::Undo, Icon::Redo])
                            .map(|(item, icon)| self.tracked_button(p, item, Some(icon), cx)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(EDGE))
                    .bottom(px(EDGE))
                    .bg(rgb(p.card))
                    .rounded(px(pell_design::ISLAND_RADIUS))
                    .w(message.width)
                    .flex()
                    .py(px(MESSAGE_INSET))
                    .px(px(MESSAGE_PAD))
                    .when(inline, |el| el.items_center().gap(px(6.)))
                    .when(!inline, |el| el.flex_col().items_end())
                    .text_size(px(MESSAGE_SIZE))
                    .line_height(px(MESSAGE_LINE))
                    .child(
                        div()
                            .id("editor-feedback")
                            .when(view.status_is_refusal && self.panel.is_none(), |el| {
                                el.role(gpui::Role::Status)
                                    .a11y_synthetic_children(|builder| {
                                        builder
                                            .parent_node()
                                            .set_live(gpui::accesskit::Live::Polite);
                                    })
                            })
                            .text_color(rgb(status_color))
                            .font_weight(status_weight)
                            .child(gpui::text!(id = "status", status)),
                    )
                    .when(inline, |el| {
                        el.child(div().text_color(rgb(p.quiet)).child("·"))
                    })
                    .child(gpui::text!(id = "notice", notice)),
            )
    }

    fn note(
        &mut self,
        p: Palette,
        lines: Vec<Line>,
        insets: Insets,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut page = div()
            .flex()
            .flex_col()
            .text_size(px(NOTE_SIZE))
            .line_height(px(NOTE_LINE_HEIGHT))
            .px(insets.side)
            .pt(insets.start)
            .pb(insets.end);
        let mut focused = None;
        for (index, line) in lines.into_iter().enumerate() {
            page = match line {
                Line::Heading(title) => page.child(
                    heading(title)
                        .mb_3()
                        .line_height(px(40.))
                        .text_size(px(32.))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
                Line::Task(item) => {
                    if item.activation.is_some()
                        && self.button_focus(item.id, cx).is_focused(window)
                    {
                        focused = Some((
                            index,
                            NoteFocus {
                                id: item.id,
                                size: window.viewport_size(),
                                insets,
                            },
                        ));
                    }
                    page.child(
                        self.tracked_button(p, item, None, cx)
                            // Keep the checkbox flush with prose in every focus state.
                            .pl(px(TASK_FOCUS_GAP))
                            .ml(px(-2. - TASK_FOCUS_GAP))
                            .flex_none(),
                    )
                }
                Line::Paragraph(i, text) => {
                    page.child(div().mb_3().child(gpui::text!(id = ("paragraph", i), text)))
                }
            };
        }
        // Reveal only on focus or geometry changes, leaving wheel reading alone.
        let previous = self.note_focus.take();
        if let Some((index, focus)) = focused {
            if previous.as_ref() != Some(&focus) {
                let scroll = self.note_scroll.clone();
                page = page.on_children_prepainted(move |children, window, _| {
                    let delta = reveal_task(children[index], scroll.bounds(), insets);
                    if delta != px(0.) {
                        let mut offset = scroll.offset();
                        offset.y += delta;
                        scroll.set_offset(offset);
                        window.request_animation_frame();
                    }
                });
            }
            self.note_focus = Some(focus);
        }
        div()
            .id("note-viewport")
            .track_scroll(&self.note_scroll)
            .size_full()
            .overflow_y_scroll()
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activation(key: &'static str) -> (KeyDownEvent, ClickEvent) {
        let down = KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).expect("key"),
            is_held: false,
            prefer_character_input: false,
        };
        let click = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
            button: match key {
                "space" => KeyboardButton::Space,
                "enter" => KeyboardButton::Enter,
                _ => unreachable!(),
            },
            ..Default::default()
        });
        (down, click)
    }

    #[test]
    fn repeat_cannot_arm_discard_after_leaving_cancel() {
        for key in ["space", "enter"] {
            let (mut event, _) = activation(key);
            assert!(!crate::repeated_activation(&event));
            // Focus has moved from Cancel to Discard before the repeat.
            event.is_held = true;
            assert!(crate::repeated_activation(&event));
            event.is_held = false;
            assert!(!crate::repeated_activation(&event));
        }
    }

    #[test]
    fn held_keys_cannot_retarget_a_redrawn_undo() {
        for key in ["space", "enter"] {
            let mut p = Presenter::source_fixture();
            let input = p.source_input().expect("source");
            p.replace_source(&input, "a").expect("edit");
            let undo = p.present().undo;
            let (mut down, click) = activation(key);
            let mut press = None;
            let original = undo.activation.expect("undo");
            assert!(!Press::key_down(&mut press, &down, undo.id, original, true));

            let input = p.source_input().expect("source");
            p.replace_source(&input, "🌱").expect("second edit");
            let current = p.present().undo.activation.expect("new undo");
            down.is_held = true;
            assert!(Press::key_down(&mut press, &down, undo.id, current, true));
            assert!(Press::click(&mut press, &p, undo.id, current, &click, true).is_none());

            down.is_held = false;
            assert!(!Press::key_down(&mut press, &down, undo.id, current, true));
            let fresh =
                Press::click(&mut press, &p, undo.id, current, &click, true).expect("fresh undo");
            assert!(Press::click(&mut press, &p, undo.id, current, &click, true).is_none());
            p.activate(fresh);
            assert_eq!(p.source_input().expect("source").text, input.text);
        }
    }

    #[test]
    fn keyboard_release_requires_uninterrupted_focus_and_matching_input() {
        let p = Presenter::untitled();
        let new = p.present().new_note.expect("new");
        let intent = new.activation.expect("enabled");
        let id = ("file-state", 0);
        let (mut down, space) = activation("space");
        let (_, enter) = activation("enter");
        let mut press = None;
        let button = AccessibleFocus::Button(intent);
        Press::key_down(&mut press, &down, id, intent, true);
        assert!(!button.begin(&p, true, &mut press));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_some());

        Press::key_down(&mut press, &down, id, intent, true);
        assert!(AccessibleFocus::Source.begin(&p, false, &mut press));
        assert!(button.begin(&p, false, &mut press));
        down.is_held = true;
        assert!(Press::key_down(&mut press, &down, id, intent, true));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_none());

        down.is_held = false;
        for (target, event) in [
            (new.id, &space),
            (id, &enter),
            (id, &ClickEvent::Mouse(Default::default())),
        ] {
            Press::key_down(&mut press, &down, id, intent, true);
            assert!(Press::click(&mut press, &p, target, intent, event, true).is_none());
        }
        assert!(Press::key_down(&mut press, &down, id, intent, false));
        assert!(Press::click(&mut press, &p, id, intent, &space, true).is_none());
        // AccessKit Click dispatches a left mouse down/up through GPUI.
        press = Some(Press {
            id,
            intent,
            key: None,
        });
        let mouse = ClickEvent::Mouse(Default::default());
        assert!(Press::click(&mut press, &p, id, intent, &mouse, true).is_some());
        let tap = ClickEvent::Touch(Default::default());
        assert!(Press::click(&mut press, &p, id, intent, &tap, false).is_some());
    }

    #[test]
    fn file_release_must_belong_to_the_original_focused_control() {
        let p = Presenter::untitled();
        let intent = p
            .present()
            .new_note
            .expect("new")
            .activation
            .expect("available");
        let id = ("file-state", 0);
        let down = || Press {
            id,
            intent,
            key: None,
        };
        assert!(down().release(&p, ("new-note", 0), true).is_none());
        assert!(down().release(&p, id, false).is_none());
        assert!(down().release(&p, id, true).is_some());
        assert!(down().release(&Presenter::untitled(), id, true).is_none());
    }

    #[test]
    fn accessible_root_round_trip_retires_composition_before_repaint() {
        let mut presenter = Presenter::source_fixture();
        let input = presenter.source_input().expect("source");
        presenter
            .mark_source(&input, None, "文", None)
            .expect("preedit");
        let marked = presenter.source_input().expect("marked input");
        let mut press = None;
        assert!(!AccessibleFocus::Source.begin(&presenter, true, &mut press));
        assert!(presenter.source_input().expect("source").marked.is_some());

        // The root takes focus and Source returns without an intervening blur.
        assert!(AccessibleFocus::Application.begin(&presenter, false, &mut press));
        presenter
            .cancel_source(&marked)
            .expect("retire original input");
        assert!(AccessibleFocus::Source.begin(&presenter, false, &mut press));
        let fresh = presenter.source_input().expect("refocused source");
        assert!(fresh.marked.is_none());
        assert_eq!(
            presenter.replace_source(&marked, "late"),
            Err(pell_views::presentation::Rejection::Stale)
        );
        presenter.replace_source(&fresh, "!").expect("fresh input");
    }

    #[test]
    fn accessible_focus_away_and_back_interrupts_only_the_held_press() {
        let mut presenter = Presenter::source_fixture();
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "!").expect("edit");
        let undo = presenter.present().undo;
        let intent = undo.activation.expect("undo");
        let button = AccessibleFocus::Button(intent);
        let down = || {
            Some(Press {
                id: undo.id,
                key: None,
                intent,
            })
        };
        let mut press = down();
        assert!(!button.begin(&presenter, true, &mut press));
        assert!(press.is_some());
        // No key, document change, or paint between the two Focus requests.
        assert!(AccessibleFocus::Source.begin(&presenter, false, &mut press));
        assert!(press.is_none());
        assert!(button.begin(&presenter, false, &mut press));
        let release = |press: Press| press.release(&presenter, undo.id, true);
        assert!(press.take().and_then(release).is_none());
        let fresh = down().and_then(release).expect("fresh click");
        presenter.activate(fresh);
        assert!(presenter.present().undo.activation.is_none());
        assert!(!button.begin(&presenter, false, &mut press));
    }

    #[test]
    fn stale_overlay_presses_do_not_retarget_the_latest_undo() {
        let mut presenter = Presenter::source_fixture();
        let note = presenter.present().view_destination().expect("note");
        let view_press = Press {
            id: note.id,
            key: None,
            intent: note.activation.expect("note"),
        };
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "!").expect("edit");
        let undo = presenter.present().undo;
        let press = Press {
            id: undo.id,
            key: None,
            intent: undo.activation.expect("undo"),
        };
        let input = presenter.source_input().expect("source");
        presenter.replace_source(&input, "?").expect("second edit");
        let current = presenter.present().undo;
        assert!(current.activation.is_some());
        assert!(press.release(&presenter, current.id, true).is_none());
        assert!(view_press.release(&presenter, note.id, true).is_none());
        let intent = current.activation.expect("current undo");
        let held = || Press {
            id: current.id,
            key: None,
            intent,
        };
        assert!(held().release(&presenter, current.id, false).is_none());
        let input = presenter.source_input().expect("source");
        let (down, click) = activation("enter");
        let mut keyboard = None;
        Press::key_down(&mut keyboard, &down, current.id, intent, true);
        presenter
            .mark_source(&input, None, "文", None)
            .expect("preedit");
        assert!(
            Press::click(&mut keyboard, &presenter, current.id, intent, &click, true).is_none()
        );
        let mut press = Some(held());
        let focus = AccessibleFocus::Button(intent);
        assert!(!focus.begin(&presenter, false, &mut press));
        assert!(
            press
                .expect("held")
                .release(&presenter, current.id, true)
                .is_none()
        );
        assert!(presenter.source_input().expect("source").marked.is_some());
    }

    #[test]
    fn focus_follows_the_view_and_exhausted_history() {
        let mut p = Presenter::source_fixture();
        let note = p.present().view_destination().expect("note");
        p.activate(note.activation.expect("note"));
        let view = p.present();
        let source = view.view_destination().expect("source");
        assert_eq!(focus_target(&view, Some(note.id)), Some(source.id));
        let Content::Note { lines, .. } = view.content else {
            unreachable!()
        };
        let task = lines
            .into_iter()
            .find_map(|line| match line {
                Line::Task(item) => Some(item),
                _ => None,
            })
            .expect("task");
        p.activate(task.activation.expect("toggle"));
        assert_eq!(focus_target(&p.present(), Some(task.id)), Some(task.id));
        let undo = p.present().undo;
        p.activate(undo.activation.expect("undo"));
        let view = p.present();
        let Content::Note { redo, .. } = &view.content else {
            unreachable!()
        };
        assert_eq!(focus_target(&view, Some(undo.id)), Some(redo.id));
        p.activate(redo.activation.expect("redo"));
        assert_eq!(focus_target(&p.present(), Some(redo.id)), Some(undo.id));
        p.activate(
            p.present()
                .view_destination()
                .expect("source")
                .activation
                .expect("switch"),
        );
        assert_eq!(focus_target(&p.present(), Some(source.id)), None);
    }

    #[test]
    fn note_task_reveal_clears_both_islands() {
        let client = Bounds::new(gpui::point(px(0.), px(0.)), size(px(430.), px(390.)));
        let insets = arrange(client.size, true, px(130.), size(px(220.), px(44.))).insets;
        let delta = |y| {
            reveal_task(
                Bounds::new(gpui::point(px(16.), px(y)), size(px(180.), px(32.))),
                client,
                insets,
            )
        };
        assert_eq!(delta(20.), px(47.));
        assert_eq!(delta(200.), px(0.));
        assert_eq!(delta(320.), px(-36.));
    }

    #[test]
    fn caption_exclusions_leave_the_full_client_measure_intact() {
        use crate::chrome::Chrome;
        use pell_platform::Caption;

        for width in [430.5, 740.25, 5120.] {
            let client = size(px(width), px(390.));
            let layout = || arrange(client, false, px(HISTORY_WIDTH), size(px(148.), px(48.)));
            let base = layout();
            for caption in [
                Caption::TrafficLights,
                Caption::Overlay {
                    right: px(138.5),
                    height: px(80.25),
                },
            ] {
                let chrome = Chrome::layout(caption, client.width);
                let mut frame = layout();
                frame.insets.clear_top(chrome.depth);
                assert_eq!(frame.insets.side, base.insets.side);
                assert_eq!(frame.history_left, base.history_left);
                assert_eq!(frame.insets.above, chrome.depth + px(CLEAR));
                assert_eq!(
                    frame.insets.start,
                    base.insets.start.max(frame.insets.above)
                );
            }
        }
    }

    #[test]
    fn notice_breaks_before_moving_centered_icon_history() {
        assert_eq!(HISTORY_WIDTH, 74.);
        assert!(fits_inline(px(740.), px(250.)));
        assert!(!fits_inline(px(430.), px(250.)));
        let compact = arrange(
            size(px(430.), px(390.)),
            true,
            px(HISTORY_WIDTH),
            size(px(148.), px(48.)),
        );
        assert_eq!(compact.history_left, px(178.));
        assert_eq!(compact.insets.below, px(78.));
    }

    #[test]
    fn history_shifts_before_stacking_and_keeps_the_last_line_clear() {
        let frame = |width, message| {
            arrange(
                size(px(width), px(510.)),
                true,
                px(130.),
                size(px(message), px(44.)),
            )
        };
        let wide = frame(1440., 200.);
        assert_eq!(wide.history_left, px(655.));
        assert_eq!(wide.insets.side, px(422.));
        assert_eq!(wide.insets.start, px(116.));
        assert_eq!(wide.insets.end, px(132.));
        assert_eq!(frame(740., 200.).insets.side, px(72.));
        let shifted = frame(430., 200.);
        assert_eq!(shifted.history_left, px(76.));
        assert_eq!(shifted.history_bottom, px(14.));
        assert_eq!(shifted.insets.start, px(89.));
        let stacked = frame(430., 310.);
        assert_eq!(stacked.history_left, px(150.));
        assert_eq!(stacked.history_bottom, px(68.));
        assert!(stacked.insets.end >= stacked.history_bottom + px(GROUP + CLEAR));
    }

    #[test]
    fn compact_clearance_tracks_only_present_groups() {
        let compact = |has_view| {
            arrange(
                size(px(430.), px(390.)),
                has_view,
                px(130.),
                size(px(220.), px(44.)),
            )
            .insets
        };
        assert_eq!(compact(true).start, px(89.));
        assert_eq!(compact(false).start, px(89.));
        assert!((compact(true).side - px(34.4)).abs() < px(0.01));
        assert_eq!(compact(true).side, compact(false).side);
        assert_eq!(compact(true).end, px(132.));
    }
}
