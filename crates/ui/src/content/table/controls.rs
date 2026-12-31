//! Table controls retain presentation state. Each event borrows the window's live sessions.
use crate::{Host, Palette};
mod edit;
mod gesture;
mod history;
mod interaction;
mod pointer;
mod stage;
mod structure;
pub(crate) use history::Rebuild;
use history::{Command, Frame, MoveGuard};

use crate::{
    content::table::{
        Area, Motion, Renderer,
        tools::{Event, FileAvailability, Placement, Target, Toolbar, items},
    },
    field::{self, TextField, search},
};
use TableTool::*;
use gpui::{
    Context, Div, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, ScrollEvent, Window,
    prelude::*, px,
};
use gpui::{Entity, FocusHandle, ScrollHandle, div};
use pell_design::table::Bounds;
use pell_design::table::Movement;
use pell_views::presentation::{
    field::Field,
    table_tools::{Change, Choices, TableTool},
};
use pell_views::{
    operations::{FileCommand, FileScope},
    presentation::{Content, Control},
    surface::{
        SurfaceKey,
        table::{GridState, TablePane},
    },
    tool::Tool,
    window::{Screen, WindowSessions},
};

pub(crate) struct Scene {
    cell: Option<edit::CellInput>,
    settling: Option<edit::Landing>,
    reset_sort: FocusHandle,
    last_cell: Option<(usize, usize)>,
    moves: MoveGuard,
    warning: Option<gesture::Warning>,
    structure: structure::Structure,
    motion: Motion,
    index: pell_views::surface::table::IndexKey,
    renderer: Renderer,
    stage: Option<Box<stage::Stage>>,
    desktop: Option<(
        gpui::Pixels,
        pell_design::placement::LowerLayout,
        FileAvailability,
    )>,
    _preview_mount: std::sync::Arc<()>,
    choices: Choices,
    open: Option<TableTool>,
    choosing: bool,
    scroll: ScrollHandle,
    panel_scroll: ScrollHandle,
    focus: Vec<(Target, FocusHandle)>,
    input: Entity<TextField>,
}

pub(crate) fn grid(sessions: &mut WindowSessions) -> Option<GridState<'_, &mut TablePane>> {
    sessions.active_table_mut()
}

fn active_editor(sessions: &WindowSessions) -> bool {
    history::table_key(sessions).is_some_and(|key| sessions.table_edit_authority(key).is_ok())
}

