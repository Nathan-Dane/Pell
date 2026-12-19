use super::{
    Action, FilesCommand, Key, Scene, docs,
    glyph::Glyph,
    library::{Section, en},
};
use crate::{ButtonKind, Host, Palette, controls, island, surfaces};
use gpui::{
    Context, Div, DragMoveEvent, KeyDownEvent, MouseButton, PathBuilder, Pixels, Render, Role,
    ScrollHandle, Size, Stateful, Window, accesskit, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::{
    appearance::{DockSide, SurfaceRole},
    placement::panels,
};
use pell_views::presentation::gallery_documents::View;

const SPLITTER_WIDTH: f32 = 8.;
const WIDTH_STEP: f32 = 16.;
const SIDE: panels::Side = panels::Side::Leading;

pub(super) fn trigger_inset(p: Palette) -> Pixels {
    px(surfaces::recipe(p, SurfaceRole::Island).geometry.inset)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelMode {
    Closed,
    Dock,
    Sheet,
}

pub(super) struct Panel {
    pub(super) mode: PanelMode,
    pub(super) preferred: f32,
    pub(super) scroll: ScrollHandle,
    side: panels::Side,
}

impl Panel {
    pub(super) fn for_side(side: panels::Side) -> Self {
        Self {
            side,
            mode: PanelMode::Closed,
            preferred: panels::PREFERRED_WIDTH,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn update_mode(&mut self, layout: &panels::Layout) -> bool {
        let next = if layout.sheet.is_some_and(|sheet| sheet.side == self.side) {
            PanelMode::Sheet
        } else if match self.side {
            panels::Side::Leading => layout.leading.is_some(),
            panels::Side::Trailing => layout.trailing.is_some(),
        } {
            PanelMode::Dock
        } else {
            PanelMode::Closed
        };
        std::mem::replace(&mut self.mode, next) != next
    }

    fn save_width(&mut self, width: f32) -> bool {
        let next = panels::resize_width(width);
        std::mem::replace(&mut self.preferred, next) != next
    }
}

#[derive(Clone, Copy)]
pub(super) struct Resize {
    side: panels::Side,
    max_width: f32,
    x: Pixels,
    width: f32,
    preferred: f32,
    viewport: Size<Pixels>,
    scale: f32,
    epoch: usize,
}

impl Resize {
    fn width_at(self, x: Pixels) -> f32 {
        let delta = match self.side {
            panels::Side::Leading => f32::from(x - self.x),
            panels::Side::Trailing => f32::from(self.x - x),
        };
        let width = dock_width(self.width + delta, self.max_width);
        if width == self.width {
            self.preferred
        } else {
            width
        }
    }
}

fn dock_width(requested: f32, max_width: f32) -> f32 {
    panels::resize_width(requested).min(max_width)
}

fn splitter_key(side: panels::Side) -> Key {
    match side {
        panels::Side::Leading => Key::Splitter,
        panels::Side::Trailing => Key::Find(super::finder::Control::Splitter),
    }
}

struct ResizePreview;

impl Render for ResizePreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) struct PanelFrame {
    pub(super) side: panels::Side,
    pub(super) bounds: panels::Bounds,
    pub(super) client_start: Pixels,
    pub(super) content_top: Pixels,
}

fn files_status(message: &'static str) -> Stateful<Div> {
    div()
        .id("workspace-files-status")
        .role(Role::Status)
        .aria_label(message)
        .aria_value(message)
        .a11y_synthetic_children(|builder| {
            builder.parent_node().set_live(accesskit::Live::Polite);
        })
        .text_size(px(12.))
        .child(gpui::Text::new_inaccessible(message.into()))
}

#[test]
fn files_status_exposes_one_named_value_for_loading_and_failure() {
    use gpui::Element;
    for message in [en::FILES_LOADING, en::FILES_FAILED] {
        let line = files_status(message);
        assert_eq!(line.a11y_role(), Some(Role::Status));
        let mut node = accesskit::Node::new(Role::Status);
        line.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some(message));
        assert_eq!(node.value(), Some(message));
    }
}

impl Scene<'_, '_> {
    pub(super) fn files_trigger(&self, left: Pixels, top: Pixels, button: Pixels) -> Div {
        let open = self.scene.files.mode != PanelMode::Closed;
        let palette = self.p;
        let glyph = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x, y| bounds.origin + point(px(x), px(y));
                let mut path = PathBuilder::stroke(px(1.25));
                path.move_to(at(1.5, 3.));
                path.line_to(at(14.5, 3.));
                path.line_to(at(14.5, 13.));
                path.line_to(at(1.5, 13.));
                path.close();
                path.move_to(at(6., 3.));
                path.line_to(at(6., 13.));
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(if open { palette.accent } else { palette.ink }));
                }
            },
        )
        .size(px(16.))
        .flex_none();
        let backing = if open {
            div().flex().p(trigger_inset(self.p))
        } else {
            island(self.p)
        };
        div().absolute().left(left).top(top).child(
            backing.child(
                self.button(
                    Key::Files,
                    docs::FILES,
                    if open {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Quiet
                    },
                    if open {
                        Action::DismissFiles
                    } else {
                        Action::OpenFiles
                    },
                )
                .w(button)
                .min_w(button)
                .px_0()
                .when(open, |button| button.aria_description(docs::DISMISS_FILES))
                .child(glyph),
            ),
        )
    }

    pub(super) fn files_panel(
        &self,
        view: &View<'_>,
        bounds: panels::Bounds,
        client_start: Pixels,
        content_top: Pixels,
        window: &Window,
    ) -> Stateful<Div> {
        let scroll = &super::display_scroll(&self.scene.files.scroll, self.passive);
        let title = docs::FILES.to_owned();
        let dismiss = self
            .button(
                Key::DismissFiles,
                docs::DISMISS_FILES,
                ButtonKind::Quiet,
                Action::DismissFiles,
            )
            .w(px(28.))
            .min_w(px(28.))
            .min_h(px(28.))
            .px_0()
            .flex_none()
            .child(Glyph::Close.element());
        let state = &self.scene.file_state;
        let listing = state.library.listing(view, state.section);
        let filter = state.field.as_ref().map(|field| {
            crate::field::TextField::element(
                field,
                "workspace-files-filter",
                en::FILTER,
                self.p,
                self.keyboard,
                self.cx,
            )
            .min_w_0()
            .when(
                state.library.filter().is_empty() && self.focused != Some(Key::FilesFilter),
                |input| {
                    input.child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .top(px(5.))
                            .text_color(rgb(self.p.quiet))
                            .child(gpui::Text::new_inaccessible(en::FILTER.into())),
                    )
                },
            )
        });
        let scopes = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .gap_1()
            .children(Section::ALL.map(|section| {
                let selected = section == state.section;
                self.button(
                    Key::FilesSection(section),
                    section.label(),
                    if selected {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Quiet
                    },
                    Action::Files(FilesCommand::Section(section)),
                )
                .aria_selected(selected)
                .min_w_0()
                .px(px(4.))
                .whitespace_nowrap()
                .child(section.label())
            }));
        let status = state.status().map(|(message, failed)| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(files_status(message))
                .when(failed, |status| {
                    status.child(
                        self.button(
                            Key::FilesRetry,
                            en::RETRY,
                            ButtonKind::Quiet,
                            Action::Files(FilesCommand::Retry),
                        )
                        .text_color(rgb(self.p.accent))
                        .child(en::RETRY),
                    )
                })
        });
        let rows = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(2.))
            .pt(px(2.))
            .pb(px(20.))
            .children(
                listing
                    .empty
                    .map(|empty| div().px_1().text_size(px(13.)).child(empty)),
            )
            .children(
                listing
                    .files
                    .into_iter()
                    .map(|file| super::result_row::WholeRow(self.file_row(view, file, scroll))),
            )
            .when(view.rows().is_empty(), |rows| {
                rows.child(
                    self.button(
                        Key::FilesReset,
                        docs::RESET,
                        ButtonKind::Normal,
                        Action::Reset,
                    )
                    .child(docs::RESET),
                )
            });
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .children(filter)
            .child(scopes)
            .children(status)
            .child(
                div()
                    .id("workspace-files-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(rows),
            );
        self.panel(
            PanelFrame {
                side: SIDE,
                bounds,
                client_start,
                content_top,
            },
            title,
            dismiss,
            content,
            window,
        )
    }

    pub(super) fn panel(
        &self,
        frame: PanelFrame,
        title: String,
        dismiss: Stateful<Div>,
        content: impl gpui::IntoElement,
        window: &Window,
    ) -> Stateful<Div> {
        let PanelFrame {
            side,
            bounds,
            client_start,
            content_top,
        } = frame;
        let empty_review_results = side == panels::Side::Trailing && !self.shows_document_find();
        let sheet = self.scene.panel(side).mode == PanelMode::Sheet;
        let id = match side {
            panels::Side::Leading => "workspace-files",
            panels::Side::Trailing => "workspace-results",
        };
        let recipe = surfaces::recipe(
            self.p,
            if sheet {
                SurfaceRole::Sheet
            } else {
                SurfaceRole::Dock(match side {
                    panels::Side::Leading => DockSide::Left,
                    panels::Side::Trailing => DockSide::Right,
                })
            },
        );
        let gutter = px(recipe.geometry.inset);
        surfaces::paint(div(), recipe)
            .id(id)
            .absolute()
            .left(px(bounds.start))
            .top_0()
            .bottom(self.scene.warning_band())
            .w(px(bounds.width()))
            .role(if sheet {
                Role::Dialog
            } else {
                Role::Complementary
            })
            .aria_label(title.clone())
            .when(
                sheet
                    && !self.passive
                    && self.scene.warning_band() == px(0.)
                    && !self.scene.sample_commands
                    && self.scene.file_state.popup.is_none(),
                |panel| panel.a11y_synthetic_children(|builder| builder.parent_node().set_modal()),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(client_start)
                    .bottom_0()
                    .block_mouse_except_scroll(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(content_top.max(px(60.)))
                    .bottom_0()
                    .block_mouse_except_scroll()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .px(gutter)
                    .child(
                        div()
                            .h(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(1.))
                            .mt(px(4.))
                            .mb(gutter)
                            .child(
                                div()
                                    .id("panel-title")
                                    .role(Role::Heading)
                                    .aria_level(2)
                                    .pl(px(6.))
                                    .text_size(px(15.))
                                    .line_height(px(19.8))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(2.))
                                    .when(side == SIDE, |buttons| {
                                        buttons.child(
                                            self.button(
                                                Key::Recovery,
                                                en::RECOVERY,
                                                ButtonKind::Quiet,
                                                Action::OpenRecovery,
                                            )
                                            .child(en::RECOVERY),
                                        )
                                    })
                                    .when(
                                        sheet
                                            && !empty_review_results
                                            && (self
                                                .scene
                                                .accepts(self.scene.epoch, Key::SampleCommands)
                                                || self.scene.sample_commands),
                                        |buttons| buttons.child(self.sample_trigger()),
                                    )
                                    .when(!empty_review_results, |buttons| buttons.child(dismiss)),
                            ),
                    )
                    .child(content)
                    .when(empty_review_results, |panel| {
                        panel.child(
                            div()
                                .id("workspace-review-results-empty")
                                .px(px(6.))
                                .text_size(px(13.))
                                .text_color(rgb(self.p.quiet))
                                .child(en::NO_REVIEW_RESULTS),
                        )
                    }),
            )
            .when(!sheet && !empty_review_results, |panel| {
                panel.child(
                    self.splitter(side, bounds.width(), window)
                        .absolute()
                        .when(side == SIDE, |splitter| {
                            splitter.right(px(-SPLITTER_WIDTH / 2.))
                        })
                        .when(side != SIDE, |splitter| {
                            splitter.left(px(-SPLITTER_WIDTH / 2.))
                        })
                        .top(content_top.max(px(62.)))
                        .bottom_0(),
                )
            })
    }

    fn splitter(&self, side: panels::Side, width: f32, window: &Window) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let other = match side {
            panels::Side::Leading => panels::Side::Trailing,
            panels::Side::Trailing => panels::Side::Leading,
        };
        let reserve = if self.scene.panel(other).mode == PanelMode::Dock {
            panels::MIN_WIDTH
        } else {
            0.
        };
        let max_width = dock_width(
            panels::MAX_WIDTH,
            f32::from(viewport.width) - self.scene.editor_min - reserve,
        );
        let key = splitter_key(side);
        let focus = &self.scene.focus[&key];
        let label_focus = focus.clone();
        let host = self.cx.weak_entity();
        let knob = div()
            .w(px(2.))
            .h(px(32.))
            .rounded_full()
            .bg(rgb(self.p.quiet));
        let base = div()
            .id(("panel-splitter", epoch))
            .relative()
            .w(px(SPLITTER_WIDTH))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .track_focus(focus)
            .role(Role::Splitter)
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_label(if side == SIDE {
                docs::RESIZE_FILES
            } else {
                super::finder::copy::RESIZE_RESULTS
            })
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter")
            .aria_numeric_value(f64::from(width))
            .aria_min_numeric_value(f64::from(panels::MIN_WIDTH))
            .aria_max_numeric_value(f64::from(max_width))
            .aria_numeric_value_step(f64::from(WIDTH_STEP))
            .child(knob)
            .capture_any_mouse_down(self.cx.listener(controls::clear_focus_cues))
            .on_mouse_down(
                MouseButton::Left,
                self.cx
                    .listener(move |host, event: &gpui::MouseDownEvent, window, cx| {
                        if let Some(scene) = host.workspace.as_mut()
                            && scene.accepts(epoch, key)
                            && window.viewport_size() == viewport
                            && window.scale_factor() == scale
                            && window.is_window_active()
                        {
                            scene.clear_press();
                            scene.panel_resize = Some(Resize {
                                side,
                                max_width,
                                x: event.position.x,
                                width,
                                preferred: scene.panel(side).preferred,
                                viewport,
                                scale,
                                epoch,
                            });
                            window.focus(&scene.focus[&key], cx);
                        }
                    }),
            )
            .on_drag(ResizePreview, |_, _, _, cx| cx.new(|_| ResizePreview))
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let direction = if side == SIDE { 1. } else { -1. };
                        let requested = match event.keystroke.key.as_str() {
                            "left" => dock_width(width - direction * WIDTH_STEP, max_width),
                            "right" => dock_width(width + direction * WIDTH_STEP, max_width),
                            "home" => panels::MIN_WIDTH,
                            "end" => max_width,
                            "enter" => panels::PREFERRED_WIDTH,
                            _ => return,
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        if requested != width || event.keystroke.key == "enter" {
                            host.resize_panel(side, epoch, requested, window, cx);
                        }
                    }),
            )
            .on_a11y_action(accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.tab_navigation = true;
                        window.focus(&label_focus, cx);
                        cx.notify();
                    }
                });
            });
        let base = [
            (accesskit::Action::Decrement, -WIDTH_STEP),
            (accesskit::Action::Increment, WIDTH_STEP),
        ]
        .into_iter()
        .fold(base, |base, (action, delta)| {
            let host = self.cx.weak_entity();
            base.on_a11y_action(action, move |_, window, cx| {
                let requested = dock_width(width + delta, max_width);
                if requested != width {
                    let _ = host.update(cx, |host, cx| {
                        host.resize_panel(side, epoch, requested, window, cx)
                    });
                }
            })
        });
        controls::keyboard_cue(base, self.keyboard, self.p, ButtonKind::Quiet, focus)
    }

    pub(super) fn track_resize(&self, root: Stateful<Div>) -> Stateful<Div> {
        root.on_drag_move(self.cx.listener(
            |host, event: &DragMoveEvent<ResizePreview>, window, cx| {
                let Some(scene) = &mut host.workspace else {
                    return;
                };
                let Some(resize) = scene.panel_resize else {
                    return;
                };
                if event.event.pressed_button != Some(MouseButton::Left)
                    || !scene.accepts(resize.epoch, splitter_key(resize.side))
                    || resize.viewport != window.viewport_size()
                    || resize.scale != window.scale_factor()
                    || !window.is_window_active()
                {
                    scene.interrupt_drag(window, cx);
                } else if scene
                    .panel_mut(resize.side)
                    .save_width(resize.width_at(event.event.position.x))
                {
                    scene.search.active_side = resize.side;
                    cx.notify();
                }
            },
        ))
        .capture_any_mouse_up(self.cx.listener(|host, _, window, cx| {
            if let Some(scene) = &mut host.workspace
                && scene.panel_resize.is_some()
            {
                scene.interrupt_drag(window, cx);
                cx.notify();
            }
        }))
    }
}

