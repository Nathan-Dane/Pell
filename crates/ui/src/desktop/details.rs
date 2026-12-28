//! Document details, opened from the document status or All actions.
//! The status row keeps its text and size. Its button lies beneath the text.
use super::{Host, Menu, Page, Screen, text};
use crate::{
    ButtonKind, ControlId, Palette, button, controls,
    files::{self, details_scroll_budget, fact_row, scroll_cue},
    frame::{self, Message},
    icon::{Icon, text_lead},
    modal, surfaces,
};
use gpui::{Context, Div, FontWeight, Role, ScrollHandle, Stateful, Window, div, prelude::*, px};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::{MENU_ROW_PADDING, SurfaceRole},
    placement::StatusCard,
};
use pell_views::presentation::{Content, FactGroup};

const STATUS_BUTTON: ControlId = ("document-details", 0);
/// Header controls and menu rows count up from zero.
const STATUS_TARGET: usize = usize::MAX;
const LINE_HEIGHT: f32 = 21.;
const PADDING: f32 = 4.;
const MESSAGE_GAP: f32 = 6.;
/// Space above each headed group. More would make common cards scroll.
const GROUP_GAP: f32 = 6.;
/// Fits the longest label, Reading time.
const LABEL_WIDTH: f32 = 84.;

/// File warnings lead, then the editor's own feedback. The persistent notice
/// is always last.
fn messages(
    file: impl Iterator<Item = Message>,
    status: Option<&'static str>,
    notice: Option<&'static str>,
) -> Vec<Message> {
    let info = |id, text: &'static str| Message {
        id,
        icon: Icon::Info,
        text: text.into(),
    };
    file.chain(status.map(|text| info("details-status", text)))
        .chain(notice.map(|text| info("details-notice", text)))
        .collect()
}

fn group(id: &'static str, label: &'static str) -> Stateful<Div> {
    div().id(id).role(Role::Group).aria_label(label).flex_none()
}

/// Draw the group's name above it. Messages explain themselves without one.
fn headed_group(id: &'static str, label: &'static str) -> Stateful<Div> {
    group(id, label).pt(px(GROUP_GAP)).child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(gpui::Text::new_inaccessible(label.into())),
    )
}

fn body(
    p: Palette,
    messages: Vec<Message>,
    facts: Vec<FactGroup>,
    scroll: &ScrollHandle,
    card_height: f32,
) -> Div {
    let inset = surfaces::recipe(p, SurfaceRole::Menu).geometry.inset;
    let height = details_scroll_budget(px(card_height), inset, px(CONTROL_HEIGHT));
    let status =
        group("status-facts", text::STATUS).children(messages.into_iter().map(|message| {
            div()
                .flex()
                .gap(px(MESSAGE_GAP))
                .child(text_lead(message.icon).h(px(LINE_HEIGHT)))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .child(gpui::text!(id = (message.id, 1usize), message.text)),
                )
        }));
    let facts = facts.into_iter().map(|facts| {
        headed_group(facts.id, facts.label).children(
            facts
                .facts
                .into_iter()
                .map(|fact| fact_row(p, fact, LABEL_WIDTH)),
        )
    });
    div().py(px(PADDING)).flex_none().child(
        div()
            .relative()
            .child(
                div()
                    .id("document-details-body")
                    .max_h(height)
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .px(px(MENU_ROW_PADDING))
                    .line_height(px(LINE_HEIGHT))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .child(status)
                    .children(facts),
            )
            .child(scroll_cue(p, scroll)),
    )
}

impl Host {
    pub(crate) fn showing_document_details(&self) -> bool {
        self.tabs
            .menu
            .as_ref()
            .is_some_and(|menu| menu.page == Page::Document)
    }

