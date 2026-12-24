//! Table controls retain presentation state. Each event borrows the window's live sessions.
use crate::{Host, Palette};
mod history;
mod interaction;
mod pointer;
pub(crate) use history::Rebuild;
use history::{Command, Frame, MoveGuard};

use crate::{
    content::table::{
        Area, Motion, Renderer,
        tools::{DIRECTIONS, Event, FileAvailability, Placement, Target, Toolbar, items},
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
    presentation::{Content, Control},
    surface::{
        SurfaceKey,
        table::{GridState, TablePane},
    },
    tool::Tool,
    window::{Screen, WindowSessions},
};

pub(crate) struct Scene {
    moves: MoveGuard,
    motion: Motion,
    index: pell_views::surface::table::IndexKey,
    ordering: bool,
    queued: Option<pell_views::surface::table::OrderWork>,
    renderer: Renderer,
    choices: Choices,
    reveal: bool,
    open: Option<TableTool>,
    choosing: bool,
    scroll: ScrollHandle,
    focus: Vec<(Target, FocusHandle)>,
    input: Entity<TextField>,
}

pub(crate) fn grid(sessions: &mut WindowSessions) -> Option<GridState<'_, &mut TablePane>> {
    let open = sessions.active_id()?;
    match sessions.active_mut()? {
        Screen::Example(p) => p.table_mut(open),
        Screen::Inspection(i) => i.table_mut(open),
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
    Some([view.undo, redo])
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
        let grid = grid(sessions)?;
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
        for i in 0..DIRECTIONS.len() {
            focus.push((Target::Order(i), cx.focus_handle()));
        }
        focus.push((Target::Column, cx.focus_handle()));
        focus.push((Target::Clear, cx.focus_handle()));
        focus.push((Target::Input, input.read(cx).focus().clone()));
        Some(Self {
            choices,
            reveal: false,
            open: None,
            choosing: false,
            scroll: ScrollHandle::new(),
            focus,
            input,
            moves: MoveGuard::default(),
            motion: Motion::default(),
            index: grid.index_key(),
            ordering: false,
            queued: None,
            renderer: Renderer::default(),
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

fn file_availability(sessions: &WindowSessions, available: bool) -> FileAvailability {
    use pell_views::operations::{FileCommand, FileScope};
    let scope = FileScope::Background;
    let allows = |cmd| {
        available
            && !sessions.opening()
            && sessions
                .file_source()
                .target(scope)
                .allows(cmd, sessions.file_source(), scope)
    };
    FileAvailability {
        save: allows(FileCommand::Save),
        save_as: allows(FileCommand::SaveAs),
    }
}

impl Host {
    fn table_files(&self) -> FileAvailability {
        file_availability(
            &self.sessions,
            self.files.is_some()
                && !self.table_blocked()
                && !self.file_in_flight()
                && self.file_scope() == pell_views::operations::FileScope::Background,
        )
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
        let Some((body, key)) =
            self.table_pane(p, top, Some(lower), self.table_files(), window, cx)
        else {
            let label = self.rebuild.label();
            return root.child(
                div()
                    .id("table-progress")
                    .when(!self.table_blocked(), |el| el.track_focus(&self.grid_focus))
                    .role(gpui::Role::Status)
                    .child(label),
            );
        };
        let root = root.child(body);
        if self.table_blocked() {
            return root;
        }
        root.on_scroll(cx.listener(move |host, event: &ScrollEvent, _, cx| {
            host.scroll_table(key, origin, event, cx);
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
        let scene = self.table.as_mut()?;
        scene.motion.reduced = cx.reduce_motion() || pell_platform::reduced_motion();
        if passive {
            scene.moves.cancel(&mut self.sessions);
            scene.motion.reset();
        } else {
            scene.tick(&mut self.sessions);
        }
        let movable = matches!(self.sessions.active(), Some(Screen::Example(_)));
        let focused = scene.focused(window);
        let history = history(&self.sessions)?;
        let mut live = grid(&mut self.sessions)?;
        let frame = Frame::new(&live, &history);
        let key = frame.key;
        let height = (size.height - top).as_f32().max(0.);
        let width = (size.width - left).as_f32();
        let mut placement = Placement::new(&live, width, height, window);
        if let (Some(placement), Some(lower)) = (&mut placement, lower) {
            placement.layout.place_in_frame(lower, height);
        }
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
            !passive && std::mem::take(&mut scene.reveal),
            !passive && self.grid_focus.is_focused(window),
            p,
            window,
        );
        if passive {
            let table = table.a11y_synthetic_children(|builder| builder.parent_node().set_hidden());
            return Some((div().relative().size_full().child(table), key));
        }
        let table = table
            .track_focus(&self.grid_focus)
            .on_mouse_move(
                cx.listener(move |host, event: &gpui::MouseMoveEvent, _, cx| {
                    if let Some(scene) = &mut host.table {
                        let point = (
                            (event.position.x - left).as_f32(),
                            (event.position.y - top).as_f32(),
                        );
                        if scene.motion.pointer != Some(point) {
                            scene.motion.pointer = Some(point);
                            cx.notify();
                        }
                    }
                }),
            )
            .on_hover(cx.listener(|host, over: &bool, _, cx| {
                if !*over && let Some(scene) = &mut host.table {
                    scene.motion.pointer = None;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |host, event: &MouseDownEvent, window, cx| {
                    if host.table_blocked() || !frame.current(&host.sessions) {
                        return;
                    }
                    let Some(scene) = &mut host.table else { return };
                    if window.viewport_size() == size
                        && window.is_window_active()
                        && !scene.input.read(cx).composing()
                        && scene.press(
                            &mut host.sessions,
                            key,
                            (event.position.x - left).as_f32(),
                            (event.position.y - top).as_f32(),
                        )
                    {
                        window.focus(&host.grid_focus, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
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
                if scene.renderer.navigate(&mut grid, key, direction) {
                    scene.moves.cancel(&mut host.sessions);
                    scene.motion.reset();
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        let tools = placement.map(|placement| {
            let (hint, tooltips) = scene.moves.hints(
                scene.open,
                focused.filter(|_| self.tab_navigation),
                window.last_input_was_keyboard(),
            );
            Toolbar {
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
        if previous_pins != scene.renderer.pins().0 && matches!(focused, Some(Target::Pin(_))) {
            scene.focus(Target::Pin(scene.renderer.pins().0), window, cx);
        }
        let pane = div()
            .relative()
            .w_full()
            .h(px(height))
            .child(table)
            .child(pointer::listen(top, left, cx))
            .children(tools)
            .on_key_down(cx.listener(move |host, event, window, cx| {
                host.table_key(frame, files, event, window, cx)
            }));
        Some((pane, key))
    }

    pub(crate) fn scroll_table(
        &mut self,
        key: SurfaceKey,
        origin: gpui::Point<gpui::Pixels>,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() {
            return;
        }
        let (left, top) = (origin.x, origin.y);
        let Some(scene) = &mut self.table else { return };
        if scene.moves.held.is_some() {
            return;
        }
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
            scene.motion.pointer = Some((
                (event.position.x - left).as_f32(),
                (event.position.y - top).as_f32(),
            ));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_opened_filter_restores_keyboard_cues_on_escape_and_enter() {
        for event in [field::Event::Escape, field::Event::Submit("Clay".into())] {
            let mut keyboard = false;
            assert!(!dismiss_filter(&event, Some(Sort), &mut keyboard));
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
        let gallery = file_availability(&sample, false);
        assert!(!gallery.save && !gallery.save_as);
        let copy = file_availability(&sample, true);
        assert!(!copy.save && copy.save_as);
        let inspection = WindowSessions::new(Screen::Inspection(
            pell_views::presentation::Inspection::new(|_| unreachable!()),
        ));
        let reader = file_availability(&inspection, true);
        assert!(!reader.save && !reader.save_as);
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
