mod interaction;
mod note;

use super::viewport::mount;
pub(super) use super::viewport::{CLEAR, Insets};
use super::{Host, Icon, Palette, application, island};
use gpui::{
    Context, Div, FontWeight, Pixels, Size, Stateful, Window, div, prelude::*, px, rgb, size,
};
pub(super) use interaction::{AccessibleFocus, Press, document_button};
pub(super) use note::NoteFocus;
use pell_design::placement::{self, EDGE};
pub(super) use pell_design::placement::{GROUP, TOP};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET};
use pell_views::presentation::{Content, Presentation, SourceInput};

pub(super) const IDENTITY: f32 = 96.;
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

impl Host {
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
