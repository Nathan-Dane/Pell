//! Only a painted gutter starts a gesture. Window capture follows it across
//! controls, including a release before the next paint.
use super::*;
use gpui::{MouseMoveEvent, MouseUpEvent, Pixels, canvas};
use pell_design::table::{Layout, RowDrag};
use pell_views::presentation::{TableMove, TableMoveWork};
use std::time::{Duration, Instant};

pub(super) struct Held {
    drag: RowDrag,
    key: SurfaceKey,
    target: TableMove,
    pub(super) y: f32,
    tick: Option<Instant>,
}

impl MoveGuard {
    pub(super) fn cancel(&mut self, sessions: &mut WindowSessions) {
        self.held = None;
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
        if self.pending
            || self.held.is_some()
            || !matches!(sessions.active(), Some(Screen::Example(_)))
        {
            return None;
        }
        let mut live = grid(sessions)?;
        let mut drag = RowDrag::default();
        let source = drag.press(layout, x, y, true, |_| {
            key == live.surface_key()
                && !live.moves_locked()
                && live.display_rows() > usize::from(live.header()) + 1
        })?;
        let column = live.selected.map_or(0, |(_, column)| column);
        live.set_selected(Some((live.file_record(source)?, column)));
        let target = sessions.capture_table_move(key).ok()?;
        self.held = Some(Held {
            drag,
            key,
            target,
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
        let mut held = self.held.take()?;
        let live = grid(sessions)?;
        let layout = renderer.painted_layout(&live, held.key)?;
        // The release may be in a different slot from the last move.
        // Never promote an unlifted click on the release itself.
        if inside && motion.preview.is_some() {
            motion.preview = held
                .drag
                .update(&layout, y, true, Duration::ZERO, |i| allowed(&live, i));
        }
        let movement = held
            .drag
            .release(&layout, y, inside, |i| allowed(&live, i))?;
        let destination = live.file_record(movement.to)?;
        let work = sessions.start_table_move(held.target, destination).ok()?;
        self.pending = true;
        Some(work)
    }
}

fn allowed(live: &GridState<'_, &mut TablePane>, row: usize) -> bool {
    !live.moves_locked()
        && live
            .selected
            .is_some_and(|(record, _)| Some(record) == live.file_record(row))
}

impl Held {
    pub(super) fn update(
        &mut self,
        renderer: &Renderer,
        sessions: &mut WindowSessions,
        motion: &mut Motion,
        elapsed: Duration,
    ) -> Option<bool> {
        let mut live = grid(sessions)?;
        let layout = renderer.painted_layout(&live, self.key)?;
        motion.preview = self
            .drag
            .update(&layout, self.y, true, elapsed, |i| allowed(&live, i));
        self.drag.captured()?;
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
        x: f32,
        y: f32,
    ) -> bool {
        // A drop can be waiting for delivery before its preview was painted.
        if self.motion.preview.is_some() {
            return false;
        }
        let Some(mut live) = grid(sessions) else {
            return false;
        };
        if self.renderer.pick(&mut live, key, x, y) {
            self.moves.cancel(sessions);
            self.motion.reset();
            return true;
        }
        let Some(layout) = self.renderer.hit_layout(&live, key) else {
            return false;
        };
        let Some(row) = self.moves.press(sessions, key, &layout, x, y) else {
            return false;
        };
        self.motion.reset();
        self.motion.held = Some(row);
        self.motion.pointer = Some((x, y));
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
                    let Some(scene) = &mut host.table else { return };
                    let Some(held) = &mut scene.moves.held else {
                        return;
                    };
                    held.y = (event.position.y - top).as_f32();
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
                    held.tick.get_or_insert_with(Instant::now);
                    cx.notify();
                });
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let _ = host.update(cx, |host, cx| {
                    let Some(scene) = &mut host.table else { return };
                    if scene.moves.held.is_none() {
                        return;
                    }
                    let size = window.viewport_size();
                    let inside = event.button == MouseButton::Left
                        && window.is_window_active()
                        && host.grid_focus.is_focused(window)
                        && !scene.input.read(cx).composing()
                        && (left..size.width).contains(&event.position.x)
                        && (top..size.height).contains(&event.position.y);
                    let y = (event.position.y - top).as_f32();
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
