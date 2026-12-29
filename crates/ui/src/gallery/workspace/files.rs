use super::{Action, Key, Scene, docs, sidebar::Frame};
use crate::{
    ButtonKind, Host, controls,
    icon::{IconSize, icon},
};
use gpui::{
    Context, Div, DragMoveEvent, KeyDownEvent, MouseButton, Pixels, Render, Role, ScrollHandle,
    Size, Stateful, Window, accesskit, div, prelude::*, px, rgb,
};
use pell_design::placement::{browser, header, panels};
use pell_views::tool::Tool;

const SPLITTER_WIDTH: f32 = 8.;
const WIDTH_STEP: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelMode {
    Closed,
    Dock,
    Sheet,
}

/// The sidebar's saved width and scroll, and how this window shows it.
pub(super) struct Panel {
    pub(super) mode: PanelMode,
    pub(super) preferred: f32,
    pub(super) scroll: ScrollHandle,
}

impl Default for Panel {
    /// Files opens as wide as it does on the desktop.
    fn default() -> Self {
        Self {
            mode: PanelMode::Closed,
            preferred: browser::DEFAULT_WIDTH,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Panel {
    fn save_width(&mut self, width: f32) -> bool {
        let next = panels::resize_width(width);
        std::mem::replace(&mut self.preferred, next) != next
    }
}

/// How this window shows Files, the results that can stand in its place, and
/// the document. Find never changes what the reader asked of Files, so closing
/// Find brings it back as it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shown {
    pub(super) files: PanelMode,
    pub(super) results: PanelMode,
    /// Files covers the document, which stays where it was.
    pub(super) full: bool,
    pub(super) editor: panels::Bounds,
    /// The fitted width in saved units for both Files and results.
    pub(super) docked: Option<f32>,
}

/// What the reader asked for, whatever fits in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Asked {
    pub(super) files: bool,
    pub(super) full: bool,
    pub(super) find: bool,
    pub(super) results: bool,
}

/// Whether a window has room for Files beside the document.
pub(super) fn docks(client: f32) -> bool {
    fit(client, browser::DEFAULT_WIDTH).leading.is_some()
}

fn fit(client: f32, saved: f32) -> panels::Layout {
    let side = panels::Side::Leading;
    panels::fit(client, panels::MIN_EDITOR_WIDTH, Some(saved), None, side)
}

impl Shown {
    pub(super) fn new(client: f32, saved: f32, asked: Asked) -> Self {
        let layout = fit(client, saved);
        let wide = layout.leading.is_some();
        let results = match (asked.find && asked.results, wide) {
            (false, _) => PanelMode::Closed,
            (true, true) => PanelMode::Dock,
            (true, false) => PanelMode::Sheet,
        };
        let files = if !asked.files || results == PanelMode::Dock {
            PanelMode::Closed
        } else if wide {
            PanelMode::Dock
        } else if asked.find {
            // The sheet would cover the matches.
            PanelMode::Closed
        } else {
            PanelMode::Sheet
        };
        let docked = (files == PanelMode::Dock || results == PanelMode::Dock)
            .then_some(layout.leading)
            .flatten()
            .map(panels::Bounds::width);
        Self {
            files,
            results,
            full: asked.full && files != PanelMode::Closed && !asked.find,
            editor: panels::Bounds {
                start: docked.map_or(0., |width| {
                    header(client).edge + (width - browser::SAVED_WIDTH_OFFSET)
                }),
                end: client,
            },
            docked,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Resize {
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
        let width = dock_width(self.width + f32::from(x - self.x), self.max_width);
        if width == self.width {
            self.preferred
        } else {
            width
        }
    }
}

/// Drag, keyboard and accessibility actions all operate in saved units.
fn splitter_width(frame: &Frame) -> f32 {
    frame.place.panel.width + browser::SAVED_WIDTH_OFFSET
}

fn dock_width(requested: f32, max_width: f32) -> f32 {
    panels::resize_width(requested).min(max_width)
}

struct ResizePreview;

impl Render for ResizePreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) fn files_status(message: &'static str) -> Stateful<Div> {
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
    use super::library::en;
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
    pub(super) fn files_trigger(&self, button: Pixels) -> Stateful<Div> {
        let open = self.scene.files.mode != PanelMode::Closed;
        let ink = if open { self.p.accent } else { self.p.ink };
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
        .flex_none()
        .when(open, |button| button.aria_description(docs::DISMISS_FILES))
        .child(icon(Tool::Files.icon(), IconSize::Small, ink))
    }

    /// The sidebar's edge in the dock. A sheet keeps its width.
    pub(super) fn files_splitter(&self, frame: &Frame, window: &Window) -> Option<Stateful<Div>> {
        let area = frame.place.splitter?;
        let width = splitter_width(frame);
        Some(
            self.splitter(width, window)
                .absolute()
                .left(px(area.left))
                .top(px(area.top))
                .w(px(area.width))
                .h(px(area.height)),
        )
    }

    fn splitter(&self, width: f32, window: &Window) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let max_width = dock_width(
            panels::MAX_WIDTH,
            f32::from(viewport.width) - panels::MIN_EDITOR_WIDTH,
        );
        let key = Key::Splitter;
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
                            && scene.accepts(epoch, key)
                            && window.viewport_size() == viewport
                            && window.scale_factor() == scale
                            && window.is_window_active()
                        {
                            scene.clear_press();
                            scene.panel_resize = Some(Resize {
                                max_width,
                                x: event.position.x,
                                width,
                                preferred: scene.files.preferred,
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
                        let requested = match event.keystroke.key.as_str() {
                            "left" => dock_width(width - WIDTH_STEP, max_width),
                            "right" => dock_width(width + WIDTH_STEP, max_width),
                            "home" => panels::MIN_WIDTH,
                            "end" => max_width,
                            "enter" => browser::DEFAULT_WIDTH,
                            _ => return,
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        if requested != width || event.keystroke.key == "enter" {
                            host.resize_panel(epoch, requested, window, cx);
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
                        host.resize_panel(epoch, requested, window, cx)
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
    let mut files = Panel::default();
    let shown = |width, saved| {
        let asked = Asked {
            files: true,
            ..Asked::default()
        };
        Shown::new(width, saved, asked)
    };
    assert!(files.save_width(380.));
    let dock = shown(735., files.preferred);
    assert_eq!(dock.files, PanelMode::Dock);
    assert_eq!(dock.editor.width(), 436.);
    assert_eq!(dock.docked, Some(305.));
    let frame = Frame::new(
        (735., 720.),
        0.,
        super::sidebar::Width {
            saved: files.preferred,
            docked: dock.docked,
            full: false,
        },
        false,
        None,
        false,
    );
    assert_eq!(dock.editor.start, frame.place.panel.right());
    assert_eq!(splitter_width(&frame), 305.);
    let sheet = shown(734.75, files.preferred);
    assert_eq!(sheet.files, PanelMode::Sheet);
    assert_eq!(sheet.docked, None);
    assert_eq!(sheet.editor.width(), 734.75);
    assert_eq!(shown(930., files.preferred).docked, Some(380.));
    assert!(files.save_width(1000.));
    assert_eq!(files.preferred, panels::MAX_WIDTH);
}

#[test]
fn results_take_the_place_of_files_and_find_uncovers_the_document() {
    use PanelMode::{Closed, Dock, Sheet};

    for files in [false, true] {
        for full in [false, true] {
            let shown = |width, find, results| {
                let asked = Asked {
                    files,
                    full,
                    find,
                    results,
                };
                Shown::new(width, 300., asked)
            };
            let open = |mode| if files { mode } else { Closed };
            // Wide enough for a dock, the results have the bounds of Files.
            for width in [735., 1080.] {
                assert!(docks(width));
                let before = shown(width, false, false);
                assert_eq!((before.files, before.results), (open(Dock), Closed));
                assert_eq!(before.full, files && full);
                let find = shown(width, true, false);
                assert_eq!((find.files, find.results), (open(Dock), Closed));
                assert!(!find.full);
                // The document does not move when Files stops covering it.
                assert_eq!(find.editor, before.editor);
                let results = shown(width, true, true);
                assert_eq!((results.files, results.results), (Closed, Dock));
                assert_eq!(results.editor.start, 294.);
                assert_eq!(results.docked, Some(300.));
                if files {
                    assert_eq!(results.editor, before.editor);
                    assert_eq!(results.docked, before.docked);
                }
                assert_eq!(shown(width, false, false), before);
            }
            for width in [430., 734.] {
                assert!(!docks(width));
                let before = shown(width, false, false);
                assert_eq!((before.files, before.results), (open(Sheet), Closed));
                assert_eq!(before.full, files && full);
                for results in [false, true] {
                    let find = shown(width, true, results);
                    assert_eq!(find.files, Closed);
                    assert_eq!(find.results, if results { Sheet } else { Closed });
                    assert!(!find.full);
                    assert_eq!(find.editor.width(), width);
                }
                assert_eq!(shown(width, false, false), before);
            }
        }
    }
}

#[test]
fn dragging_a_constrained_splitter_keeps_the_saved_width_until_the_edge_moves() {
    let resize = Resize {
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
