//! Only a painted grid starts a gesture. Window capture follows it across
//! controls, including a release before the next paint.
use super::*;
use gpui::{MouseMoveEvent, MouseUpEvent, Pixels, canvas};
use pell_design::table::{Hit, Layout, RowDrag};
use pell_views::presentation::{TableMove, TableMoveWork};
use pell_views::surface::table::RangeMode;
use std::time::{Duration, Instant};

enum Capture {
    Move {
        drag: RowDrag,
        target: Box<TableMove>,
    },
    Cells(gesture::Sweep),
    Blocked(usize, gesture::Blocked),
}

pub(super) struct Held {
    capture: Capture,
    key: SurfaceKey,
    pub(super) y: f32,
    tick: Option<Instant>,
}

impl MoveGuard {
    pub(super) fn cancel(&mut self, sessions: &mut WindowSessions) {
        if let Some(Held {
            capture: Capture::Cells(_),
            key,
            ..
        }) = self.held.take()
            && let Some(mut g) = grid(sessions)
            && g.surface_key() == key
        {
            g.end_range(false);
        }
        sessions.cancel_table_move();
    }

    pub(super) fn press(
        &mut self,
        sessions: &mut WindowSessions,
        key: SurfaceKey,
        layout: &Layout<'_>,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        if self.pending || self.held.is_some() || sessions.table_edit_authority(key).is_err() {
            return None;
        }
        let live = grid(sessions)?;
        let mut drag = RowDrag::default();
        let source = drag.press(layout, x, y, true, |_| {
            key == live.surface_key()
                && !live.moves_locked()
                && live.display_rows() > usize::from(live.header()) + 1
        })?;
        let record = live.file_record(source)?;
        let target = sessions.capture_table_drag(key, record).ok()?;
        self.held = Some(Held {
            capture: Capture::Move {
                drag,
                target: Box::new(target),
            },
            key,
            y,
            tick: None,
        });
        Some(source)
    }

    pub(super) fn release(
        &mut self,
        sessions: &mut WindowSessions,
        renderer: &Renderer,
        motion: &mut Motion,
        y: f32,
        inside: bool,
    ) -> Option<TableMoveWork> {
        let held = self.held.take()?;
        let Capture::Move { mut drag, target } = held.capture else {
            return None;
        };
        sessions.table_edit_authority(held.key).ok()?;
        let live = grid(sessions)?;
        let layout = renderer.painted_layout(&live, held.key)?;
        // The release may be in a different slot from the last move.
        // Never promote an unlifted click on the release itself.
        if inside && motion.preview.is_some() {
            motion.preview = drag.update(&layout, y, true, Duration::ZERO, |i| allowed(&live, i));
        }
        let movement = drag.release(&layout, y, inside, |i| allowed(&live, i))?;
        let destination = live.file_record(movement.to)?;
        let work = sessions.start_table_move(*target, destination).ok()?;
        self.pending = true;
        Some(work)
    }
}

fn allowed(live: &GridState<'_, &mut TablePane>, row: usize) -> bool {
    !live.moves_locked() && live.file_record(row).is_some()
}

impl Held {
    pub(super) fn update(
        &mut self,
        renderer: &Renderer,
        sessions: &mut WindowSessions,
        motion: &mut Motion,
        elapsed: Duration,
    ) -> Option<bool> {
        if matches!(self.capture, Capture::Move { .. }) {
            sessions.table_edit_authority(self.key).ok()?;
        }
        let mut live = grid(sessions)?;
        let drag = match &mut self.capture {
            Capture::Cells(sweep) => {
                return sweep.update(renderer, &mut live, self.key, self.y, elapsed);
            }
            Capture::Blocked(..) => {
                return (live.surface_key() == self.key && live.order().is_some()).then_some(false);
            }
            Capture::Move { drag, .. } => drag,
        };
        let layout = renderer.painted_layout(&live, self.key)?;
        motion.preview = drag.update(&layout, self.y, true, elapsed, |i| allowed(&live, i));
        drag.captured()?;
        let Some(preview) = motion.preview else {
            return Some(false);
        };
        let moved = layout.scroll() != preview.scroll;
        live.set_position(crate::content::table::position(preview.scroll));
        Some(moved)
    }
}

