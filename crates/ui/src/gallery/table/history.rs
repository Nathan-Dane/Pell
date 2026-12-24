//! Only the sample session edits bytes. Callbacks carry the painted selection
//! and checked actions, never a borrowed pane or a newly resolved Undo.
use super::*;
use pell_views::{
    presentation::{Intent, Presentation, Rejection, TableMoveReply, TableMoveWork},
    surface::table::{Accepted, TableReply, TableWork},
};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub key: SurfaceKey,
    selected: Option<(usize, usize)>,
    undo: Option<Intent>,
    redo: Option<Intent>,
}

impl Frame {
    pub fn new(grid: &GridState<'_, &mut TablePane>, presentation: &Presentation) -> Self {
        Self {
            key: grid.surface_key(),
            selected: grid.selected,
            undo: Undo.history_intent(presentation),
            redo: Redo.history_intent(presentation),
        }
    }

    pub fn current(self, sessions: &WindowSessions) -> bool {
        sessions.active_id() == Some(self.key.open)
            && matches!(sessions.active(), Some(Screen::Example(p)) if p.table(self.key.open)
                .is_some_and(|grid| grid.surface_key() == self.key && grid.selected == self.selected))
    }

    fn start(self, sessions: &mut WindowSessions, down: bool) -> Option<TableMoveWork> {
        if !self.current(sessions) {
            return None;
        }
        let row = self.selected?.0;
        let destination = if down {
            row.checked_add(1)?
        } else {
            row.checked_sub(1)?
        };
        let target = sessions.capture_table_move(self.key).ok()?;
        sessions.start_table_move(target, destination).ok()
    }

    fn activate(self, sessions: &mut WindowSessions, tool: TableTool) -> bool {
        let Some(intent) = (match tool {
            Undo => self.undo,
            Redo => self.redo,
            _ => None,
        }) else {
            return false;
        };
        if !self.current(sessions) {
            return false;
        }
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            return false;
        };
        p.activate(intent);
        p.table(self.key.open).is_none()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Command {
    Move { down: bool },
    History(TableTool),
    Cancel,
}

pub(super) fn command(key: &Keystroke) -> Option<Command> {
    let m = key.modifiers;
    if m.function {
        return None;
    }
    if !m.control && !m.platform && !m.shift {
        return match (m.alt, key.key.as_str()) {
            (true, "up") => Some(Command::Move { down: false }),
            (true, "down") => Some(Command::Move { down: true }),
            (false, "escape") => Some(Command::Cancel),
            _ => None,
        };
    }
    let primary = if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    };
    if m.alt || !primary {
        return None;
    }
    match (key.key.as_str(), m.shift) {
        ("z", false) => Some(Command::History(Undo)),
        ("z", true) | ("y", false) => Some(Command::History(Redo)),
        _ => None,
    }
}

// Capturing replaces the pane token before start can report Busy. Keep
// repeats out until delivery, even after the worker releases its slot.
#[derive(Default)]
pub(super) struct MoveGuard {
    pending: bool,
}

impl MoveGuard {
    fn start(
        &mut self,
        frame: Frame,
        sessions: &mut WindowSessions,
        down: bool,
    ) -> Option<TableMoveWork> {
        if self.pending {
            return None;
        }
        let work = frame.start(sessions, down)?;
        self.pending = true;
        Some(work)
    }

    fn finish(&mut self, sessions: &mut WindowSessions, reply: Option<TableMoveReply>) -> bool {
        self.pending = false;
        reply.is_some_and(|reply| sessions.deliver_table_move(reply) == Ok(true))
    }
}

// A completion releases its slot even on cancellation. Retry a waiting
// rebuild there, never from render. A failed index is terminal.
#[derive(Default)]
pub(super) struct Rebuild {
    waiting: bool,
}

impl Rebuild {
    fn next(&mut self, sessions: &mut WindowSessions) -> Option<TableWork> {
        if !self.waiting {
            return None;
        }
        let result = sessions.table_work();
        self.waiting = matches!(result, Err(Rejection::Busy));
        result.ok().flatten()
    }

    fn deliver(&mut self, sessions: &mut WindowSessions, reply: TableReply) -> Option<Choices> {
        match sessions.deliver_table(reply) {
            Accepted::Visible => grid(sessions).map(|g| Choices::new(&g)),
            Accepted::Dropped => {
                self.waiting = true;
                None
            }
            Accepted::Hidden | Accepted::Failed(_) => None,
        }
    }
}

impl Host {
    pub(crate) fn cancel_table_move(&mut self) {
        if let Some(scene) = &mut self.table {
            scene.sessions.cancel_table_move();
        }
    }

