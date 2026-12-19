mod interaction;
mod note;
mod status;

use super::viewport::mount;
pub(super) use super::viewport::{CLEAR, Insets};
use super::{Host, Icon, Palette, Screen, application, island, surfaces};
use gpui::{Bounds, Context, Div, Pixels, Stateful, Window, div, point, prelude::*, px, rgb, size};
pub(super) use interaction::{AccessibleFocus, Press, document_button};
pub(super) use note::NoteFocus;
use pell_design::appearance::SurfaceRole;
use pell_design::placement;
pub(super) use pell_design::placement::{GROUP, TOP};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET};
use pell_views::operations::{FileMenu, FileTarget};
use pell_views::presentation::{Content, Presentation, SourceInput};

pub(super) const IDENTITY: f32 = 96.;
const HISTORY_WIDTH: f32 = 2. * CONTROL_HEIGHT + super::BUTTON_GAP + 2. * ISLAND_INSET;

fn document_insets(width: f32, has_view: bool, lower: placement::LowerLayout) -> Insets {
    let mut insets = placement::document(width, has_view, HISTORY_WIDTH, 0., 0.).insets;
    lower.apply_clearance(&mut insets);
    insets.into()
}

fn caption_mask(
    caption: pell_platform::Caption,
    chrome: super::chrome::Chrome,
    width: Pixels,
) -> Option<Bounds<Pixels>> {
    use pell_platform::Caption;
    match caption {
        Caption::System => None,
        Caption::TrafficLights => Some(Bounds::new(
            point(px(0.), px(0.)),
            size(chrome.leading, chrome.depth),
        )),
        Caption::Overlay { right, height } => Some(Bounds::new(
            point(width - right, px(0.)),
            size(right, height),
        )),
    }
}

