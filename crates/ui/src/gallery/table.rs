//! Pathless table samples keep their own history behind inert gallery chrome.
use super::{Chrome, Host, Palette, application, controls_scroll_insets, is_controls_caption_gap};
mod history;
mod interaction;
mod pointer;
use history::{Command, Frame, MoveGuard, Rebuild};

use crate::{
    content::table::{
        Area, Motion, Renderer,
        tools::{DIRECTIONS, Event, Placement, Target, Toolbar, items},
    },
    field::{self, TextField, search},
};
use TableTool::*;
use gpui::{
    Context, Div, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, ScrollEvent, Stateful,
    Window, prelude::*, px,
};
use gpui::{Entity, FocusHandle, ScrollHandle, Task, div};
use pell_design::table::Bounds;
use pell_design::table::Movement;
use pell_views::presentation::{
    field::Field,
    table_tools::{self, Choices, TableTool},
};
use pell_views::{
    presentation::{Content, Control, gallery_table},
    surface::{
        SurfaceKey,
        table::{GridState, TablePane},
    },
    tool::Tool,
    window::{Screen, WindowSessions},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct TablePreset {
    pub large: bool,
    pub header: bool,
    pub pin: bool,
    pub compact: bool,
}

pub(crate) struct Scene {
    sessions: WindowSessions,
    moves: MoveGuard,
    motion: Motion,
    rebuild: Rebuild,
    renderer: Renderer,
    choices: Choices,
    reveal: bool,
    open: Option<TableTool>,
    choosing: bool,
    scroll: ScrollHandle,
    focus: Vec<(Target, FocusHandle)>,
    input: Entity<TextField>,
    hint: Option<Target>,
    delay: Option<Task<()>>,
}

fn grid(sessions: &mut WindowSessions) -> Option<GridState<'_, &mut TablePane>> {
    let open = sessions.active_id()?;
    let Screen::Example(p) = sessions.active_mut()? else {
        return None;
    };
    p.table_mut(open)
}

fn history(sessions: &WindowSessions) -> Option<[Control; 2]> {
    let Screen::Example(p) = sessions.active()? else {
        return None;
    };
    let view = p.present();
    let Content::Source { redo, .. } = view.content else {
        return None;
    };
    Some([view.undo, redo])
}

