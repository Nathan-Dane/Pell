mod interaction;
mod note;
mod notice;
pub(super) mod status;

pub(super) use super::viewport::{CLEAR, Insets};
use super::viewport::{in_pane, pane_bounds};
use super::{Host, Palette, Screen, application, content, content_layer, island};
use super::{controls::Face, icon::Icon};
use gpui::{
    AnyElement, Bounds, Context, Div, Pixels, Stateful, Window, point, prelude::*, px, size,
};
pub(super) use interaction::{AccessibleFocus, Press, document_button};
pub(super) use note::NoteFocus;
pub(super) use notice::{FileNotice, Message};
pub(super) use pell_design::placement::{GROUP, TOP};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET};
use pell_design::{appearance::SurfaceRole, placement};
use pell_views::operations::{FileMenu, FileTarget};
use pell_views::presentation::{Content, Control, Presentation};

const HISTORY_WIDTH: f32 = 2. * CONTROL_HEIGHT + super::BUTTON_GAP + 2. * ISLAND_INSET;

fn document_insets(width: f32, has_view: bool, lower: placement::LowerLayout) -> Insets {
    let mut insets = placement::document(width, has_view, HISTORY_WIDTH, 0., 0.).insets;
    lower.apply_clearance(&mut insets);
    insets.into()
}