pub(super) fn passive_clearance(
    caption: Option<Bounds<Pixels>>,
    viewport: Bounds<Pixels>,
    side: Pixels,
    content_top: Pixels,
) -> Pixels {
    let Some(caption) = caption else {
        return px(0.);
    };
    if viewport.left() + side >= caption.right() || viewport.right() - side <= caption.left() {
        return px(0.);
    }
    let visible_top = content_top.max(viewport.top());
    (caption.bottom() + px(4.) - visible_top).max(px(0.))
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
        let chrome = self.chrome(window);
        self.islands = super::chrome::Islands {
            new_note: view.new_note.is_some(),
            identity: view.identity.is_some() && chrome.show_identity,
            view: destination.is_some(),
            workspace: None,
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
        let Screen::Example(presenter) = &self.screen else {
            unreachable!("inspection has its own surface");
        };
        let metrics = presenter
            .status_metrics()
            .expect("editable document metrics");
        let sheet_open = self.panel.is_some();
        let (lower, status_island) = status::layout(
            window,
            p,
            [status, notice],
            view.status_is_refusal,
            metrics,
            lines.is_none(),
            sheet_open,
        );
        let mut insets = document_insets(
            window.viewport_size().width.into(),
            view.new_note.is_some() || destination.is_some(),
            lower,
        );
        insets.clear_top(chrome.depth);
        if let Some(dialog) = &self.dialog {
            let client = window.viewport_size();
            let caption = caption_mask(self.caption, chrome, client.width);
            let body = if let Some(lines) = lines {
                self.note_paint_only(
                    p,
                    lines,
                    insets,
                    caption,
                    Bounds::new(point(px(0.), px(0.)), client),
                    dialog.note_backdrop_offset.clone(),
                )
                .into_any_element()
            } else {
                self.editor
                    .paint_only(input.expect("current source"), insets, caption)
                    .into_any_element()
            };
            // Share the live frame's placement and clipping without mounting
            // focus handles, status nodes or commands beneath the decision.
            let root = surfaces::paint(
                div().id("document-backdrop"),
                surfaces::recipe(p, SurfaceRole::Window),
            )
            .size_full()
            .text_color(rgb(p.ink))
            .text_size(px(pell_design::BODY_SIZE));
            return mount(root, body);
        }
        let body = if let Some(lines) = lines {
            self.note(p, lines, insets, window, cx)
        } else {
            self.note_focus = None;
            self.editor.render(
                input.expect("active source"),
                insets,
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
            .filter(|&intent| {
                self.files.is_some()
                    && self.panel.is_none()
                    && FileMenu::File
                        .commands(
                            FileTarget::displayed(intent),
                            self.screen.file_source(),
                            self.file_scope(),
                        )
                        .next()
                        .is_some()
            });
        let file_id = super::files::FILE_BUTTON;
        mount(root, body)
            .when_some(view.new_note, |root, new| {
                root.child(self.new_button(p, new, window, cx))
            })
            .when_some(
                view.identity.filter(|_| chrome.show_identity),
                |root, file| {
                    let island_face = surfaces::recipe(p, SurfaceRole::Island);
                    let button = super::button(
                        false,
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
                    .aria_description(file.title)
                    .when_some(menu, |button, intent| {
                        let tab_navigation = self.tab_navigation;
                        let focus = self.button_focus(file_id, cx);
                        let button = button.when(tab_navigation, |button| {
                            button.child(surfaces::focus_cue(
                                focus,
                                island_face.geometry.radius,
                                p.theme.focus_ring().stroke,
                            ))
                        });
                        let button = AccessibleFocus::Button(intent).track(button, focus, cx);
                        document_button(button, file_id, intent, cx)
                    })
                    .h(px(GROUP))
                    .w(px(IDENTITY))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .when(file.modified, |dot| dot.bg(rgb(p.accent))),
                    )
                    .child(div().min_w_0().truncate().child(file.name));
                    root.child(surfaces::paint(button, island_face))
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
            .when_some(lower.tools, |root, bounds| {
                root.child(
                    island(p)
                        .absolute()
                        .left(px(bounds.left))
                        .bottom(px(bounds.bottom))
                        .flex_nowrap()
                        .children(
                            history
                                .into_iter()
                                .zip([Icon::Undo, Icon::Redo])
                                .map(|(item, icon)| self.tracked_button(p, item, Some(icon), cx)),
                        ),
                )
            })
            .children(status_island)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_clearance_translates_only_the_intersecting_content_column() {
        let client = Bounds::new(point(px(0.), px(0.)), size(px(430.), px(390.)));
        let caption = Some(Bounds::new(
            point(px(300.), px(0.)),
            size(px(130.), px(32.)),
        ));
        assert_eq!(
            passive_clearance(caption, client, px(16.), px(25.5)),
            px(10.5)
        );
        assert_eq!(passive_clearance(caption, client, px(16.), px(37.)), px(0.));
        assert_eq!(
            passive_clearance(caption, client, px(140.), px(25.5)),
            px(0.)
        );
        assert_eq!(
            passive_clearance(caption, client, px(16.), px(-20.5)),
            px(36.)
        );
        assert_eq!(passive_clearance(None, client, px(16.), px(0.)), px(0.));
    }

    #[test]
    fn caption_exclusions_leave_the_full_client_measure_intact() {
        use crate::chrome::Chrome;
        use pell_platform::Caption;

        for width in [430.5, 740.25, 5120.] {
            let lower = status::lower(width, 148., None, true, false);
            let base = document_insets(width, false, lower);
            for caption in [
                Caption::TrafficLights,
                Caption::Overlay {
                    right: px(138.5),
                    height: px(80.25),
                },
            ] {
                let chrome = Chrome::layout(caption, px(width));
                let mut insets = base;
                insets.clear_top(chrome.depth);
                assert_eq!(insets.side, base.side);
                assert_eq!(insets.above, chrome.depth + px(CLEAR));
                assert_eq!(insets.start, base.start.max(insets.above));
            }
        }
    }

    #[test]
    fn optional_document_metrics_fit_after_required_text() {
        let fit = |room| status::fit_metrics(100., [40., 65.], |width| width <= room);
        assert_eq!(fit(140.), 1);
        assert_eq!(fit(139.75), 0);
        assert_eq!(fit(205.), 2);
    }

    #[test]
    fn selection_keeps_the_document_row_and_history_anchored() {
        // Two 14 px margins, 74 px history, a 10 px gap, and a 224 px text budget.
        for (width, stacked) in [
            (335.75, true),
            (336., false),
            (336.25, false),
            (740.25, false),
        ] {
            let mut idle = status::lower(width, 180., None, true, false);
            let mut active = status::lower(width, 180., Some(500.), true, false);
            assert_eq!(
                idle.status
                    .expect("idle status determines the lane")
                    .stacked,
                stacked
            );
            assert_eq!(
                idle.status
                    .expect("idle document status is visible")
                    .shell
                    .height,
                32.
            );
            assert_eq!(
                active
                    .status
                    .expect("selection status is visible")
                    .shell
                    .height,
                59.
            );
            // A wrapped disclosure grows both layouts by the same amount.
            status::grow_document(&mut idle, 40.);
            status::grow_document(&mut active, 40.);
            let idle_status = idle.status.expect("wrapped idle status is visible");
            let selected = active.status.expect("wrapped selection status is visible");
            assert_eq!(active.tools, idle.tools);
            assert_eq!(selected.document, idle_status.document);
            assert_eq!(selected.shell.bottom, idle_status.shell.bottom);
            assert_eq!(selected.shell.height, idle_status.shell.height + 27.);
            assert_eq!(
                selected
                    .selection
                    .expect("selected text has an upper row")
                    .bottom,
                selected.document.bottom + selected.document.height + 1.
            );
            let insets = document_insets(width, true, active);
            let clearance = px(selected.shell.bottom + selected.shell.height + CLEAR);
            assert!(insets.below >= clearance);
            assert!(insets.end >= clearance);
        }
    }

    #[test]
    fn a_sheet_keeps_required_status_and_suppresses_selection_details() {
        let lower = status::lower(430., 180., Some(160.), true, true);
        let status = lower
            .status
            .expect("document status remains visible behind the sheet");
        assert_eq!(status.document.width, 180.);
        assert_eq!(status.selection, None);
        assert_eq!(status.shell.height, 32.);
    }
}
