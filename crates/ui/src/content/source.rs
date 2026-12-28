//! The editable surface keeps its own measured scroll offset so caret reveal,
//! native coordinates and painting all use the same placement.
use crate::{
    Host,
    editor::Readback,
    frame::AccessibleFocus,
    viewport::{self, Insets},
};
use gpui::{
    Context, CursorStyle, Div, EntityId, FocusHandle, MouseButton, Pixels, Point, Role,
    ScrollEvent, Stateful, Window, div, prelude::*, px,
};
use pell_views::presentation::files::labels;

#[derive(Clone, Copy)]
pub(crate) struct SourceFrame {
    pub insets: Insets,
    pub inert: bool,
    pub moved: bool,
    pub registered: Option<EntityId>,
    pub scale: f32,
}

impl SourceFrame {
    pub fn needs_coordinate_refresh(
        self,
        active: bool,
        handler: Option<EntityId>,
        changed: bool,
    ) -> bool {
        active && self.registered.is_some() && self.registered == handler && (self.moved || changed)
    }

    /// Compare the scroll used for placement, before clamping or caret reveal.
    /// A superseded canvas must leave even the newer native metrics alone.
    pub fn is_current(self, host: &Host, scroll: (Point<Pixels>, bool), window: &Window) -> bool {
        scroll == host.editor.scroll_position()
            && host.editor.insets == self.insets
            && self.registered == host.editor.handler_id()
            && frame_is_current(self.inert, host.modal_open(), host.dialog.is_some())
            && self.registered.is_some() == host.input_presenter(window).is_some()
    }

    pub fn mount(
        self,
        focus: &FocusHandle,
        label: &'static str,
        blank: bool,
        readback: Option<Readback>,
        surface: impl IntoElement,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        if self.inert {
            return div().id("inactive-editor").size_full().child(surface);
        }
        AccessibleFocus::Source
            .track(div().id("sample-editor"), focus, cx)
            .role(Role::MultilineTextInput)
            .aria_label(label)
            .when(blank, |editor| {
                editor.aria_placeholder(labels::START_WRITING)
            })
            .when_some(readback, |editor, readback| {
                editor
                    .aria_value(readback.value.clone())
                    .a11y_synthetic_children(move |builder| {
                        viewport::report_beside_dock(
                            builder.parent_node(),
                            self.insets.leading,
                            self.scale,
                        );
                        readback.report(builder, self.scale);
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
}

impl Host {
    fn scroll_source(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_blocked() {
            return;
        }
        let delta = scroll_delta(event, self.editor.scroll_line_height());
        if self.editor.scroll_by(delta) {
            if self.editor.active(window) {
                window.invalidate_character_coordinates();
            }
            self.drag_after_scroll(event.position, window, cx);
            cx.notify();
        }
        cx.stop_propagation();
    }
}

fn scroll_delta(event: &ScrollEvent, height: Pixels) -> Point<Pixels> {
    let delta = event.delta.pixel_delta(height);
    if event.modifiers.shift && delta.x == px(0.) {
        gpui::point(delta.y, px(0.))
    } else {
        delta
    }
}

/// Whether a painted frame may update the editor's bounds and reading place.
/// An inert frame still can while the menu or sheet above it is open. A frame
/// from before that changed cannot, nor can the backdrop of a decision.
pub(crate) fn frame_is_current(inert: bool, modal: bool, decision: bool) -> bool {
    inert == modal && !decision
}

#[test]
fn shift_redirects_vertical_scroll_but_preserves_trackpad_axes() {
    use gpui::{ScrollDelta, point};
    let mut event = ScrollEvent {
        delta: ScrollDelta::Lines(point(0., -1.5)),
        ..Default::default()
    };
    assert_eq!(scroll_delta(&event, px(24.)), point(px(0.), px(-36.)));
    event.modifiers.shift = true;
    assert_eq!(scroll_delta(&event, px(24.)), point(px(-36.), px(0.)));
    let diagonal = point(px(2.5), px(-7.));
    event.delta = ScrollDelta::Pixels(diagonal);
    assert_eq!(scroll_delta(&event, px(24.)), diagonal);
}