impl Host {
    fn resize_panel(
        &mut self,
        side: panels::Side,
        epoch: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(scene) = self.workspace.as_mut()
            && scene.accepts(epoch, splitter_key(side))
            && window.is_window_active()
            && scene.panel_mut(side).save_width(width)
        {
            scene.search.active_side = side;
            scene.interrupt_drag(window, cx);
            self.tab_navigation = true;
            cx.notify();
        }
    }
}

#[test]
fn files_reflow_restores_the_explicit_width_and_the_editor_keeps_its_floor() {
    let mut files = Panel::for_side(panels::Side::Leading);
    let layout = |width, preferred| {
        panels::fit(width, panels::MIN_EDITOR_WIDTH, Some(preferred), None, SIDE)
    };
    assert!(files.save_width(380.));
    let dock = layout(735., files.preferred);
    assert!(files.update_mode(&dock));
    assert!(files.mode == PanelMode::Dock);
    assert_eq!(dock.editor.width(), 430.);
    assert_eq!(dock.leading.map(panels::Bounds::width), Some(305.));
    let sheet = layout(734.75, files.preferred);
    assert!(files.update_mode(&sheet));
    assert!(files.mode == PanelMode::Sheet);
    assert_eq!(
        sheet.sheet.map(|sheet| sheet.side),
        Some(panels::Side::Leading)
    );
    assert_eq!(sheet.editor.width(), 734.75);
    assert_eq!(
        layout(930., files.preferred)
            .leading
            .map(panels::Bounds::width),
        Some(380.)
    );
    assert!(files.save_width(1000.));
    assert_eq!(files.preferred, panels::MAX_WIDTH);
}

#[test]
fn dragging_a_constrained_splitter_keeps_the_saved_width_until_the_edge_moves() {
    let resize = Resize {
        side: SIDE,
        max_width: 305.,
        x: px(300.),
        width: 305.,
        preferred: 380.,
        viewport: gpui::size(px(735.), px(500.)),
        scale: 1.,
        epoch: 0,
    };
    assert_eq!(resize.width_at(px(350.)), 380.);
    assert_eq!(resize.width_at(px(275.)), 280.);
    assert_eq!(resize.width_at(px(100.)), panels::MIN_WIDTH);
}