impl Scene {
    pub(super) fn tick(&mut self, sessions: &mut WindowSessions) {
        self.motion.scrolling = false;
        let Some(held) = &mut self.moves.held else {
            return;
        };
        let now = Instant::now();
        let elapsed = held
            .tick
            .map_or(Duration::ZERO, |last| now.duration_since(last));
        match held.update(&self.renderer, sessions, &mut self.motion, elapsed) {
            Some(true) => {
                held.tick = Some(now);
                self.motion.scrolling = true;
            }
            Some(false) => held.tick = None,
            None => {
                self.moves.cancel(sessions);
                self.motion.reset();
            }
        }
    }

    pub(super) fn press(
        &mut self,
        sessions: &mut WindowSessions,
        key: SurfaceKey,
        point: (f32, f32),
        mode: RangeMode,
        touch: bool,
    ) -> bool {
        if self.motion.preview.is_some() || self.moves.pending || self.moves.held.is_some() {
            return false;
        }
        let Some(mut live) = grid(sessions) else {
            return false;
        };
        let Some(layout) = self.renderer.hit_layout(&live, key) else {
            return false;
        };
        let (x, y) = point;
        let mut held_row = None;
        let capture = match layout.hit(x, y) {
            Some(Hit::Cell { row, column }) if !touch => {
                let view = self.renderer.frame.as_ref().expect("painted").geometry.view;
                let Some(sweep) =
                    gesture::Sweep::begin(&mut live, view, point, (row, column), mode)
                else {
                    return false;
                };
                Some(Capture::Cells(sweep))
            }
            Some(Hit::Cell { .. }) => {
                if !self.renderer.pick(&mut live, key, x, y) {
                    return false;
                }
                None
            }
            Some(Hit::Grip(row))
                if !touch && mode == RangeMode::Replace && live.order().is_none() =>
            {
                held_row = self.moves.press(sessions, key, &layout, x, y);
                // Inspection, a one-row table or a busy worker can still select.
                if held_row.is_none()
                    && let Some(mut g) = grid(sessions)
                {
                    g.select_row(row, mode);
                }
                None
            }
            Some(Hit::Grip(row)) if !touch && mode == RangeMode::Replace => {
                Some(Capture::Blocked(row, gesture::Blocked::new(&live, y)))
            }
            Some(Hit::Grip(row)) => {
                if !live.select_row(row, mode) {
                    return false;
                }
                None
            }
            Some(Hit::Number(_)) => return false,
            None => {
                self.last_cell = live.selected.or(self.last_cell);
                live.set_selected(None);
                None
            }
        };
        if let Some(capture) = capture {
            self.moves.held = Some(Held {
                capture,
                key,
                y,
                tick: None,
            });
        }
        self.warning = None;
        self.motion.reset();
        self.motion.held = held_row;
        self.motion.pointer = Some(point);
        true
    }

    fn finish_gesture(
        &mut self,
        sessions: &mut WindowSessions,
        point: (f32, f32),
        active: bool,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) -> bool {
        let Some(held) = self.moves.held.as_mut() else {
            return false;
        };
        // A press is only a click if the pointer never lifted the row.
        let click = match &held.capture {
            Capture::Move { .. } if self.motion.preview.is_some() => return false,
            Capture::Move { drag, .. } => drag.captured(),
            Capture::Blocked(row, _) => Some(*row),
            Capture::Cells(_) => None,
        };
        let held = self.moves.held.take().expect("checked capture");
        self.motion.held = None;
        if click.is_some() {
            sessions.cancel_table_move();
        }
        if let Some(mut live) = grid(sessions)
            && live.surface_key() == held.key
        {
            if let Some(row) = click {
                if active
                    && self
                        .renderer
                        .painted_layout(&live, held.key)
                        .is_some_and(|layout| layout.hit(point.0, point.1) == Some(Hit::Grip(row)))
                {
                    live.select_row(row, RangeMode::Replace);
                }
            } else if let Capture::Cells(mut sweep) = held.capture {
                sweep.x = point.0;
                let accepted = active
                    && sweep
                        .update(&self.renderer, &mut live, held.key, point.1, Duration::ZERO)
                        .is_some();
                if sweep.release(&mut live, accepted) {
                    self.arm(sessions, window, cx);
                }
            }
        }
        self.motion.scrolling = false;
        cx.notify();
        true
    }
}