    pub(super) fn table_command(
        &mut self,
        frame: Frame,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = &mut self.table else { return };
        if !scene.renderer.painted(frame.key)
            || scene.input.read(cx).composing()
            || !window.is_window_active()
        {
            return;
        }
        match command {
            Command::Cancel => scene.sessions.cancel_table_move(),
            Command::History(tool) => {
                if frame.activate(&mut scene.sessions, tool) {
                    window.focus(&self.focus, cx);
                    scene.changed(window, cx);
                }
            }
            Command::Move { down } => {
                let Some(work) = scene.moves.start(frame, &mut scene.sessions, down) else {
                    return;
                };
                let job = cx.background_spawn(async move { work.run(|| false) });
                cx.spawn_in(window, async move |host, cx| {
                    let result = job.await;
                    let _ = host.update_in(cx, |host, window, cx| {
                        if !window.is_window_active() || !host.focus.is_focused(window) {
                            host.cancel_table_move();
                        }
                        let Some(scene) = &mut host.table else { return };
                        if scene.moves.finish(&mut scene.sessions, result.ok()) {
                            scene.changed(window, cx);
                        } else {
                            scene.pump(window, cx);
                        }
                    });
                })
                .detach();
            }
        }
    }
}

impl Scene {
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.renderer = Renderer::default();
        self.open = None;
        self.choosing = false;
        self.delay = None;
        self.hint = None;
        self.input.update(cx, |field, cx| field.retire(window, cx));
        self.rebuild.waiting = true;
        self.pump(window, cx);
        cx.notify();
    }

    fn pump(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        let Some(work) = self.rebuild.next(&mut self.sessions) else {
            return;
        };
        let job = cx.background_spawn(async move { work.execute() });
        cx.spawn_in(window, async move |host, cx| {
            let reply = job.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(scene) = &mut host.table else { return };
                if let Some(choices) = scene.rebuild.deliver(&mut scene.sessions, reply) {
                    scene.choices = choices;
                    scene.input = Self::filter(window, cx);
                    if let Some((_, focus)) = scene
                        .focus
                        .iter_mut()
                        .find(|(target, _)| *target == Target::Input)
                    {
                        *focus = scene.input.read(cx).focus().clone();
                    }
                    scene.reveal = true;
                    cx.notify();
                }
                scene.pump(window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(sessions: &mut WindowSessions) -> Frame {
        let view = presentation(sessions).expect("sample");
        Frame::new(&grid(sessions).expect("visible"), &view)
    }

    fn text(sessions: &WindowSessions) -> String {
        let Some(Screen::Example(p)) = sessions.active() else {
            panic!("sample")
        };
        p.draft().expect("text").text().to_owned()
    }

    #[test]
    fn move_history_and_filter_use_the_rebuilt_pane() {
        let mut s = sample(TablePreset {
            header: true,
            pin: true,
            compact: true,
            large: false,
        });
        let original = text(&s);
        let moved = original.replace("Basil,Clay,8\nMint,Stone,3", "Mint,Stone,3\nBasil,Clay,8");
        grid(&mut s)
            .expect("visible sample")
            .set_selected(Some((1, 1)));
        let first = frame(&mut s);
        assert!(first.start(&mut s, false).is_none());
        assert!(!first.activate(&mut s, Undo));
        let mut moves = MoveGuard::default();
        let work = moves.start(first, &mut s, true).expect("move down");
        assert!(moves.start(first, &mut s, true).is_none());
        let reply = work.run(|| false).expect("first move still valid");
        assert!(moves.start(first, &mut s, true).is_none());
        assert!(moves.finish(&mut s, Some(reply)));
        assert_eq!(text(&s), moved);
        assert!(grid(&mut s).is_none());
        let mut rebuild = Rebuild { waiting: true };
        let reply = rebuild.next(&mut s).expect("rebuild").execute();
        rebuild.deliver(&mut s, reply).expect("fresh choices");
        assert_eq!(grid(&mut s).expect("visible sample").selected, Some((2, 1)));
        let undo = frame(&mut s);
        let held = moves.start(undo, &mut s, false).expect("reserve move slot");
        assert!(undo.activate(&mut s, Undo));
        assert_eq!(text(&s), original);
        rebuild.waiting = true;
        assert!(rebuild.next(&mut s).is_none());
        assert!(rebuild.waiting);
        assert!(!moves.finish(&mut s, held.run(|| false).ok()));
        let retired = rebuild.next(&mut s).expect("rebuild");
        s.cancel_table();
        assert!(rebuild.deliver(&mut s, retired.execute()).is_none());
        let reply = rebuild.next(&mut s).expect("rebuild").execute();
        rebuild.deliver(&mut s, reply).expect("fresh choices");
        assert!(rebuild.next(&mut s).is_none());
        let redo = frame(&mut s);
        assert!(redo.activate(&mut s, Redo));
        assert_eq!(text(&s), moved);
        rebuild.waiting = true;
        let reply = rebuild.next(&mut s).expect("rebuild").execute();
        let mut choices = rebuild.deliver(&mut s, reply).expect("fresh choices");
        assert!(!undo.activate(&mut s, Undo));
        assert!(!redo.activate(&mut s, Redo));
        let mut live = grid(&mut s).expect("visible sample");
        assert!(live.header() && live.compact());
        assert_eq!(live.requested_pins(), 1);
        choices.filter_column = 1;
        choices.contains = "Clay".into();
        let work = choices.submit(&mut live).expect("filter");
        let pending = frame(&mut s);
        assert!(pending.start(&mut s, true).is_none());
        grid(&mut s)
            .expect("visible sample")
            .accept_order(work.run(|| false).expect("plan"))
            .expect("accept projection");
        assert_eq!(grid(&mut s).expect("visible sample").display_rows(), 5);
        assert!(frame(&mut s).start(&mut s, true).is_none());
        assert_eq!(text(&s), moved);

        // A history change clears the projection and any in-flight draft.
        choices.direction = Some(pell_views::surface::table::Direction::Ascending);
        let work = choices
            .submit(&mut grid(&mut s).expect("filtered"))
            .expect("sort");
        let stale = work.run(|| false).expect("sort reply");
        assert!(frame(&mut s).activate(&mut s, Undo));
        rebuild.waiting = true;
        let reply = rebuild.next(&mut s).expect("rebuild").execute();
        let fresh = rebuild.deliver(&mut s, reply).expect("fresh choices");
        assert!(fresh.contains.is_empty() && fresh.direction.is_none());
        let mut live = grid(&mut s).expect("rebuilt");
        assert!(live.accept_order(stale).is_err());
        assert!(choices.submit(&mut live).is_err());
        assert!(!live.moves_locked());
        assert_eq!(text(&s), original);
        let restored = frame(&mut s);
        assert!(restored.undo.is_none());
        grid(&mut s).expect("restored").set_selected(Some((1, 1)));
        let later = moves
            .start(frame(&mut s), &mut s, true)
            .expect("later move");
        assert!(moves.finish(&mut s, later.run(|| false).ok()));
        assert_eq!(text(&s), moved);
    }

    #[test]
    fn stale_selection_settings_and_cancel_block_delivery() {
        let mut s = sample(TablePreset {
            header: true,
            ..Default::default()
        });
        let original = text(&s);
        let first = frame(&mut s);
        grid(&mut s)
            .expect("visible sample")
            .set_selected(Some((0, 0)));
        assert!(first.start(&mut s, true).is_none());
        assert!(frame(&mut s).start(&mut s, true).is_none());
        grid(&mut s)
            .expect("visible sample")
            .set_selected(Some((10, 0)));
        assert!(frame(&mut s).start(&mut s, true).is_none());
        for cancel in [false, true] {
            let frame = frame(&mut s);
            let plan = frame
                .start(&mut s, false)
                .expect("move up")
                .run(|| false)
                .expect("plan");
            if cancel {
                s.cancel_table_move();
            } else {
                grid(&mut s).expect("visible sample").set_compact(true);
            }
            assert_eq!(s.deliver_table_move(plan), Err(Rejection::Stale));
        }
        assert_eq!(text(&s), original);
        let plan = frame(&mut s)
            .start(&mut s, false)
            .expect("move up")
            .run(|| false)
            .expect("plan");
        assert_eq!(s.deliver_table_move(plan), Ok(true));
        assert_eq!(
            text(&s),
            original.replace(
                "Oregano,Stone,4\nRosemary,Steel,1",
                "Rosemary,Steel,1\nOregano,Stone,4"
            )
        );
    }

    #[test]
    fn grid_shortcuts_require_exact_modifiers() {
        for (name, down) in [("up", false), ("down", true)] {
            let mut key = Keystroke::parse(name).expect("shortcut");
            assert_eq!(command(&key), None);
            key.modifiers.alt = true;
            assert_eq!(command(&key), Some(Command::Move { down }));
            key.modifiers.shift = true;
            assert_eq!(command(&key), None);
        }
        for (name, shift, tool) in [("z", false, Undo), ("z", true, Redo), ("y", false, Redo)] {
            let mut key = Keystroke::parse(name).expect("shortcut");
            key.modifiers.platform = cfg!(target_os = "macos");
            key.modifiers.control = !key.modifiers.platform;
            key.modifiers.shift = shift;
            assert_eq!(command(&key), Some(Command::History(tool)));
            key.modifiers.alt = true;
            assert_eq!(command(&key), None);
        }
    }
}