/// Where a passive document must clear the native buttons. Text passes behind
/// the macOS ones in every state, so it stays where it was.
fn caption_mask(caption: pell_platform::Caption, width: Pixels) -> Option<Bounds<Pixels>> {
    use pell_platform::Caption;
    match caption {
        Caption::System | Caption::TrafficLights => None,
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

/// Where file messages begin, below the header and any native buttons.
pub(super) fn notices_top(depth: Pixels) -> Pixels {
    depth.max(px(TOP + GROUP)) + px(CLEAR)
}

/// What there is to say about files, whichever surface shows it.
#[derive(Default)]
pub(super) struct Messages {
    /// Belongs to the tab on screen. One from a refused save stays until a save
    /// succeeds. A later check of the file can clear any other.
    pub disk_warning: Option<&'static str>,
    pub failure: Option<&'static str>,
    pub other: Option<gpui::SharedString>,
    /// Settings closed before it could show this failure.
    pub settings: Option<&'static str>,
    pub hold: Option<&'static str>,
    /// A folder that could not be chosen, then one that could not be listed.
    pub folder: [Option<&'static str>; 2],
    pub progress: Option<(Icon, &'static str)>,
}

pub(super) fn messages(from: Messages) -> impl Iterator<Item = Message> {
    let plain = |text: Option<&'static str>| text.map(gpui::SharedString::from);
    let [choice, listing] = from.folder;
    let (background, progress) = from.progress.unzip();
    [
        ("disk-warning", Icon::FileChanged, plain(from.disk_warning)),
        ("file-failure", Icon::Warning, plain(from.failure)),
        ("other-file", Icon::Warning, from.other),
        ("settings-issue", Icon::Warning, plain(from.settings)),
        ("file-hold", Icon::Info, plain(from.hold)),
        ("folder-choice", Icon::FolderWarning, plain(choice)),
        ("folder-listing", Icon::FolderWarning, plain(listing)),
        (
            "file-progress",
            background.unwrap_or(Icon::Loading),
            plain(progress),
        ),
    ]
    .into_iter()
    .filter_map(|(id, icon, text)| {
        Some(Message {
            id,
            icon,
            text: text?,
        })
    })
}

impl Host {
    /// Messages about files, most urgent first, with every name in full.
    pub(super) fn file_messages(
        &self,
        progress: Option<&'static str>,
    ) -> impl Iterator<Item = Message> + use<> {
        self.style_notice()
            .map(|card| Message {
                id: "style-save",
                icon: Icon::Warning,
                text: card.full(),
            })
            .into_iter()
            .chain(messages(Messages {
                disk_warning: self.disk_warning(),
                failure: self.file_failure,
                other: self.file_notice.as_ref().map(FileNotice::full),
                settings: self.settings_notice(),
                hold: self.hold_feedback(),
                folder: self.folder_notices(),
                progress: progress.map(|text| (self.background_icon(), text)),
            }))
    }

    fn named_notice(&self, id: &str) -> Option<&FileNotice> {
        match id {
            "style-save" => self.style_notice(),
            "other-file" => self.file_notice.as_ref(),
            _ => None,
        }
    }

    /// Stack file messages below the header and clear the text beneath them.
    /// A long name is shortened on screen, so that it cannot hide its reason.
    pub(super) fn file_notices(
        &self,
        p: Palette,
        pane_width: f32,
        depth: Pixels,
        progress: Option<&'static str>,
        window: &Window,
        mut clear_top: impl FnMut(Pixels),
    ) -> Vec<Stateful<Div>> {
        let mut top = notices_top(depth);
        self.file_messages(progress)
            .map(|message| {
                let named = self.named_notice(message.id);
                let (bottom, notice) =
                    status::file_notice(window, p, message, named, top, pane_width);
                clear_top(bottom);
                top = bottom + px(CLEAR);
                notice
            })
            .collect()
    }

    /// The same messages in the normal flow of a surface this wide.
    pub(super) fn listed_file_notices(
        &self,
        p: Palette,
        width: f32,
        progress: Option<&'static str>,
        window: &Window,
    ) -> Vec<Stateful<Div>> {
        self.file_messages(progress)
            .map(|message| {
                let named = self.named_notice(message.id);
                status::listed_notice(window, p, message, named, width)
            })
            .collect()
    }

    /// Build the document surface. The caller places the returned New control
    /// and File button.
    pub(super) fn document_frame(
        &mut self,
        p: Palette,
        view: Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Option<Control>, Option<AnyElement>) {
        // The desktop offers this view in More.
        let destination = view.view_destination().filter(|_| self.files.is_none());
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
        let table = self.table_surface();
        let history = [view.undo, redo];
        let details = self.status_button(p, cx);
        let Some(Screen::Example(presenter)) = self.sessions.active() else {
            unreachable!("inspection has its own surface");
        };
        let metrics = match table {
            Some(key) => status::Metrics::Table(presenter.table(key.open).map_or_else(
                || pell_views::presentation::table_tools::Status {
                    location: None,
                    size: self.rebuild.label().into(),
                },
                |grid| pell_views::presentation::table_tools::status(&grid),
            )),
            None => status::Metrics::Text(
                presenter
                    .status_metrics()
                    .expect("editable document metrics"),
            ),
        };
        let pane = self.document_pane(window);
        let client = window.viewport_size();
        let viewport = pane_bounds(pane, client.height);
        let file_feedback = self
            .background_file_feedback()
            .filter(|_| !view.status_is_refusal);
        let mut obstruction = chrome.depth;
        let file_notices =
            self.file_notices(p, pane.width(), chrome.depth, None, window, |bottom| {
                obstruction = obstruction.max(bottom);
            });
        // Both live and passive document painters record their own full-opacity paint.
        // GPUI keeps inherited opacity private, so admit only this known ancestry.
        // The Files sheet and every menu sit above the same path. Other renderers
        // keep opaque shells.
        let above = Above::top(
            self.dialog.is_some() || self.file_lifecycle.review().is_some(),
            !file_notices.is_empty(),
            self.menu_open() || self.tabs.menu.is_some(),
        );
        if (table.is_some() || lines.is_none())
            && (above.keeps_ink()
                || self.dialog.is_some()
                || (table.is_some() && self.file_lifecycle.review().is_some()))
            && p.theme.local_surface(SurfaceRole::Island).is_some()
            && let Some(materials) = &self.materials
        {
            self.local.enable(materials, cx);
        }
        let layer = self.local.layer.clone();
        let feedback = match file_feedback {
            Some(text) => Some((text, self.background_icon())),
            None => status.map(|text| (text, Icon::Info)),
        };
        let sheet = self.sheet_open();
        let table_backdrop =
            table.is_some() && (self.dialog.is_some() || self.file_lifecycle.review().is_some());
        let visibility = status::Visibility::new(
            self.panel.is_some(),
            self.showing_document_details(),
            sheet || self.dialog.is_some() || table_backdrop,
        );
        let attention = file_feedback.is_some() || view.status_is_refusal || view.near_limit;
        let live = if cfg!(target_os = "macos") {
            let current = feedback.filter(|_| attention).map(|(text, _)| {
                let serial = if file_feedback.is_some() {
                    self.save_refusal()
                        .filter(|failure| failure.message() == text)
                        .map(|failure| failure.id)
                } else {
                    presenter.refusal_serial()
                };
                (text, serial.unwrap_or_default())
            });
            self.tabs.attention.live(current, visibility.covered())
        } else {
            (attention && !visibility.panel_cover).then_some(0)
        };
        let (lower, status_island) = status::layout(
            window,
            p,
            (feedback, notice),
            attention,
            metrics,
            status::StatusPane {
                counts: self.settings().status_counts,
                layer: layer.clone(),
                width: pane.width(),
                source: lines.is_none() && table.is_none(),
                sheet_open: visibility.panel_cover,
                live,
            },
            details,
        );
        self.tabs.status = lower.status.map(|status| status.shell);
        let mut insets = document_insets(
            pane.width(),
            view.new_note.is_some() || destination.is_some(),
            lower,
        );
        insets.leading = px(pane.start);
        insets.clear_top(obstruction);
        if table_backdrop {
            let body = self.desktop_grid(p, insets.start, lower, window, cx);
            return (
                content::mount(content_layer("document-backdrop", p), pane, body, None),
                None,
                None,
            );
        }
        if let Some(dialog) = &self.dialog {
            // The mask stays in window coordinates, like the pane it is compared with.
            let caption = caption_mask(self.caption, client.width);
            let body = if let Some(lines) = lines {
                self.note_paint_only(
                    p,
                    lines,
                    insets,
                    caption,
                    viewport,
                    dialog.note_backdrop_offset.clone(),
                )
                .into_any_element()
            } else {
                self.editor
                    .paint_only(
                        presenter.source_input().expect("current source"),
                        insets,
                        caption,
                        layer,
                    )
                    .into_any_element()
            };
            // Share the live frame's placement and clipping without mounting
            // focus handles, status nodes or commands beneath the decision.
            let root = content_layer("document-backdrop", p);
            return (content::mount(root, pane, body, None), None, None);
        }
        // A sheet shows the file messages itself and covers the rest, which
        // screen readers must not reach either.
        let body = if table.is_some() {
            self.note_focus = None;
            self.desktop_grid(p, insets.start, lower, window, cx)
                .id("table-body")
        } else if let Some(lines) = lines {
            if sheet {
                self.note_focus = None;
                self.note_paint_only(p, lines, insets, None, viewport, Default::default())
            } else {
                self.note(p, lines, insets, viewport.size, window, cx)
            }
        } else {
            self.note_focus = None;
            self.editor.render(
                presenter,
                insets,
                self.modal_open(),
                layer.clone(),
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
                    && !self.menu_open()
                    && !self.file_in_flight()
                    && self
                        .panel_commands(FileMenu::File, FileTarget::displayed(intent))
                        .next()
                        .is_some()
            });
        let file = view.identity.filter(|_| chrome.show_identity).map(|file| {
            self.file_button(p, file, menu, chrome, cx)
                .into_any_element()
        });
        let file_notices = if sheet { Vec::new() } else { file_notices };
        let controls = in_pane(pane)
            // Only the examples show this, where the pane fills the client.
            .when_some(destination, |controls, item| {
                controls.child(
                    island(p)
                        .absolute()
                        .top(px(TOP))
                        .right(chrome.trailing)
                        .child(
                            self.tracked_button(p, item, Face::Icon, cx)
                                .min_w(chrome.button)
                                .w(chrome.button),
                        ),
                )
            })
            .when_some(
                lower.tools.filter(|_| !sheet && table.is_none()),
                |controls, bounds| {
                    controls.child(
                        layer
                            .island(p)
                            .absolute()
                            .left(px(bounds.left))
                            .bottom(px(bounds.bottom))
                            .flex_nowrap()
                            .children(
                                history
                                    .into_iter()
                                    .map(|item| self.tracked_button(p, item, Face::Icon, cx)),
                            ),
                    )
                },
            )
            .children(status_island.filter(|_| !sheet))
            .children(file_notices);
        (
            content::mount(root, pane, body, controls),
            view.new_note,
            file,
        )
    }
}

/// What is open above the text view, by what it means for the shells there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Above {
    Nothing,
    Menu,
    Notice,
    Decision,
}

impl Above {
    fn top(decision: bool, notice: bool, menu: bool) -> Self {
        match (decision, notice, menu) {
            (true, _, _) => Self::Decision,
            (_, true, _) => Self::Notice,
            (_, _, true) => Self::Menu,
            _ => Self::Nothing,
        }
    }

    /// Whether the live text view still paints everything beneath its shells. A menu
    /// has its own opaque card in front and adds nothing to that source, so the
    /// shells behind it stay as they were. A decision paints another copy of the
    /// document, and shells stay opaque beside a file notice.
    fn keeps_ink(self) -> bool {
        match self {
            Self::Nothing | Self::Menu => true,
            Self::Notice | Self::Decision => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_leaves_the_shells_behind_it_live() {
        for menu in [false, true] {
            assert!(Above::top(false, false, menu).keeps_ink());
            assert!(!Above::top(true, false, menu).keeps_ink());
            assert!(!Above::top(false, true, menu).keeps_ink());
        }
    }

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
    fn a_docked_panel_moves_every_document_surface_once() {
        use crate::chrome::Chrome;
        use placement::panels;

        let client = px(1080.);
        let caption = pell_platform::Caption::TrafficLights;
        let chrome = Chrome::layout(caption, client);
        for (leading, axis, prose) in [(None, 540., 242.), (Some(252.), 666., 368.)] {
            let pane = panels::fit(client.into(), 0., leading, None, panels::Side::Leading).editor;
            let viewport = pane_bounds(pane, px(720.));
            let input = chrome.header_input(client, pane, true, &[120.], 0, 0.);
            let header = placement::shell::document_header(input);
            assert_eq!(0.5 * (header.strip.start + header.strip.end), axis);

            // Everything below is local to the pane until its parent adds the offset.
            let lower = status::lower(pane.width(), 148., None, true, false);
            let tools = lower.tools.expect("history fits");
            assert_eq!(
                viewport.left() + px(tools.left + 0.5 * tools.width),
                px(axis)
            );
            let shell = lower.status.expect("status fits").shell;
            assert_eq!(
                viewport.left() + px(shell.left + shell.width),
                client - px(14.)
            );
            let insets = document_insets(pane.width(), true, lower);
            assert_eq!(viewport.left() + insets.side, px(prose));
            assert_eq!(viewport.right() - insets.side, px(2. * axis - prose));
        }
    }

    #[test]
    fn a_docked_backdrop_only_clears_captions_over_the_pane() {
        use pell_platform::Caption;
        use placement::panels;

        let client = px(1080.);
        let clearance = |caption, leading| {
            let pane = panels::fit(client.into(), 0., leading, None, panels::Side::Leading).editor;
            let mask = caption_mask(caption, client);
            passive_clearance(mask, pane_bounds(pane, px(720.)), px(16.), px(20.))
        };
        // Text already passes behind the traffic lights, so it never moves.
        assert_eq!(clearance(Caption::TrafficLights, None), px(0.));
        assert_eq!(clearance(Caption::TrafficLights, Some(252.)), px(0.));
        let buttons = Caption::Overlay {
            right: px(138.),
            height: px(32.),
        };
        assert_eq!(clearance(buttons, None), px(16.));
        assert_eq!(clearance(buttons, Some(252.)), px(16.));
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
        // Two 14 px margins, 64 px history, a 10 px gap, and a 224 px text budget.
        for (width, stacked) in [
            (325.75, true),
            (326., false),
            (326.25, false),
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
                28.
            );
            assert_eq!(
                active
                    .status
                    .expect("selection status is visible")
                    .shell
                    .height,
                55.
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
        assert_eq!(status.shell.height, 28.);
    }
}