pub(super) fn listen(top: Pixels, left: Pixels, cx: &Context<Host>) -> gpui::Canvas<()> {
    let host = cx.weak_entity();
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let down = host.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase.capture() {
                    let _ = down.update(cx, |host, cx| {
                        if host.table.as_ref().is_some_and(|s| s.moves.held.is_some()) {
                            host.cancel_table_move(cx);
                        }
                    });
                }
            });
            let moves = host.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let _ = moves.update(cx, |host, cx| {
                    if host.drag_column(
                        (event.position.x - left).as_f32(),
                        false,
                        event.dragging(),
                        window,
                        cx,
                    ) {
                        cx.stop_propagation();
                        return;
                    }
                    if host.table_blocked()
                        && host.table.as_ref().is_some_and(|s| s.moves.held.is_some())
                    {
                        host.cancel_table_move(cx);
                        return;
                    }
                    let Some(scene) = &mut host.table else { return };
                    let Some(held) = &mut scene.moves.held else {
                        return;
                    };
                    held.y = (event.position.y - top).as_f32();
                    if let Capture::Cells(sweep) = &mut held.capture {
                        sweep.x = (event.position.x - left).as_f32();
                    }
                    if !event.dragging()
                        || !window.is_window_active()
                        || !host.grid_focus.is_focused(window)
                        || held
                            .update(
                                &scene.renderer,
                                &mut host.sessions,
                                &mut scene.motion,
                                Duration::ZERO,
                            )
                            .is_none()
                    {
                        host.cancel_table_move(cx);
                        return;
                    }
                    if let Capture::Blocked(_, blocked) = &held.capture {
                        if grid(&mut host.sessions).is_some_and(|g| blocked.attempted(&g, held.y)) {
                            scene.warning = Some(gesture::Warning::show(held.key, cx));
                            scene.moves.held = None;
                            cx.notify();
                        }
                        return;
                    }
                    if matches!(held.capture, Capture::Cells(_)) {
                        scene.motion.pointer = None;
                        cx.stop_propagation();
                    }
                    held.tick.get_or_insert_with(Instant::now);
                    cx.notify();
                });
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let _ = host.update(cx, |host, cx| {
                    let x = (event.position.x - left).as_f32();
                    let active = event.button == MouseButton::Left;
                    if host.drag_column(x, true, active, window, cx)
                        || host.perimeter_release(
                            (x, (event.position.y - top).as_f32()),
                            active,
                            window,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                        return;
                    }
                    let blocked = host.table_blocked();
                    let Some(scene) = &mut host.table else { return };
                    if scene.moves.held.is_none() {
                        return;
                    }
                    let size = window.viewport_size();
                    let valid = !blocked
                        && event.button == MouseButton::Left
                        && window.is_window_active()
                        && host.grid_focus.is_focused(window)
                        && !scene.input.read(cx).composing();
                    let y = (event.position.y - top).as_f32();
                    if scene.finish_gesture(&mut host.sessions, (x, y), valid, window, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    let inside = valid
                        && (left..size.width).contains(&event.position.x)
                        && (top..size.height).contains(&event.position.y);
                    if let Some(work) = scene.moves.release(
                        &mut host.sessions,
                        &scene.renderer,
                        &mut scene.motion,
                        y,
                        inside,
                    ) {
                        host.run_table_move(work, window, cx);
                    } else {
                        scene.moves.cancel(&mut host.sessions);
                        scene.motion.land(false);
                    }
                    cx.notify();
                    cx.stop_propagation();
                });
            });
        },
    )
    .absolute()
    .size_0()
}