fn scan_numbers(live: &mut GridState<'_, &mut TablePane>, cx: &mut Context<Host>) {
    if let Some(scan) = live.start_numeric_scan() {
        let job = cx.background_spawn(async move { scan.run().map(|()| scan) });
        cx.spawn(async move |host, cx| {
            if let Ok(scan) = job.await {
                let _ = host.update(cx, |host, cx| {
                    if grid(&mut host.sessions).is_some_and(|g| g.owns_scan(&scan)) {
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

fn history(sessions: &WindowSessions) -> Option<[Control; 2]> {
    let Screen::Example(p) = sessions.active()? else {
        return Some([Tool::Undo, Tool::Redo].map(|tool| Control {
            id: (tool.label(), 0),
            label: tool.label(),
            tool: Some(tool),
            state: pell_views::presentation::State::Normal,
            activation: None,
        }));
    };
    let view = p.present();
    let Content::Source { redo, .. } = view.content else {
        return None;
    };
    let mut actions = [view.undo, redo];
    if history::table_key(sessions).is_none_or(|key| sessions.table_history_authority(key).is_err())
    {
        for action in &mut actions {
            action.activation = None;
        }
    }
    Some(actions)
}

// The field consumes Escape and Enter before the table's key handler can
// restore keyboard cues. Only its committed dismissal events return focus.
fn dismiss_filter(
    event: &field::Event,
    open: Option<TableTool>,
    tab_navigation: &mut bool,
) -> bool {
    if open == Some(Filter) && matches!(event, field::Event::Escape | field::Event::Submit(_)) {
        *tab_navigation = true;
        return true;
    }
    false
}

impl Scene {
    fn filter(value: &str, window: &mut Window, cx: &mut Context<Host>) -> Entity<TextField> {
        let input = cx.new(|cx| {
            search::input(
                Field::new(value, pell_views::presentation::field::MAX_BYTES)
                    .expect("bounded table filter"),
                window,
                cx,
            )
        });
        cx.subscribe_in(&input, window, |host, emitter, event, window, cx| {
            if host.table_blocked() {
                return;
            }
            let Some(scene) = host.table.as_mut().filter(|scene| &scene.input == emitter) else {
                return;
            };
            if scene.open != Some(Filter) {
                return;
            }
            if let field::Event::Change(value) = event {
                scene.choices.contains.clone_from(value);
                scene.submit(&mut host.sessions, cx);
                cx.notify();
            } else if dismiss_filter(event, scene.open, &mut host.tab_navigation) {
                scene.close(window, cx);
                cx.notify();
            }
        })
        .detach();
        input
    }

    pub(crate) fn new(
        sessions: &mut WindowSessions,
        files: FileAvailability,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) -> Option<Self> {
        let history = history(sessions)?;
        let mut grid = grid(sessions)?;
        let choices = Choices::new(&grid);
        let input = Self::filter(&choices.contains, window, cx);
        let mut focus = Vec::new();
        for item in items(&grid, 0, &history, files).ok()? {
            focus.push((item.target, cx.focus_handle().tab_stop(true)));
        }
        for i in 0..grid.index().columns() {
            focus.push((Target::Pin(i), cx.focus_handle()));
            focus.push((Target::Option(i), cx.focus_handle()));
        }
        focus.push((Target::RowNumbers, cx.focus_handle()));
        focus.push((Target::Column, cx.focus_handle()));
        focus.push((Target::Clear, cx.focus_handle()));
        focus.push((Target::Input, input.read(cx).focus().clone()));
        Some(Self {
            choices,
            cell: None,
            settling: None,
            reset_sort: cx.focus_handle().tab_stop(true),
            last_cell: None,
            open: None,
            choosing: false,
            scroll: ScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            focus,
            input,
            moves: MoveGuard::default(),
            warning: None,
            structure: Default::default(),
            motion: Motion::default(),
            index: grid.index_key(),
            renderer: Renderer::default(),
            stage: None,
            desktop: None,
            _preview_mount: grid.mount_preview(),
        })
    }
}

fn movement(key: &Keystroke, focused: bool) -> Option<Movement> {
    if !focused || key.modifiers.alt {
        return None;
    }
    let far = key.modifiers.platform || key.modifiers.control;
    Some(match (key.key.as_str(), far) {
        ("left", false) => Movement::Left,
        ("right", false) => Movement::Right,
        ("up", false) => Movement::Up,
        ("down", false) => Movement::Down,
        ("left", true) | ("home", false) => Movement::FirstColumn,
        ("right", true) | ("end", false) => Movement::LastColumn,
        ("up", true) => Movement::FirstRow,
        ("down", true) => Movement::LastRow,
        ("home", true) => Movement::FirstCell,
        ("end", true) => Movement::LastCell,
        ("pageup", _) => Movement::PageUp,
        ("pagedown", _) => Movement::PageDown,
        _ => return None,
    })
}

fn file_availability(
    sessions: &WindowSessions,
    scope: FileScope,
    available: bool,
) -> FileAvailability {
    let source = sessions.file_source();
    let target = source.target(scope);
    let allows = |cmd| {
        available
            && !sessions.opening()
            && matches!(scope, FileScope::Background | FileScope::Panel(_, None))
            && target.allows(cmd, source, scope)
    };
    FileAvailability {
        save: allows(FileCommand::Save),
        save_as: allows(FileCommand::SaveAs),
    }
}

fn table_progress(label: &'static str, blocked: bool) -> gpui::Stateful<Div> {
    let progress = div().id("table-progress").child(label);
    if blocked {
        progress
            .role(gpui::Role::Group)
            .a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
    } else {
        progress.role(gpui::Role::Status).aria_label(label)
    }
}

impl Host {
    fn table_files(&self) -> FileAvailability {
        self.table_file_buttons(!self.table_blocked() && self.file_scope() == FileScope::Background)
    }

    fn table_file_buttons(&self, available: bool) -> FileAvailability {
        file_availability(
            &self.sessions,
            self.file_scope(),
            available && self.files.is_some() && !self.file_in_flight(),
        )
    }

    /// Fade only the last desktop toolbar. Never reconcile, move focus or
    /// render the document a second time during the style transition.
    pub(crate) fn style_tools_backdrop(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = self.document_pane(window);
        let root = div().absolute().inset_0();
        let Some(scene) = self.table.as_ref() else {
            return root;
        };
        let Some((top, lower, files)) = scene.desktop else {
            return root;
        };
        let Some(placement) = Placement::in_frame(
            pane.width(),
            (window.viewport_size().height - top).as_f32(),
            lower,
        ) else {
            return root;
        };
        let Some(history) = history(&self.sessions) else {
            return root;
        };
        let Some(live) = grid(&mut self.sessions).filter(|live| live.index_key() == scene.index)
        else {
            return root;
        };
        let bar = Toolbar {
            layer: Default::default(),
            passive: true,
            grid: &live,
            history: &history,
            files,
            choices: &scene.choices,
            pins: scene.renderer.pins(),
            open: None,
            choosing: false,
            hint: None,
            tooltips: false,
            input: &scene.input,
            scroll: &scene.scroll,
            panel_scroll: &scene.panel_scroll,
            focus: &scene.focus,
            keyboard: false,
            p,
            dispatch: |_: &mut Host, _: Event, _: &mut Window, _: &mut Context<Host>| {},
            top: top.as_f32(),
            left: pane.start,
        }
        .render(placement, window, cx);
        root.left(px(pane.start)).top(top).child(bar)
    }

    pub(crate) fn grid_find_hit(
        &self,
        window: &Window,
    ) -> Option<pell_design::placement::browser::Area> {
        let scene = self.table.as_ref()?;
        let (top, ..) = scene.desktop.as_ref()?;
        let key = self.table_surface()?;
        let grid = self.sessions.active()?.table(key.open)?;
        let cell = super::selected(&grid)?;
        let layout = scene.renderer.painted_layout(&grid, key)?;
        let x = layout.column(cell.column)?;
        let y = layout.row(cell.row)?;
        Some(pell_design::placement::browser::Area {
            left: self.document_pane(window).start + x.start,
            top: top.as_f32() + y.start,
            width: x.end - x.start,
            height: y.end - y.start,
        })
    }

    pub(crate) fn find_grid_busy(&self) -> bool {
        self.table.as_ref().is_some_and(|scene| {
            scene.cell.is_some()
                || scene.moves.pending
                || scene.moves.held.is_some()
                || scene.structure.busy()
                || scene.structure.press.is_some()
        })
    }

    pub(crate) fn retire_grid_gestures(&mut self) {
        if let Some(scene) = self.table.as_mut() {
            scene.structure.clip = None;
            scene.moves.cancel(&mut self.sessions);
            scene.cancel_resize(&mut self.sessions);
            scene.motion.reset();
        }
    }

    #[cfg(feature = "native-checks")]
    pub(crate) fn check_find_gestures(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        step: impl FnOnce(&mut Host, &mut Window, &mut Context<Host>),
    ) {
        use std::sync::Arc;
        let actions = history(&self.sessions).expect("history");
        let (frame, point) = {
            let g = grid(&mut self.sessions).expect("mounted table");
            assert_eq!(g.selected, Some((1, 2)));
            let frame = Frame::new(&g, &actions);
            let scene = self.table.as_ref().expect("scene");
            let layout = scene.renderer.hit_layout(&g, frame.key).expect("painted");
            let point = (
                layout.gutter().end,
                layout.heading().start - 8. * layout.zoom(),
            );
            (frame, point)
        };
        let down = MouseDownEvent {
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        assert!(self.perimeter_press(frame, point, &down, window, cx));
        let scene = self.table.as_mut().expect("scene");
        assert!(matches!(
            scene.structure.press,
            Some((_, structure::Edge::Column(0), _, _))
        ));
        // The completion path rechecks this weak ticket immediately before
        // applying a paste. No native clipboard access is needed here.
        let token = Arc::new(());
        let paste = Arc::downgrade(&token);
        scene.structure.clip = Some(token);
        step(self, window, cx);
        assert!(
            frame.current(&self.sessions),
            "same cell, generation and content"
        );
        assert!(paste.upgrade().is_none());
        assert!(!self.perimeter_release(point, true, window, cx));
        assert!(!self.table_holds_focus());
        assert_eq!(
            history(&self.sessions)
                .expect("after")
                .map(|a| a.activation.is_some()),
            actions.map(|a| a.activation.is_some())
        );
        self.table
            .as_mut()
            .expect("scene")
            .arm(&mut self.sessions, window, cx);
    }

    pub(crate) fn desktop_grid(
        &mut self,
        p: Palette,
        top: gpui::Pixels,
        lower: pell_design::placement::LowerLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = self.document_pane(window);
        let origin = gpui::point(px(pane.start), top);
        let root = div()
            .absolute()
            .left(origin.x)
            .top(top)
            .bottom_0()
            .w(px(pane.width()))
            .overflow_hidden();
        // Only paint may use the panel's eligibility. Live controls require background scope.
        let blocked = self.table_blocked();
        let files = if blocked {
            self.table_file_buttons(true)
        } else {
            self.table_files()
        };
        let Some((body, key)) = self.table_pane(p, top, Some(lower), files, window, cx) else {
            return root.child(
                table_progress(self.rebuild.label(), blocked)
                    .when(!blocked, |el| el.track_focus(&self.grid_focus)),
            );
        };
        if !blocked && let Some(scene) = self.table.as_mut() {
            scene.desktop = Some((top, lower, files));
        }
        let root = root.child(body);
        if blocked {
            return root;
        }
        root.on_scroll(cx.listener(move |host, event: &ScrollEvent, window, cx| {
            host.scroll_table(key, window, event, cx);
        }))
    }

    pub(crate) fn table_pane(
        &mut self,
        p: Palette,
        top: gpui::Pixels,
        lower: Option<pell_design::placement::LowerLayout>,
        files: FileAvailability,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Div, SurfaceKey)> {
        let size = window.viewport_size();
        let left = if lower.is_some() {
            px(self.document_pane(window).start)
        } else {
            px(0.)
        };
        let passive = self.table_blocked();
        let backdrop = (passive && lower.is_none())
            || self.dialog.is_some()
            || self.file_lifecycle.review().is_some()
            || self.sheet_open();
        let find = (!passive && !self.find_blocked() && !self.cell_composing(cx))
            .then(|| self.tabs.table_find(&self.sessions, cx))
            .flatten();
        let scene = self.table.as_mut()?;
        scene.reconcile_structure(&mut self.sessions, passive, window, cx);
        scene.motion.reduced = cx.reduce_motion() || pell_platform::reduced_motion();
        if passive
            || (scene.moves.held.is_some()
                && (!window.is_window_active() || !self.grid_focus.is_focused(window)))
        {
            scene.moves.cancel(&mut self.sessions);
            scene.motion.reset();
        } else {
            scene.tick(&mut self.sessions);
        }
        let movable = active_editor(&self.sessions);
        scene.reconcile_edit_access(&self.sessions, movable);
        if !movable {
            scene.retire_armed(&self.grid_focus, !passive, window, cx);
        }
        // Whole rows and restored ranges need the same native input client
        // as a direct cell click. Do not steal focus from an active gesture.
        if movable
            && !passive
            && window.is_window_active()
            && self.grid_focus.is_focused(window)
            && scene.cell.is_none()
            && scene.moves.held.is_none()
            && !scene.moves.pending
            && !scene.structure.busy()
            && scene.structure.clip.is_none()
            && grid(&mut self.sessions).is_some_and(|g| g.selection_count() > 1)
        {
            scene.arm(&mut self.sessions, window, cx);
        }
        let focused = scene.focused(window);
        let history = history(&self.sessions)?;
        let mut live = grid(&mut self.sessions)?;
        let frame = Frame::new(&live, &history);
        let key = frame.key;
        let height = (size.height - top).as_f32().max(0.);
        let width = (size.width - left).as_f32();
        let placement = match lower {
            Some(lower) => Placement::in_frame(width, height, lower),
            None => Placement::new(&live, width, height, window),
        };
        let usable = placement.as_ref().map_or(
            Bounds {
                left: 0.,
                top: 0.,
                right: width,
                bottom: height,
            },
            |p| p.layout.usable,
        );
        let previous_pins = scene.renderer.pins().0;
        if scene
            .cell
            .as_ref()
            .is_some_and(|cell| !cell.input.read(cx).armed())
        {
            scene.motion.pointer = None;
            if live.selection_count() > 1
                && let Some(anchor) = super::selected(&live)
                && scene
                    .renderer
                    .painted_layout(&live, frame.key)
                    .is_some_and(|l| {
                        l.column(anchor.column).is_none() || l.row(anchor.row).is_none()
                    })
            {
                live.reveal_selected();
            }
        }
        let motion = &mut scene.motion;
        motion.glass.reset();
        if !passive
            && (motion.preview.is_some() || motion.landing.is_some())
            && let Some(materials) = &self.materials
        {
            motion.glass.enable(materials, cx);
        }
        scan_numbers(&mut live, cx);
        scene.motion.sort_stale = live.sort_stale();
        let table = scene.renderer.render(
            &mut live,
            Area {
                width,
                height,
                usable,
                motion: &mut scene.motion,
                passive,
                movable,
            },
            super::Interaction {
                exclusion: self.tabs.table_find_cover().map(|panel| Bounds {
                    left: panel.left - left.as_f32(),
                    top: panel.top - top.as_f32(),
                    right: panel.right() - left.as_f32(),
                    bottom: panel.bottom() - top.as_f32(),
                }),
                focused: !passive && (self.grid_focus.is_focused(window) || scene.cell.is_some()),
                find,
            },
            p,
            window,
            &self.local.layer,
        );
        let tools = placement.filter(|_| !backdrop).map(|placement| {
            let (hint, tooltips) = scene.moves.hints(
                scene.open,
                focused.filter(|_| self.tab_navigation),
                window.last_input_was_keyboard(),
            );
            Toolbar {
                layer: self.local.layer.clone(),
                passive,
                grid: &live,
                history: &history,
                files,
                choices: &scene.choices,
                pins: scene.renderer.pins(),
                open: scene.open,
                choosing: scene.choosing,
                hint,
                tooltips,
                input: &scene.input,
                scroll: &scene.scroll,
                panel_scroll: &scene.panel_scroll,
                focus: &scene.focus,
                keyboard: self.tab_navigation,
                p,
                dispatch: move |host: &mut Host,
                                event,
                                window: &mut Window,
                                cx: &mut Context<Host>| {
                    host.table_event(frame, event, window, cx)
                },
                top: top.as_f32(),
                left: left.as_f32(),
            }
            .render(placement, window, cx)
        });
        if passive {
            let table = table.a11y_synthetic_children(|builder| builder.parent_node().set_hidden());
            return Some((
                div()
                    .relative()
                    .size_full()
                    .child(table)
                    .when(self.local.layer.enabled(), |d| {
                        d.child(self.local.layer.end_base())
                    })
                    .children(tools),
                key,
            ));
        }
        let context_menu = move |host: &mut Host,
                                 event: &MouseDownEvent,
                                 w: &mut Window,
                                 cx: &mut Context<Host>| {
            host.structure_menu(
                frame,
                Some((
                    (event.position.x - left).as_f32(),
                    (event.position.y - top).as_f32(),
                )),
                w,
                cx,
            );
            cx.stop_propagation();
        };
        let reset = (!passive)
            .then(|| scene.reset_button(&live, frame, p, cx))
            .flatten();
        let press = move |host: &mut Host,
                          event: &MouseDownEvent,
                          window: &mut Window,
                          cx: &mut Context<Host>| {
            if host.table_blocked() || !frame.current(&host.sessions) {
                return;
            }
            if window.viewport_size() != size
                || !window.is_window_active()
                || host
                    .table
                    .as_ref()
                    .is_none_or(|s| s.input.read(cx).composing())
            {
                return;
            }
            if super::secondary_press(event) {
                context_menu(host, event, window, cx);
                return;
            }
            if host.perimeter_press(
                frame,
                (
                    (event.position.x - left).as_f32(),
                    (event.position.y - top).as_f32(),
                ),
                event,
                window,
                cx,
            ) {
                cx.stop_propagation();
                return;
            }
            if host.finish_for_press(
                frame,
                (event.position.x - left).as_f32(),
                (event.position.y - top).as_f32(),
                window,
                cx,
            ) {
                cx.stop_propagation();
                return;
            }
            let Some(scene) = &mut host.table else { return };
            if let Some(mut g) = grid(&mut host.sessions)
                && g.index().state() == super::TableState::Complete
                && let Some(l) = scene.renderer.hit_layout(&g, key)
                && let Some(col) = super::paint::sort_target(
                    &l,
                    (event.position.x - left).as_f32(),
                    (event.position.y - top).as_f32(),
                )
            {
                if let Ok(work) = scene.choices.cycle_sort(&mut g, col) {
                    interaction::run(&mut g, work, cx);
                    scene.close(window, cx);
                    scene.motion.reset();
                    window.focus(&host.grid_focus, cx);
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
            if scene.press(
                &mut host.sessions,
                key,
                (
                    (event.position.x - left).as_f32(),
                    (event.position.y - top).as_f32(),
                ),
                gesture::mode(event.modifiers),
                window.last_input_was_touch(),
            ) {
                window.focus(&host.grid_focus, cx);
                cx.notify();
                cx.stop_propagation();
            }
        };
        let armed = scene
            .cell
            .as_ref()
            .is_some_and(|cell| cell.input.read(cx).armed());
        let editor = scene.editor(&live, p, cx).map(|d| {
            // The expanded editor can cover other records. Only the invisible
            // armed field may forward a context click to the grid hit test.
            d.when_else(
                armed,
                |d| {
                    d.on_mouse_down(MouseButton::Right, cx.listener(context_menu))
                        .capture_any_mouse_down(cx.listener(move |host, event, window, cx| {
                            if (gesture::intercept(event)
                                || (cfg!(target_os = "macos")
                                    && event.button == MouseButton::Left
                                    && event.modifiers.control))
                                && host
                                    .table
                                    .as_ref()
                                    .and_then(|s| s.cell.as_ref())
                                    .is_some_and(|cell| {
                                        cell.input.read(cx).armed()
                                            && !cell.input.read(cx).composing()
                                    })
                            {
                                press(host, event, window, cx);
                            }
                        }))
                },
                |d| d.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
            )
        });
        let overlay = scene.structure_overlay(&live, (width, height), p, &self.local.layer, cx);
        let table = table
            .on_mouse_down(MouseButton::Right, cx.listener(context_menu))
            .track_focus(&self.grid_focus)
            .on_mouse_move(
                cx.listener(move |host, event: &gpui::MouseMoveEvent, window, cx| {
                    let point = (
                        (event.position.x - left).as_f32(),
                        (event.position.y - top).as_f32(),
                    );
                    host.table_hover(
                        key,
                        width,
                        (!window.last_input_was_touch()).then_some(point),
                        cx,
                    );
                }),
            )
            .on_hover(cx.listener(move |host, over: &bool, _, cx| {
                if !*over {
                    host.table_hover(key, width, None, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(press))
            .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                if host.table_blocked() {
                    return;
                }
                let focused = host.grid_focus.is_focused(window);
                if focused && let Some(command) = history::command(&event.keystroke) {
                    host.table_command(frame, command, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let Some(direction) = movement(&event.keystroke, focused) else {
                    return;
                };
                let Some(scene) = &mut host.table else { return };
                let Some(mut grid) = grid(&mut host.sessions) else {
                    return;
                };
                if grid.selected.is_none() {
                    let first = scene
                        .renderer
                        .hit_layout(&grid, key)
                        .and_then(|l| grid.file_record(l.rows().start))
                        .map(|r| (r, 0));
                    let last = scene.last_cell.take().filter(|&(record, column)| {
                        grid.display_row(record).is_some() && column < grid.index().columns()
                    });
                    grid.set_selected(last.or(first));
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if scene.renderer.navigate(&mut grid, key, direction) {
                    scene.moves.cancel(&mut host.sessions);
                    scene.motion.reset();
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        if previous_pins != scene.renderer.pins().0 && matches!(focused, Some(Target::Pin(_))) {
            scene.focus(Target::Pin(scene.renderer.pins().0), window, cx);
        }
        let pane = div()
            .relative()
            .w_full()
            .h(px(height))
            .child(table)
            .child(pointer::listen(top, left, cx))
            .capture_any_mouse_down(cx.listener(|host, _, _, _| host.interrupt_find()))
            .children(editor.map(|d| {
                d.when(!armed && self.local.layer.enabled(), |d| {
                    d.child(super::paint::missing(&self.local.layer))
                })
            }))
            .children(reset.map(|d| {
                d.when(self.local.layer.enabled(), |d| {
                    d.child(super::paint::missing(&self.local.layer))
                })
            }))
            .when(self.local.layer.enabled(), |d| {
                d.child(self.local.layer.end_base())
            })
            .capture_key_down(cx.listener(move |host, event, window, cx| {
                host.interrupt_find();
                // Never send grid shortcuts to the document while a live
                // draft is regaining focus after a panel closes.
                if host.grid_focus.is_focused(window)
                    && !host.table_blocked()
                    && let Some(input) = host.table_cell_input()
                    && !input.read(cx).armed()
                    && crate::new_note::file_shortcut(event).is_none()
                {
                    let focus = input.read(cx).focus().clone();
                    host.focus_control(&focus, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if !host.structure_key(frame, event, window, cx)
                    && !host.range_key(frame, event, window, cx)
                {
                    host.cell_key(frame, event, window, cx)
                }
            }))
            .children(tools)
            .children(overlay)
            .children(scene.warning.as_ref().and_then(|w| w.render(&live, p)))
            .on_key_down(cx.listener(move |host, event, window, cx| {
                host.table_key(frame, files, event, window, cx)
            }));
        Some((pane, key))
    }

    fn table_hover(
        &mut self,
        key: SurfaceKey,
        width: f32,
        point: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() {
            return;
        }
        let Some(scene) = &mut self.table else { return };
        let editable = self.sessions.table_edit_authority(key).is_ok();
        let Some(live) = grid(&mut self.sessions) else {
            return;
        };
        let layout = scene.renderer.painted_layout(&live, key);
        let changed = scene
            .structure
            .hover(layout.as_ref(), point, editable, live.display_rows());
        let point = if scene.structure.busy() { None } else { point };
        if scene.motion.update_pointer(layout.as_ref(), width, point) || changed {
            cx.notify();
        }
    }

    pub(crate) fn scroll_table(
        &mut self,
        key: SurfaceKey,
        window: &mut Window,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() {
            return;
        }
        if self.commit_table_input(window, cx) {
            return;
        }
        let Some(scene) = &mut self.table else { return };
        if scene.moves.held.is_some() || scene.structure.busy() {
            return;
        }
        scene.structure.clear();
        let delta = event.delta.pixel_delta(px(scene.renderer.row_height()));
        let (x, y) = if event.modifiers.shift && delta.x == px(0.) {
            (-delta.y.as_f32(), 0.)
        } else {
            (-delta.x.as_f32(), -delta.y.as_f32())
        };
        let Some(mut grid) = grid(&mut self.sessions) else {
            return;
        };
        if scene.renderer.scroll(&mut grid, key, x, y) {
            scene.motion.pointer = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_table_only_announces_progress_when_exposed() {
        use gpui::{Element, Role};
        for label in [
            pell_views::commands::LOADING,
            pell_views::commands::UNAVAILABLE,
        ] {
            for (blocked, role) in [(false, Role::Status), (true, Role::Group)] {
                let progress = table_progress(label, blocked);
                assert_eq!(progress.a11y_role(), Some(role));
                let mut node = gpui::accesskit::Node::new(role);
                progress.write_a11y_info(&mut node);
                assert_eq!(node.label(), (!blocked).then_some(label));
            }
        }
    }

    #[test]
    fn pointer_opened_filter_restores_keyboard_cues_on_escape_and_enter() {
        for event in [field::Event::Escape, field::Event::Submit("Clay".into())] {
            let mut keyboard = false;
            assert!(!dismiss_filter(&event, Some(Pins), &mut keyboard));
            assert!(!keyboard);
            assert!(dismiss_filter(&event, Some(Filter), &mut keyboard));
            assert!(keyboard);
        }
        let mut keyboard = false;
        let edit = field::Event::Change("Clay".into());
        assert!(!dismiss_filter(&edit, Some(Filter), &mut keyboard));
        assert!(!keyboard);
    }

    #[test]
    fn desktop_table_file_buttons_require_the_current_file_target() {
        let sample = pell_views::presentation::gallery_table::small_session();
        let gallery = file_availability(&sample, FileScope::Background, false);
        assert!(!gallery.save && !gallery.save_as);
        let copy = file_availability(&sample, FileScope::Background, true);
        assert!(!copy.save && copy.save_as);
        let inspection = WindowSessions::new(Screen::Inspection(
            pell_views::presentation::Inspection::new(|_| unreachable!()),
        ));
        let reader = file_availability(&inspection, FileScope::Background, true);
        assert!(!reader.save && !reader.save_as);
    }

    #[test]
    fn file_panel_preserves_save_ink_without_authorizing_the_background_target() {
        use pell_views::{operations::FileLifecycle, presentation::files::Files};
        use std::{fs, io::Write};

        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temp directory")
            .join(format!("pell-table-panel-{}.csv", std::process::id()));
        let mut file = fs::File::create_new(&path).expect("new file");
        file.write_all(b"a,b\n1,2\n").expect("sample");
        drop(file);
        let opened = Files::native(&[]).open(path.clone());
        fs::remove_file(path).expect("remove sample");
        let sessions = WindowSessions::new(opened.expect("open saved file").into());
        let mut flow = FileLifecycle::default();
        let source = sessions.file_source();
        let background = source.target(flow.scope());
        let check_ink = |scope| {
            let buttons = file_availability(&sessions, scope, true);
            assert!(buttons.save && buttons.save_as);
        };
        check_ink(flow.scope());
        flow.open_menu();
        assert!(matches!(flow.scope(), FileScope::Panel(_, None)));
        check_ink(flow.scope());
        for command in [FileCommand::Save, FileCommand::SaveAs] {
            assert!(!background.allows(command, source, flow.scope()));
        }
        let blocked = file_availability(&sessions, flow.scope(), false);
        assert!(!blocked.save && !blocked.save_as);
        flow.dismiss();
        assert!(flow.scope() == FileScope::Background);
        check_ink(flow.scope());
    }

    #[test]
    fn only_grid_keys_move_selection() {
        for (name, plain, far) in [
            ("left", Movement::Left, Movement::FirstColumn),
            ("right", Movement::Right, Movement::LastColumn),
            ("up", Movement::Up, Movement::FirstRow),
            ("down", Movement::Down, Movement::LastRow),
            ("home", Movement::FirstColumn, Movement::FirstCell),
            ("end", Movement::LastColumn, Movement::LastCell),
            ("pageup", Movement::PageUp, Movement::PageUp),
            ("pagedown", Movement::PageDown, Movement::PageDown),
        ] {
            let mut key = Keystroke::parse(name).expect("navigation key");
            assert_eq!(movement(&key, true), Some(plain));
            assert_eq!(movement(&key, false), None);
            key.modifiers.control = true;
            assert_eq!(movement(&key, true), Some(far));
            key.modifiers.control = false;
            key.modifiers.platform = true;
            assert_eq!(movement(&key, true), Some(far));
            assert_eq!(movement(&key, false), None);
            key.modifiers.platform = false;
            key.modifiers.alt = true;
            assert_eq!(movement(&key, true), None);
        }
    }
}