    /// The button beneath the document status. The status supplies its bounds
    /// and its name, which includes counts that did not fit.
    pub(crate) fn status_button(
        &mut self,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.files.is_none() || self.modal_open() || self.dialog.is_some() {
            return None;
        }
        let kind = ButtonKind::Quiet;
        let focus = self.button_focus(STATUS_BUTTON, cx).clone();
        let face = button(false, cx, p, STATUS_BUTTON, text::DOCUMENT_DETAILS, kind)
            .min_w(px(0.))
            .min_h(px(0.))
            .px_0();
        let face = controls::keyboard_cue(face, self.tab_navigation, p, kind, &focus);
        // A press belongs to the document it began on.
        let epoch = self.tabs.epoch;
        let host = cx.weak_entity();
        let face = face.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if host.desktop_current(epoch) {
                    // Return to the row, as after a key press.
                    host.open_document_details(true, window, cx);
                }
            });
        });
        Some(self.guarded_toggle(
            face,
            modal::Target::Desktop(epoch, STATUS_TARGET),
            &focus,
            cx,
            Self::open_document_details,
        ))
    }

    /// Closing returns to the row after a key press and to the text otherwise.
    fn open_document_details(
        &mut self,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal_press = None;
        self.end_input(window, cx);
        if keyboard {
            let row = self.button_focus(STATUS_BUTTON, cx).clone();
            self.focus_control(&row, window, cx);
        } else {
            self.focus_editor(window, cx);
        }
        self.show_desktop_menu(Page::Document, window, cx);
    }

    /// Place the card above the status and fill it from the current document.
    pub(super) fn document_details(
        &self,
        card: Stateful<Div>,
        menu: &Menu,
        rows: Vec<Stateful<Div>>,
        p: Palette,
        window: &Window,
    ) -> Stateful<Div> {
        let client = window.viewport_size();
        let header = px(frame::TOP + frame::GROUP + 6.).max(self.chrome(window).depth);
        let place = StatusCard::new(
            (client.width.into(), client.height.into()),
            self.document_pane(window).start,
            self.tabs.status,
            header.into(),
        );
        let card = card
            .right(px(place.right))
            .bottom(px(place.bottom))
            .w(px(place.width))
            .max_h(px(place.max_height))
            .aria_keyshortcuts("Escape PageUp PageDown Home End");
        let Some(Screen::Example(presenter)) = self.sessions.active() else {
            return card.children(rows);
        };
        let view = presenter.present();
        let status = match view.content {
            Content::Note { status, .. } | Content::Source { status, .. } => status,
            Content::Gallery { .. } => None,
        };
        let messages = messages(
            self.file_messages(self.background_file_feedback()),
            status,
            view.notice,
        );
        let facts = presenter.document_facts().unwrap_or_default();
        card.child(body(p, messages, facts, &menu.scroll, place.max_height))
            .child(modal::menu_rule(p))
            .children(rows)
    }

    /// Scroll the details. The link below them stays in place and keeps focus.
    pub(super) fn document_details_key(
        &self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) =
            self.tabs.menu.as_ref().filter(|menu| {
                menu.page == Page::Document && !event.keystroke.modifiers.modified()
            })
        else {
            return false;
        };
        let Some(y) = files::reading_offset(
            &event.keystroke.key,
            menu.scroll.offset().y,
            menu.scroll.bounds().size.height,
            menu.scroll.max_offset().y,
        ) else {
            return false;
        };
        menu.scroll.set_offset(gpui::point(px(0.), y));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Action, OpenId, Pending, actions, more_actions};
    use super::*;
    use pell_design::placement::{self, EDGE, GROUP, LowerInput, SelectionKind, StatusInput};
    use pell_views::{
        presentation::{Inspection, Presenter},
        tool::Tool,
    };

    fn offered(screen: &Screen, pending: Pending) -> bool {
        actions(screen, pending, OpenId::new())
            .iter()
            .any(|(_, tool, action)| {
                *tool == Tool::DocumentDetails && matches!(action, Action::Page(Page::Document))
            })
    }

    #[test]
    fn all_actions_keeps_a_route_to_document_details() {
        let note = Screen::Example(Presenter::untitled());
        // Background file work must not remove the explanation of its status.
        for pending in [Pending::Nothing, Pending::Opens, Pending::Save] {
            assert!(offered(&note, pending));
        }
        assert!(
            more_actions(&note, Pending::Nothing, true, true, OpenId::new())
                .iter()
                .all(|(tool, _)| *tool != Tool::DocumentDetails)
        );
        // A read-only file has its own status and no document counts.
        let reader = Inspection::new(|_| unreachable!("actions read nothing"));
        assert!(!offered(&Screen::Inspection(reader), Pending::Nothing));
    }

    #[test]
    fn warnings_and_refusals_come_before_the_persistent_notice() {
        let disk = || {
            std::iter::once(Message {
                id: "disk-warning",
                icon: Icon::FileChanged,
                text: text::DISK_CHANGED.into(),
            })
        };
        let shown = |list: Vec<Message>| -> Vec<String> {
            list.into_iter()
                .map(|message| message.text.to_string())
                .collect()
        };
        assert_eq!(
            shown(messages(disk(), Some("Refused"), Some("No recovery"))),
            [text::DISK_CHANGED, "Refused", "No recovery"]
        );
        assert_eq!(
            shown(messages(std::iter::empty(), None, Some("No recovery"))),
            ["No recovery"]
        );
    }

    #[test]
    fn the_smallest_window_leaves_room_to_read_above_a_selection() {
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        let inset = surfaces::recipe(p, SurfaceRole::Menu).geometry.inset;
        for (pane_left, width) in [(0., 430.), (257., 478.)] {
            let lower = placement::lower(LowerInput {
                client_width: width,
                left_inset: 0.,
                right_inset: 0.,
                tools_width: 74.,
                tools_height: GROUP,
                status: Some(StatusInput {
                    side: placement::StatusSide::Right,
                    document_width: 90.,
                    selection_width: Some(200.),
                    selection_kind: Some(SelectionKind::Text),
                }),
                sheet_open: false,
            });
            let shell = lower.status.map(|status| status.shell);
            let client = (pane_left + width, 390.);
            let place = StatusCard::new(client, pane_left, shell, 57.);
            assert_eq!(place.right, EDGE);
            let height = details_scroll_budget(px(place.max_height), inset, px(CONTROL_HEIGHT));
            assert!(height >= px(8. * LINE_HEIGHT), "{height:?}");
        }
    }
}
