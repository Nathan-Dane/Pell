use super::{Action, Key, Scene, docs};
use crate::{ButtonKind, Host, Palette, controls, island, surfaces};
use gpui::{
    Context, Div, DragMoveEvent, KeyDownEvent, MouseButton, PathBuilder, Pixels, Render, Role,
    ScrollHandle, Size, Stateful, Window, accesskit, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::{appearance::SurfaceRole, placement::panels};
use pell_views::presentation::gallery_documents::View;

const SPLITTER_WIDTH: f32 = 8.;
const WIDTH_STEP: f32 = 16.;
const SIDE: panels::Side = panels::Side::Leading;

pub(super) fn trigger_inset(p: Palette) -> Pixels {
    px(surfaces::recipe(p, SurfaceRole::Island).geometry.inset)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FilesMode {
    Closed,
    Dock,
    Sheet,
}

pub(super) struct Files {
    pub(super) open: bool,
    pub(super) mode: FilesMode,
    pub(super) resize: Option<Resize>,
    preferred: f32,
    scroll: ScrollHandle,
}

impl Files {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            mode: FilesMode::Closed,
            preferred: panels::PREFERRED_WIDTH,
            resize: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn layout(&self, width: Pixels) -> panels::Layout {
        // The workspace strip can fit its compact overflow control within
        // the reading floor. The trailing slot is reserved for Results.
        panels::fit(
            width.into(),
            panels::MIN_EDITOR_WIDTH,
            self.open.then_some(self.preferred),
            None,
            SIDE,
        )
    }

    pub(super) fn update_mode(&mut self, layout: &panels::Layout) -> bool {
        let next = if layout.sheet.is_some_and(|sheet| sheet.side == SIDE) {
            FilesMode::Sheet
        } else if layout.leading.is_some() {
            FilesMode::Dock
        } else {
            FilesMode::Closed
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
    x: Pixels,
    width: f32,
    preferred: f32,
    viewport: Size<Pixels>,
    scale: f32,
    epoch: usize,
}

impl Resize {
    fn width_at(self, x: Pixels) -> f32 {
        let delta = match SIDE {
            panels::Side::Leading => f32::from(x - self.x),
            panels::Side::Trailing => f32::from(self.x - x),
        };
        let width = dock_width(self.width + delta, self.viewport.width);
        if width == self.width {
            self.preferred
        } else {
            width
        }
    }
}

fn dock_width(requested: f32, client: Pixels) -> f32 {
    panels::resize_width(requested).min(f32::from(client) - panels::MIN_EDITOR_WIDTH)
}

struct ResizePreview;

impl Render for ResizePreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Scene<'_, '_> {
    pub(super) fn files_trigger(&self, left: Pixels, top: Pixels, button: Pixels) -> Div {
        let open = self.scene.files.open;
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
        div().absolute().left(left).top(top).child(
            island(self.p).child(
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
                .aria_expanded(open)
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
        let sheet = self.scene.files.mode == FilesMode::Sheet;
        let gutter = px(12.);
        let mut recipe = surfaces::recipe(
            self.p,
            if sheet {
                SurfaceRole::Menu
            } else {
                SurfaceRole::Panel
            },
        );
        recipe.geometry.radius = 0.;
        recipe.border = None;
        if !sheet {
            recipe.shadow = None;
        }
        let scroll = &self.scene.files.scroll;
        let title = docs::files_title(view.rows().len());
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
            .child("×");
        let content = if view.rows().is_empty() {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(docs::EMPTY)
                .child(
                    self.button(
                        Key::FilesReset,
                        docs::RESET,
                        ButtonKind::Normal,
                        Action::Reset,
                    )
                    .child(docs::RESET),
                )
        } else {
            self.collection_rows(view, scroll, true)
        };
        surfaces::paint(div(), recipe)
            .id("workspace-files")
            .absolute()
            .left(px(bounds.start))
            .top_0()
            .bottom_0()
            .w(px(bounds.width()))
            .role(if sheet {
                Role::Dialog
            } else {
                Role::Complementary
            })
            .aria_label(title.clone())
            .when(sheet, |panel| {
                panel.a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            })
            .when_some(
                (!sheet)
                    .then(|| {
                        self.p
                            .theme
                            .border(pell_design::appearance::BorderRole::Divider)
                    })
                    .flatten(),
                |panel, rule| {
                    panel.child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(rule.width))
                            .bg(surfaces::color(rule.color)),
                    )
                },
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
                                    .id("files-title")
                                    .role(Role::Heading)
                                    .aria_level(2)
                                    .text_size(px(15.))
                                    .child(title),
                            )
                            .child(dismiss),
                    )
                    .child(
                        div()
                            .id("workspace-files-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .child(div().px(px(2.)).pt(px(2.)).pb(px(20.)).child(content)),
                    ),
            )
            .when(!sheet, |panel| {
                panel.child(
                    self.splitter(bounds.width(), window)
                        .absolute()
                        .right(px(-SPLITTER_WIDTH / 2.))
                        .top(content_top.max(px(62.)))
                        .bottom_0(),
                )
            })
    }

    fn splitter(&self, width: f32, window: &Window) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let max_width = dock_width(panels::MAX_WIDTH, viewport.width);
        let focus = &self.scene.focus[&Key::Splitter];
        let label_focus = focus.clone();
        let host = self.cx.weak_entity();
        let knob = div()
            .w(px(2.))
            .h(px(32.))
            .rounded_full()
            .bg(rgb(self.p.quiet));
        let base = div()
            .id(("files-splitter", epoch))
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
            .aria_label(docs::RESIZE_FILES)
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
                            && scene.accepts(epoch, Key::Splitter)
                            && window.viewport_size() == viewport
                            && window.scale_factor() == scale
                            && window.is_window_active()
                        {
                            scene.clear_press();
                            scene.files.resize = Some(Resize {
                                x: event.position.x,
                                width,
                                preferred: scene.files.preferred,
                                viewport,
                                scale,
                                epoch,
                            });
                            window.focus(&scene.focus[&Key::Splitter], cx);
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
                        let requested = match event.keystroke.key.as_str() {
                            "left" => dock_width(width - WIDTH_STEP, viewport.width),
                            "right" => dock_width(width + WIDTH_STEP, viewport.width),
                            "home" => panels::MIN_WIDTH,
                            "end" => max_width,
                            "enter" => panels::PREFERRED_WIDTH,
                            _ => return,
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        if requested != width || event.keystroke.key == "enter" {
                            host.resize_files(epoch, requested, window, cx);
                        }
                    }),
            )
            .on_a11y_action(accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.accepts(epoch, Key::Splitter))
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
                let requested = dock_width(width + delta, viewport.width);
                if requested != width {
                    let _ = host.update(cx, |host, cx| {
                        host.resize_files(epoch, requested, window, cx)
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
                let Some(resize) = scene.files.resize else {
                    return;
                };
                if event.event.pressed_button != Some(MouseButton::Left)
                    || !scene.accepts(resize.epoch, Key::Splitter)
                    || resize.viewport != window.viewport_size()
                    || resize.scale != window.scale_factor()
                    || !window.is_window_active()
                {
                    scene.interrupt_drag(window, cx);
                } else if scene
                    .files
                    .save_width(resize.width_at(event.event.position.x))
                {
                    cx.notify();
                }
            },
        ))
        .capture_any_mouse_up(self.cx.listener(|host, _, window, cx| {
            if let Some(scene) = &mut host.workspace
                && scene.files.resize.is_some()
            {
                scene.interrupt_drag(window, cx);
                cx.notify();
            }
        }))
    }
}

impl Host {
    fn resize_files(
        &mut self,
        epoch: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(scene) = self.workspace.as_mut()
            && scene.accepts(epoch, Key::Splitter)
            && window.is_window_active()
            && scene.files.save_width(width)
        {
            scene.interrupt_drag(window, cx);
            self.tab_navigation = true;
            cx.notify();
        }
    }
}

#[test]
fn files_reflow_restores_the_explicit_width_and_the_editor_keeps_its_floor() {
    let mut files = Files::new();
    assert!(files.layout(px(930.)).leading.is_none());
    files.open = true;
    assert!(files.save_width(380.));
    let dock = files.layout(px(735.));
    assert!(files.update_mode(&dock));
    assert!(files.mode == FilesMode::Dock);
    assert_eq!(dock.editor.width(), 430.);
    assert_eq!(dock.leading.map(panels::Bounds::width), Some(305.));
    let sheet = files.layout(px(734.75));
    assert!(files.update_mode(&sheet));
    assert!(files.mode == FilesMode::Sheet);
    assert_eq!(
        sheet.sheet.map(|sheet| sheet.side),
        Some(panels::Side::Leading)
    );
    assert_eq!(sheet.editor.width(), 734.75);
    assert_eq!(
        files.layout(px(930.)).leading.map(panels::Bounds::width),
        Some(380.)
    );
    assert!(files.save_width(1000.));
    assert_eq!(files.preferred, panels::MAX_WIDTH);
}

#[test]
fn dragging_a_constrained_splitter_keeps_the_saved_width_until_the_edge_moves() {
    let resize = Resize {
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