fn sample(preset: TablePreset) -> WindowSessions {
    let mut sessions = if preset.large {
        gallery_table::large_session()
    } else {
        gallery_table::small_session()
    };
    let mut grid = grid(&mut sessions).expect("built-in sample");
    grid.set_header(preset.header);
    grid.set_requested_pins(usize::from(preset.pin));
    grid.set_compact(preset.compact);
    grid.set_selected(grid.file_record(0).map(|record| (record, 0)));
    sessions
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
    fn filter(window: &mut Window, cx: &mut Context<Host>) -> Entity<TextField> {
        let input = cx.new(|cx| {
            search::input(
                Field::new("", pell_views::presentation::field::MAX_BYTES).expect("empty filter"),
                window,
                cx,
            )
        });
        cx.subscribe_in(&input, window, |host, emitter, event, window, cx| {
            let Some(scene) = host.table.as_mut().filter(|scene| &scene.input == emitter) else {
                return;
            };
            if let field::Event::Change(value) = event {
                scene.choices.contains.clone_from(value);
                scene.submit(cx);
                cx.notify();
            } else if dismiss_filter(event, scene.open, &mut host.tab_navigation) {
                scene.close(window, cx);
                cx.notify();
            }
        })
        .detach();
        input
    }

    pub(crate) fn new(preset: TablePreset, window: &mut Window, cx: &mut Context<Host>) -> Self {
        let mut sessions = sample(preset);
        let history = history(&sessions).expect("sample history");
        let grid = grid(&mut sessions).expect("initial index");
        let input = Self::filter(window, cx);
        let mut focus = Vec::new();
        for item in items(&grid, 0, &history).expect("complete table") {
            focus.push((item.target, cx.focus_handle()));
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
        Self {
            choices: Choices::new(&grid),
            reveal: false,
            open: None,
            choosing: false,
            scroll: ScrollHandle::new(),
            focus,
            input,
            hint: None,
            delay: None,
            sessions,
            moves: MoveGuard::default(),
            motion: Motion::default(),
            rebuild: Rebuild::default(),
            renderer: Renderer::default(),
        }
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

impl Host {
    pub(crate) fn gallery_table(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let size = window.viewport_size();
        let caption = self.caption;
        let chrome = Chrome::layout(caption, size.width);
        let (top, _) = controls_scroll_insets(caption, chrome);
        let scene = self.table.as_mut().expect("table scene");
        scene.motion.reduced = cx.reduce_motion() || pell_platform::reduced_motion();
        scene.tick();
        let focused = scene.focused(window);
        let root = application("table-gallery", p).pt(top);
        let Some(history) = history(&scene.sessions) else {
            return root;
        };
        let Some(mut live) = grid(&mut scene.sessions) else {
            return root.track_focus(&self.focus);
        };
        let frame = Frame::new(&live, &history);
        let key = frame.key;
        let height = (size.height - top).as_f32().max(0.);
        let width = size.width.as_f32();
        let placement = Placement::new(&live, width, height, window);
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
        let table = scene
            .renderer
            .render(
                &mut live,
                Area {
                    width,
                    height,
                    usable,
                    motion: &mut scene.motion,
                },
                std::mem::take(&mut scene.reveal),
                self.focus.is_focused(window),
                p,
                window,
            )
            .track_focus(&self.focus)
            .on_mouse_move(
                cx.listener(move |host, event: &gpui::MouseMoveEvent, _, cx| {
                    if let Some(scene) = &mut host.table {
                        let point = (event.position.x.as_f32(), (event.position.y - top).as_f32());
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
                    let Some(scene) = &mut host.table else { return };
                    if window.viewport_size() == size
                        && window.is_window_active()
                        && !scene.input.read(cx).composing()
                        && scene.press(
                            key,
                            event.position.x.as_f32(),
                            (event.position.y - top).as_f32(),
                        )
                    {
                        window.focus(&host.focus, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                let focused = host.focus.is_focused(window);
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
                let Some(mut grid) = grid(&mut scene.sessions) else {
                    return;
                };
                if scene.renderer.navigate(&mut grid, key, direction) {
                    scene.moves.cancel(&mut scene.sessions);
                    scene.motion.reset();
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        let tools = placement.map(|placement| {
            let hint = if !scene.moves.allows_hints(scene.open) {
                None
            } else if self.tab_navigation
                && matches!(focused, Some(Target::Tool(_) | Target::Command(_)))
            {
                focused
            } else {
                scene.hint
            };
            Toolbar {
                grid: &live,
                history: &history,
                choices: &scene.choices,
                pins: scene.renderer.pins(),
                open: scene.open,
                choosing: scene.choosing,
                hint,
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
            }
            .render(placement, window, cx)
        });
        if previous_pins != scene.renderer.pins().0 && matches!(focused, Some(Target::Pin(_))) {
            scene.focus(Target::Pin(scene.renderer.pins().0), window, cx);
        }
        root.child(
            div()
                .relative()
                .w_full()
                .h(px(height))
                .child(table)
                .child(pointer::listen(top, cx))
                .children(tools)
                .on_key_down(cx.listener(move |host, event, window, cx| {
                    host.table_key(frame, event, window, cx)
                })),
        )
        .on_scroll(cx.listener(move |host, event: &ScrollEvent, _, cx| {
            if event.position.y < top
                && !is_controls_caption_gap(caption, chrome, size.width, top, event.position)
            {
                return;
            }
            let Some(scene) = &mut host.table else { return };
            if scene.moves.held.is_some() {
                return;
            }
            let delta = event.delta.pixel_delta(px(scene.renderer.row_height()));
            let (x, y) = if event.modifiers.shift && delta.x == px(0.) {
                (-delta.y.as_f32(), 0.)
            } else {
                (-delta.x.as_f32(), -delta.y.as_f32())
            };
            let Some(mut grid) = grid(&mut scene.sessions) else {
                return;
            };
            if scene.renderer.scroll(&mut grid, key, x, y) {
                scene.motion.pointer =
                    Some((event.position.x.as_f32(), (event.position.y - top).as_f32()));
                cx.notify();
            }
        }))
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
    fn selection_starts_at_the_first_cell_and_only_grid_keys_move_it() {
        let mut sessions = sample(TablePreset::default());
        let grid = grid(&mut sessions).expect("grid");
        assert_eq!(grid.selected, Some((0, 0)));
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
