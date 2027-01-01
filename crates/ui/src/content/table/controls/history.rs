//! Only the window session edits bytes. Callbacks carry the painted selection
//! and checked actions, never a borrowed pane or a newly resolved Undo.
use super::*;
use crate::content::table::{IndexKey, Widths, motion::Landing, same_pane};
use pell_views::{
    presentation::{Intent, Rejection, TableMoveReply, TableMoveWork},
    surface::table::{Accepted, TableWork},
};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub key: SurfaceKey,
    selected: Option<(usize, usize)>,
    generation: u64,
    undo: Option<Intent>,
    redo: Option<Intent>,
}

impl Frame {
    pub fn new(grid: &GridState<'_, &mut TablePane>, [undo, redo]: &[Control; 2]) -> Self {
        Self {
            key: grid.surface_key(),
            selected: grid.selected,
            generation: grid.selection_generation(),
            undo: undo.activation,
            redo: redo.activation,
        }
    }

    pub fn current(self, sessions: &WindowSessions) -> bool {
        sessions.active_id() == Some(self.key.open)
            && sessions
                .active()
                .and_then(|screen| screen.table(self.key.open))
                .is_some_and(|grid| {
                    grid.surface_key() == self.key
                        && grid.selected == self.selected
                        && grid.selection_generation() == self.generation
                })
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

    fn activate(self, sessions: &mut WindowSessions, tool: Tool) -> bool {
        let Some(intent) = (match tool {
            Tool::Undo => self.undo,
            Tool::Redo => self.redo,
            _ => None,
        }) else {
            return false;
        };
        if !self.current(sessions) || sessions.table_history_authority(self.key).is_err() {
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
    History(Tool),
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
        ("z", false) => Some(Command::History(Tool::Undo)),
        ("z", true) | ("y", false) => Some(Command::History(Tool::Redo)),
        _ => None,
    }
}

// Capturing replaces the pane token before start can report Busy. Keep
// repeats out until delivery, even after the worker releases its slot.
#[derive(Default)]
pub(super) struct MoveGuard {
    pub(super) pending: bool,
    pub(super) held: Option<pointer::Held>,
}

impl MoveGuard {
    fn start(
        &mut self,
        frame: Frame,
        sessions: &mut WindowSessions,
        down: bool,
    ) -> Option<TableMoveWork> {
        if self.pending || self.held.is_some() {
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

#[derive(Default)]
pub(crate) struct Rebuild {
    failed: Option<SurfaceKey>,
    retry: Option<(SurfaceKey, gpui::Task<()>)>,
    widths: Option<Box<Widths>>,
    moved: Option<(IndexKey, IndexKey)>,
    pub(super) retained: Option<edit::Retained>,
    pub(super) after_edit: Option<(SurfaceKey, edit::Landing)>,
    landing: Option<(IndexKey, Landing)>,
}

impl Rebuild {
    pub(crate) fn unmount(&mut self, scene: Option<Box<Scene>>) {
        self.retry = None;
        self.moved = None;
        self.after_edit = None;
        self.retained = None;
        self.landing = None;
        self.retain_widths(scene);
    }

    fn retain_widths(&mut self, scene: Option<Box<Scene>>) {
        if let Some(scene) = scene {
            self.widths = scene.renderer.widths.map(Box::new);
        }
    }

    fn take_widths(&mut self, index: IndexKey) -> Option<Widths> {
        let moved = self.moved.take();
        let mut widths = *self.widths.take().filter(|w| same_pane(w.key, index))?;
        // A pure move changes neither the set of values nor the user's sizing.
        // Keep measurements even across row zero or the sample boundary.
        // Every other revision still recomputes maxima in Widths::prepare.
        if moved == Some((widths.key, index)) {
            widths.key = index;
        }
        Some(widths)
    }

    pub(super) fn wake(&mut self) -> bool {
        self.retry.take().is_some()
    }

    pub(crate) fn label(&self) -> &'static str {
        if self.failed.is_some() {
            pell_views::commands::UNAVAILABLE
        } else {
            pell_views::commands::LOADING
        }
    }

    // Only the active, unindexed pane reaches this path. Views enforces the
    // 128 KiB bound and owns both capture and checked delivery.
    fn prepare(
        &mut self,
        sessions: &mut WindowSessions,
        key: SurfaceKey,
        schedule: impl FnOnce(Option<TableWork>) -> gpui::Task<()>,
    ) {
        if self.failed == Some(key)
            || self
                .retry
                .as_ref()
                .is_some_and(|(pending, _)| *pending == key)
        {
            return;
        }
        let result = match sessions.table_work() {
            Ok(Some(work)) if work.requires_background() => {
                self.failed = None;
                self.retry = Some((key, schedule(Some(work))));
                return;
            }
            other => other.map(|work| work.map(|work| sessions.deliver_table(work.execute()))),
        };
        self.finish(key, result, || schedule(None));
    }

    fn finish(
        &mut self,
        key: SurfaceKey,
        result: Result<Option<Accepted>, Rejection>,
        schedule: impl FnOnce() -> gpui::Task<()>,
    ) {
        self.failed = None;
        self.retry = None;
        // Inline work has exclusive access to the active, unindexed pane.
        // Missing work or a non-visible reply cannot be fixed by polling.
        match result {
            Ok(Some(Accepted::Visible)) => {}
            Err(Rejection::Busy) => self.retry = Some((key, schedule())),
            _ => self.failed = Some(key),
        }
    }
}

pub(super) fn table_key(sessions: &WindowSessions) -> Option<SurfaceKey> {
    let id = sessions.active_id()?;
    let key = match sessions.active()? {
        Screen::Example(p) => p.surface_key(id),
        Screen::Inspection(i) => Some(i.table(id)?.surface_key()),
    }?;
    (key.display == pell_views::surface::Display::Table).then_some(key)
}

impl Host {
    pub(crate) fn table_surface(&self) -> Option<SurfaceKey> {
        table_key(&self.sessions)
    }

    pub(crate) fn table_blocked(&self) -> bool {
        self.input_blocked() || self.file_lifecycle.review().is_some() || self.tabs.menu.is_some()
    }

    pub(crate) fn leave_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scene) = &mut self.table {
            scene.structure.clip = None;
            scene.moves.cancel(&mut self.sessions);
            scene.motion.reset();
            scene.open = None;
            scene.choosing = false;
            scene
                .input
                .update(cx, |field, cx| field.end_input(window, cx));
        }
    }

    pub(crate) fn prepare_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.table_surface() else {
            self.rebuild.unmount(self.table.take());
            return;
        };
        let index = |sessions: &WindowSessions| {
            sessions
                .active()
                .and_then(|s| s.table(key.open))
                .map(|g| g.index_key())
        };
        let mut current = index(&self.sessions);
        if current.is_none() {
            self.rebuild.prepare(&mut self.sessions, key, |work| {
                if let Some(work) = work {
                    let task = cx.background_spawn(async move { work.execute() });
                    return cx.spawn(async move |host, cx| {
                        let reply = task.await;
                        let _ = host.update(cx, |host, cx| {
                            if host.rebuild.retry.as_ref().is_some_and(|(k, _)| *k == key) {
                                host.rebuild.wake();
                                let accepted = host.sessions.deliver_table(reply);
                                if host.table_surface() == Some(key)
                                    && !matches!(accepted, Accepted::Visible)
                                {
                                    host.rebuild.failed = Some(key);
                                }
                                cx.notify();
                            }
                        });
                    });
                }
                // Capture tickets and the process-wide slots can be released
                // outside this window. Arm just one wake while it is blocked.
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(50));
                cx.spawn(async move |host, cx| {
                    timer.await;
                    let _ = host.update(cx, |host, cx| {
                        if host.rebuild.wake() {
                            cx.notify();
                        }
                    });
                })
            });
            current = index(&self.sessions);
        }
        if self.table.as_ref().map(|s| s.index) != current {
            self.rebuild.retain_widths(self.table.take());
            if let Some(index) = current {
                let files = self.table_files();
                if let Some(mut scene) = Scene::new(&mut self.sessions, files, window, cx) {
                    scene.renderer.widths = self.rebuild.take_widths(index);
                    if let Some((target, landing)) = self.rebuild.landing.take()
                        && target == index
                    {
                        scene.motion.landing = Some(landing);
                    }
                    if let Some((target, next)) = self.rebuild.after_edit.take()
                        && let Some(mut g) = grid(&mut self.sessions)
                        && target.open == g.surface_key().open
                        && target.content == g.surface_key().content
                    {
                        if let Some(r) = self.rebuild.retained.take() {
                            g.restore_range(r.selection, r.anchor, r.head);
                        }
                        if let edit::Landing::Rectangle(from, to) = next {
                            g.begin_range(from, pell_views::surface::table::RangeMode::Replace);
                            g.drag_range(to);
                            g.end_range(true);
                            g.reveal_selected();
                        }
                        if let edit::Landing::Select(selection) = next {
                            g.set_selected(selection);
                        }
                        if let edit::Landing::Append(i) = next {
                            if let Some(actions) = history(&self.sessions)
                                && let Some(g) = grid(&mut self.sessions)
                            {
                                let frame = Frame::new(&g, &actions);
                                cx.defer_in(window, move |host, w, cx| {
                                    host.add_table(frame, i, w, cx)
                                });
                            }
                        } else if !matches!(
                            next,
                            edit::Landing::Stay
                                | edit::Landing::Find
                                | edit::Landing::Rectangle(..)
                        ) && self.grid_focus.is_focused(window)
                        {
                            if matches!(next, edit::Landing::Added)
                                && g.order().is_some()
                                && g.selected.is_some_and(|(_, col)| col == 0)
                            {
                                scene.structure.message = Some(std::time::Instant::now());
                                cx.spawn(async move |host, cx| {
                                    cx.background_executor()
                                        .timer(std::time::Duration::from_secs(4))
                                        .await;
                                    let _ = host.update(cx, |_, cx| cx.notify());
                                })
                                .detach();
                            }
                            scene.arm(&mut self.sessions, window, cx);
                        }
                    }
                    self.table = Some(Box::new(scene));
                }
            }
        }
    }

    pub(crate) fn grid_blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // After a drop, the restored selection moves focus to its input field.
        // Retire clipboard work, but let the committed row finish settling.
        if window.is_window_active()
            && let Some(scene) = self.table.as_mut()
            && scene.motion.landing.is_some()
            && scene.moves.held.is_none()
            && !scene.moves.pending
            && let Some(cell) = &scene.cell
            && cell.input.read(cx).focus().is_focused(window)
        {
            scene.structure.clip = None;
            return;
        }
        self.cancel_table_move(cx);
    }

    pub(crate) fn cancel_table_move(&mut self, cx: &mut Context<Self>) {
        if let Some(scene) = &mut self.table {
            scene.structure.clip = None;
            scene.moves.cancel(&mut self.sessions);
            scene.motion.reset();
            cx.notify();
        }
    }

    pub(super) fn table_command(
        &mut self,
        frame: Frame,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) {
            return;
        }
        let Some(scene) = &mut self.table else { return };
        if !scene.renderer.painted(frame.key)
            || scene.input.read(cx).composing()
            || !window.is_window_active()
        {
            return;
        }
        match command {
            Command::Cancel => {
                scene.moves.cancel(&mut self.sessions);
                scene.motion.land(false);
                cx.notify();
            }
            Command::History(tool) => {
                if frame.activate(&mut self.sessions, tool) {
                    scene.moves.held = None;
                    scene.motion.reset();
                    window.focus(&self.grid_focus, cx);
                }
                cx.notify();
            }
            Command::Move { down } => {
                let Some(work) = scene.moves.start(frame, &mut self.sessions, down) else {
                    cx.notify();
                    return;
                };
                self.run_table_move(work, window, cx);
            }
        }
    }

    pub(super) fn run_table_move(
        &mut self,
        work: TableMoveWork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.interrupt_find();
        let owner = self.table.as_ref().map(|s| s.input.entity_id());
        let job = cx.background_spawn(async move { work.run(|| false) });
        cx.spawn_in(window, async move |host, cx| {
            let result = job.await;
            let _ = host.update_in(cx, |host, window, cx| {
                if host.table.as_ref().map(|s| s.input.entity_id()) == owner {
                    if !window.is_window_active()
                        || !host.grid_focus.is_focused(window)
                        || host.table_blocked()
                    {
                        host.cancel_table_move(cx);
                    }
                    if let Some(scene) = &mut host.table {
                        let moved = scene.moves.finish(&mut host.sessions, result.ok());
                        scene.motion.land(moved);
                        if moved && let Some(key) = table_key(&host.sessions) {
                            let next = IndexKey {
                                content: key.content,
                                ..scene.index
                            };
                            host.rebuild.moved = Some((scene.index, next));
                            if let Some(landing) = scene.motion.landing.take() {
                                host.rebuild.landing = Some((next, landing));
                            }
                        }
                        cx.notify();
                    }
                }
                // Even a retired scene's move releases a reservation.
                if host.rebuild.wake() {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::table::{SAMPLE_FILES, TablePreset, sample};

    // These cases reserve real work slots. Only two exist process-wide.
    static WORK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn prepare(state: &mut Rebuild, sessions: &mut WindowSessions) -> Choices {
        let key = table_key(sessions).expect("table");
        state.prepare(sessions, key, |_| panic!("unexpected retry"));
        let mut live = grid(sessions).expect("ready in the same frame");
        assert!(live.take_reveal());
        assert!(!live.take_reveal());
        Choices::new(&live)
    }

    fn frame(sessions: &mut WindowSessions) -> Frame {
        let history = history(sessions).expect("sample");
        Frame::new(&grid(sessions).expect("visible"), &history)
    }

    fn text(sessions: &WindowSessions) -> String {
        let Some(Screen::Example(p)) = sessions.active() else {
            panic!("sample")
        };
        p.draft().expect("text").text().to_owned()
    }

    #[test]
    fn source_caret_reveals_far_column_once_and_tab_restore_keeps_scroll() {
        use crate::content::table::{scrolling_renderer, selected};
        use pell_views::presentation::Presenter;
        let mut sessions = sample(TablePreset {
            large: true,
            ..Default::default()
        });
        let open = sessions.active_id().expect("table");
        let switch = |sessions: &mut WindowSessions| {
            let Some(Screen::Example(p)) = sessions.active_mut() else {
                panic!("editor")
            };
            let item = p.present().view_destination().expect("destination");
            p.activate(item.activation.expect("enabled"));
        };
        let original = grid(&mut sessions).expect("grid").index_key();
        switch(&mut sessions);
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("source")
        };
        let input = p.source_input().expect("source");
        let caret = input.text.find("Notes").expect("last heading") + 2;
        p.select_source_utf16(&input, caret..caret)
            .expect("ASCII heading");
        switch(&mut sessions);
        let mut live = grid(&mut sessions).expect("mapped");
        assert_eq!(live.index_key(), original);
        assert_eq!(live.selected, Some((0, 9)));
        let renderer = scrolling_renderer(&live);
        let layout = renderer
            .painted_layout(&live, live.surface_key())
            .expect("frame");
        assert!(!layout.columns()[1].contains(&9));
        assert!(live.take_reveal());
        let scroll = layout
            .reveal(selected(&live).expect("mapped cell"))
            .expect("reveal");
        assert!(scroll.x > 0.);
        live.set_position(crate::content::table::position(scroll));
        let revealed = scrolling_renderer(&live);
        let visible = revealed
            .painted_layout(&live, live.surface_key())
            .expect("revealed frame");
        assert!(visible.columns()[1].contains(&9));
        // Scroll away from the mapped selection before visiting another tab.
        let mut parked = live.position;
        parked.x = 12.;
        live.set_position(parked);
        sessions.add(Screen::Example(Presenter::untitled()));
        assert!(sessions.activate(open));
        let mut restored = grid(&mut sessions).expect("restored");
        assert!(restored.decoded_offset.is_some());
        assert!(!restored.take_reveal());
        assert_eq!(restored.position, parked);
    }

    #[test]
    fn hidden_sort_starts_at_top_and_file_order_reveals_once_then_preserves_scroll() {
        use crate::content::table::{position, scrolling_renderer, selected};
        use pell_views::{
            presentation::Presenter,
            surface::table::{Direction, Order, Position},
        };
        let mut sessions = sample(TablePreset {
            large: true,
            ..Default::default()
        });
        let open = sessions.active_id().expect("table");
        let mut live = grid(&mut sessions).expect("grid");
        live.set_selected(Some((1, 0)));
        let work = live
            .start_order(Order {
                sort: Some((0, Direction::Descending)),
                filter: None,
            })
            .expect("sort");
        let text = sessions.add(Screen::Example(Presenter::untitled()));
        assert_eq!(
            sessions.deliver_order(work.run(|| false).expect("sorted")),
            Accepted::Hidden
        );
        assert_eq!(sessions.active_id(), Some(text));
        assert!(sessions.activate(open));
        let mut live = grid(&mut sessions).expect("returned");
        let cell = selected(&live).expect("selection");
        assert_eq!(cell.row, live.display_rows() - 1);
        let renderer = scrolling_renderer(&live);
        let layout = renderer
            .painted_layout(&live, live.surface_key())
            .expect("frame");
        assert!(!layout.rows().contains(&cell.row));
        assert!(!live.take_reveal());
        assert_eq!(live.position.record, 0);
        let work = live
            .start_order(Order::default())
            .expect("restore file order");
        live.accept_order(work.run(|| false).expect("file order"))
            .expect("current");
        let cell = selected(&live).expect("same file cell");
        assert_eq!(cell.row, 1);
        assert!(live.take_reveal());
        let renderer = scrolling_renderer(&live);
        let layout = renderer
            .painted_layout(&live, live.surface_key())
            .expect("reset frame");
        live.set_position(position(layout.reveal(cell).expect("reveal")));
        assert!(
            scrolling_renderer(&live)
                .painted_layout(&live, live.surface_key())
                .expect("revealed frame")
                .rows()
                .contains(&cell.row)
        );
        let parked = Position {
            record: 3,
            ..Default::default()
        };
        live.set_position(parked);
        assert!(sessions.activate(text));
        assert!(sessions.activate(open));
        let mut restored = grid(&mut sessions).expect("restored");
        assert!(!restored.take_reveal());
        assert_eq!(restored.position, parked);
    }

    #[test]
    fn desktop_table_hidden_rebuild_retires_choices_and_keeps_source_history() {
        use pell_views::{
            presentation::Presenter,
            surface::table::{Position, TableError},
        };
        let _slot = WORK.lock().expect("slots");
        let mut sessions = sample(TablePreset::default());
        let open = sessions.active_id().expect("table");
        let position = Position {
            record: 2,
            offset: 3.,
            x: 8.,
        };
        let mut live = grid(&mut sessions).expect("live");
        live.set_selected(Some((2, 0)));
        live.set_position(position);
        let old = Choices::new(&live);
        let first = frame(&mut sessions);
        let pending = first
            .start(&mut sessions, true)
            .expect("move")
            .run(|| false)
            .expect("plan");
        let plain = sessions.add(Screen::Example(Presenter::untitled()));
        assert!(table_key(&sessions).is_none());
        let mut rebuild = Rebuild::default();
        assert!(sessions.activate(open));
        assert!(sessions.deliver_table_move(pending).is_err());
        let live = grid(&mut sessions).expect("restored");
        assert_eq!(live.position, position);
        assert_eq!(live.selected, Some((2, 0)));
        let original = text(&sessions);
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("editor")
        };
        let switch = |p: &mut Presenter| {
            let item = p.present().view_destination().expect("switch");
            p.activate(item.activation.expect("enabled"));
        };
        switch(p);
        let input = p.source_input().expect("source");
        assert_eq!(
            &input.text[input.selection.anchor.byte..input.selection.head.byte],
            "Mint"
        );
        p.replace_source(&input, "Lime").expect("edit");
        switch(p);
        assert!(!first.current(&sessions));
        let work = sessions.table_work().expect("available").expect("index");
        assert!(sessions.activate(plain));
        assert_eq!(sessions.deliver_table(work.execute()), Accepted::Hidden);
        assert_eq!(sessions.active_id(), Some(plain));
        assert!(sessions.activate(open));
        let mut live = grid(&mut sessions).expect("delivered");
        assert!(live.take_reveal());
        assert!(!live.take_reveal());
        assert!(matches!(old.submit(&mut live), Err(TableError::Stale)));
        assert!(frame(&mut sessions).activate(&mut sessions, Tool::Undo));
        assert_eq!(text(&sessions), original);
        let key = table_key(&sessions).expect("new binding");
        let held = sessions.table_work().expect("available").expect("pending");
        rebuild.prepare(&mut sessions, key, |_| panic!("duplicate work"));
        drop(held);
        assert_eq!(rebuild.label(), pell_views::commands::UNAVAILABLE);
        rebuild.prepare(&mut sessions, key, |_| panic!("terminal failure"));
        assert!(grid(&mut sessions).is_none());
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("editor")
        };
        switch(p);
        switch(p);
        assert_ne!(table_key(&sessions), Some(key));
        prepare(&mut rebuild, &mut sessions);
        assert!(rebuild.failed.is_none());
    }

    #[test]
    fn captured_history_rechecks_writer_and_parked_review_without_losing_either_direction() {
        use pell_views::{
            operations::{FileCompletion, FileKind, FileLifecycle, PickerCompletion},
            presentation::{Presenter, files::Files},
        };
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let mut rebuild = Rebuild::default();
        let original = text(&s);
        let mut move_down = |s: &mut WindowSessions| {
            let work = frame(s).start(s, true).expect("move down");
            assert_eq!(
                s.deliver_table_move(work.run(|| false).expect("plan")),
                Ok(true)
            );
            prepare(&mut rebuild, s);
            text(s)
        };
        let middle = move_down(&mut s);
        let last = move_down(&mut s);
        assert!(frame(&mut s).activate(&mut s, Tool::Undo));
        prepare(&mut rebuild, &mut s);
        let painted = frame(&mut s);
        assert!(painted.undo.is_some() && painted.redo.is_some());
        let blocked = |s: &mut WindowSessions| {
            assert!(painted.current(s));
            assert_eq!(s.table_history_authority(painted.key), Err(Rejection::Busy));
            assert!(
                history(s)
                    .expect("controls")
                    .iter()
                    .all(|c| c.activation.is_none())
            );
            for tool in [Tool::Undo, Tool::Redo] {
                assert!(!painted.activate(s, tool));
                assert!(painted.current(s));
                assert_eq!(text(s), middle);
            }
        };

        // Save As to an occupied path so the inactive tab retains a review.
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-table-history-{}.csv", std::process::id()));
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let source = s.file_source();
        let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some(path.clone())))
        else {
            panic!("save as")
        };
        let work = s.start_write(&mut flow, job).expect("reserve writer");
        blocked(&mut s);
        s.add(Screen::Example(Presenter::untitled()));
        {
            use std::io::Write;
            let mut file = std::fs::File::create_new(&path).expect("fresh fixture");
            file.write_all(b"outside,change\n").expect("write fixture");
        }
        let delivery = work.execute(Files::native(&[]));
        std::fs::remove_file(&path).expect("clean fixture");
        assert!(
            matches!(s.deliver_write(&mut flow,delivery),Some((id,FileCompletion::Failed)) if id==painted.key.open)
        );
        assert!(s.holds_review(painted.key.open));
        assert!(s.activate(painted.key.open));
        blocked(&mut s);
        let _review = s
            .take_review(painted.key.open)
            .expect("release window hold");
        assert!(
            history(&s)
                .expect("controls")
                .iter()
                .all(|c| c.activation.is_some())
        );
        assert!(painted.activate(&mut s, Tool::Redo));
        assert_eq!(text(&s), last);
        for expected in [middle, original] {
            prepare(&mut rebuild, &mut s);
            assert!(frame(&mut s).activate(&mut s, Tool::Undo));
            assert_eq!(text(&s), expected);
        }
    }

    #[test]
    fn undo_recovers_a_stopped_index_and_redo_survives_a_pending_sort() {
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let original = text(&s);
        grid(&mut s).expect("sample").set_selected(Some((2, 0)));
        let Some(Screen::Example(p)) = s.active_mut() else {
            panic!("editor")
        };
        let switch = |p: &mut pell_views::presentation::Presenter| {
            let target = p.present().view_destination().expect("other view");
            p.activate(target.activation.expect("enabled"));
        };
        switch(p);
        let input = p.source_input().expect("source");
        p.replace_source(&input, "\"unfinished")
            .expect("unclosed quote");
        switch(p);
        let malformed = text(&s);
        let index = s.table_work().expect("available").expect("index");
        assert_eq!(s.deliver_table(index.execute()), Accepted::Visible);
        let stopped = frame(&mut s);
        assert!(matches!(
            grid(&mut s).expect("stopped").index().state(),
            pell_views::surface::table::TableState::Stopped(_)
        ));
        assert_eq!(
            s.table_edit_authority(stopped.key),
            Err(Rejection::Unavailable)
        );
        assert!(stopped.undo.is_some());
        assert!(stopped.activate(&mut s, Tool::Undo));
        assert_eq!(text(&s), original);
        let mut choices = prepare(&mut Rebuild::default(), &mut s);
        let pending = choices
            .cycle_sort(&mut grid(&mut s).expect("restored"), 0)
            .expect("sort");
        let sorting = frame(&mut s);
        assert!(grid(&mut s).expect("sorting").order_pending());
        assert_eq!(
            s.table_edit_authority(sorting.key),
            Err(Rejection::Unavailable)
        );
        assert!(sorting.redo.is_some());
        assert!(sorting.activate(&mut s, Tool::Redo));
        drop(pending);
        assert_eq!(text(&s), malformed);
    }

    #[test]
    fn move_history_and_filter_use_the_rebuilt_pane() {
        let _slot = WORK.lock().expect("table work");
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
        assert!(!first.activate(&mut s, Tool::Undo));
        let mut moves = MoveGuard::default();
        let work = moves.start(first, &mut s, true).expect("move down");
        assert!(moves.start(first, &mut s, true).is_none());
        let reply = work.run(|| false).expect("first move still valid");
        assert!(moves.start(first, &mut s, true).is_none());
        assert!(moves.finish(&mut s, Some(reply)));
        assert_eq!(text(&s), moved);
        assert!(grid(&mut s).is_none());
        let mut rebuild = Rebuild::default();
        prepare(&mut rebuild, &mut s);
        assert_eq!(grid(&mut s).expect("visible sample").selected, Some((2, 1)));
        let undo = frame(&mut s);
        let held = moves.start(undo, &mut s, false).expect("reserve move slot");
        assert!(undo.activate(&mut s, Tool::Undo));
        assert_eq!(text(&s), original);

        let key = table_key(&s).expect("table");
        rebuild.prepare(&mut s, key, |_| gpui::Task::ready(()));
        assert!(!moves.finish(&mut s, held.run(|| false).ok()));
        assert!(rebuild.wake());
        let retired = s.table_work().expect("available").expect("rebuild");
        s.cancel_table();
        assert_eq!(s.deliver_table(retired.execute()), Accepted::Dropped);
        prepare(&mut rebuild, &mut s);
        assert!(s.table_work().expect("ready").is_none());
        let redo = frame(&mut s);
        assert!(redo.activate(&mut s, Tool::Redo));
        assert_eq!(text(&s), moved);

        let mut choices = prepare(&mut rebuild, &mut s);
        assert!(!undo.activate(&mut s, Tool::Undo));
        assert!(!redo.activate(&mut s, Tool::Redo));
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
        let mut filtered = grid(&mut s).expect("visible sample");
        assert_eq!(filtered.display_rows(), 5);
        assert!(filtered.take_reveal());
        assert!(!filtered.take_reveal());
        assert!(frame(&mut s).start(&mut s, true).is_none());
        assert_eq!(text(&s), moved);

        // A history change clears the projection and any in-flight draft.
        choices.direction = Some(pell_views::surface::table::Direction::Ascending);
        let work = choices
            .submit(&mut grid(&mut s).expect("filtered"))
            .expect("sort");
        let stale = work.run(|| false).expect("sort reply");
        assert!(frame(&mut s).activate(&mut s, Tool::Undo));

        let fresh = prepare(&mut rebuild, &mut s);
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
    fn checked_move_through_row_zero_preserves_the_measured_columns_once() {
        use crate::content::table::tests::check_widths;
        let _slot = WORK.lock().expect("table work");
        let mut sessions = sample(TablePreset::default());
        let mut rebuild = Rebuild::default();
        let (widths, _) = check_widths(None, &grid(&mut sessions).expect("grid"));
        let original = widths.key;
        rebuild.widths = Some(Box::new(widths));
        let work = frame(&mut sessions)
            .start(&mut sessions, true)
            .expect("move first row");
        assert_eq!(
            sessions.deliver_table_move(work.run(|| false).expect("plan")),
            Ok(true)
        );
        prepare(&mut rebuild, &mut sessions);
        let moved = grid(&mut sessions).expect("moved").index_key();
        assert_ne!(original, moved);
        rebuild.moved = Some((original, moved));
        let widths = rebuild.take_widths(moved).expect("same pane");
        assert_eq!(widths.key, moved);
        assert!(rebuild.moved.is_none());
        rebuild.widths = Some(Box::new(widths));
        assert!(frame(&mut sessions).activate(&mut sessions, Tool::Undo));
        prepare(&mut rebuild, &mut sessions);
        let restored = grid(&mut sessions).expect("restored").index_key();
        assert_ne!(
            rebuild.take_widths(restored).expect("same pane").key,
            restored
        );
    }

    #[test]
    fn move_undo_tab_return_and_source_edit_match_fresh_sizing() {
        use crate::content::table::tests::check_widths;
        use pell_views::presentation::Presenter;
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let open = s.active_id().expect("sample");
        let mut rebuild = Rebuild::default();
        let (mut widths, cold) = check_widths(None, &grid(&mut s).expect("sample"));
        assert!(cold > 0);
        s.add(Screen::Example(Presenter::untitled()));
        assert!(s.activate(open));
        let mut calls;
        (widths, calls) = check_widths(Some(widths), &grid(&mut s).expect("returned"));
        assert_eq!(calls, 0);
        for row in [1, 0] {
            grid(&mut s).expect("sample").set_selected(Some((row, 0)));
            let painted = frame(&mut s);
            let work = painted.start(&mut s, true).expect("move");
            assert_eq!(
                s.deliver_table_move(work.run(|| false).expect("plan")),
                Ok(true)
            );
            prepare(&mut rebuild, &mut s);
            assert!(!painted.current(&s));
            (widths, calls) = check_widths(Some(widths), &grid(&mut s).expect("moved"));
            assert_eq!(calls > 0, row == 0);
            assert!(frame(&mut s).activate(&mut s, Tool::Undo));
            prepare(&mut rebuild, &mut s);
            (widths, calls) = check_widths(Some(widths), &grid(&mut s).expect("undo"));
            assert_eq!(calls > 0, row == 0);
        }
        grid(&mut s).expect("sample").set_selected(Some((1, 0)));
        let Some(Screen::Example(p)) = s.active_mut() else {
            panic!("editor")
        };
        let switch = |p: &mut Presenter| {
            let item = p.present().view_destination().expect("switch");
            p.activate(item.activation.expect("enabled"));
        };
        switch(p);
        let input = p.source_input().expect("selected field");
        p.replace_source(&input, "A longer plant").expect("edit");
        switch(p);
        prepare(&mut rebuild, &mut s);
        let (_, calls) = check_widths(Some(widths), &grid(&mut s).expect("edited"));
        assert_eq!(calls, 4);
    }

    #[test]
    fn terminal_inline_outcomes_never_schedule_a_retry() {
        use pell_views::surface::table::TableError;
        let sessions = sample(TablePreset::default());
        let key = table_key(&sessions).expect("table");
        for result in [
            Ok(None),
            Ok(Some(Accepted::Hidden)),
            Ok(Some(Accepted::Dropped)),
            Ok(Some(Accepted::Failed(TableError::Incomplete))),
            Err(Rejection::Stale),
        ] {
            let mut state = Rebuild::default();
            state.finish(key, result, || panic!("terminal outcome"));
            assert_eq!(state.failed, Some(key));
            assert_eq!(state.label(), pell_views::commands::UNAVAILABLE);
            assert!(!state.wake());
        }
    }

    #[test]
    fn busy_retries_after_another_window_releases_a_slot() {
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let work = frame(&mut s).start(&mut s, true).expect("move");
        assert_eq!(
            s.deliver_table_move(work.run(|| false).expect("plan")),
            Ok(true)
        );
        let reserve = || {
            let mut other = sample(TablePreset::default());
            frame(&mut other).start(&mut other, true).expect("reserved")
        };
        let first = reserve();
        let _second = reserve();
        let mut state = Rebuild::default();
        let key = table_key(&s).expect("table");
        state.prepare(&mut s, key, |_| gpui::Task::ready(()));
        state.prepare(&mut s, key, |_| panic!("duplicate timer"));
        assert_eq!(state.label(), pell_views::commands::LOADING);
        assert!(state.wake());
        state.prepare(&mut s, key, |_| gpui::Task::ready(()));
        drop(first);
        assert!(state.wake());
        assert!(!state.wake());
        prepare(&mut state, &mut s);
    }

    #[test]
    fn settings_and_filter_retire_frames_without_editing_the_sample() {
        let mut s = sample(TablePreset::default());
        let original = text(&s);
        let painted = frame(&mut s);
        let mut live = grid(&mut s).expect("sample");
        let mut choices = Choices::new(&live);
        for change in [
            Change::ToggleTotal,
            Change::ToggleHeader,
            Change::ToggleCompact,
            Change::Pin(1),
        ] {
            assert!(choices.apply(&mut live, change).expect("setting").is_none());
        }
        assert!(!painted.current(&s));
        let before_filter = frame(&mut s);
        let mut live = grid(&mut s).expect("sample");
        choices.contains = "Basil".into();
        let reply = choices
            .submit(&mut live)
            .expect("filter")
            .run(|| false)
            .expect("result");
        live.accept_order(reply).expect("current filter");
        assert!(!before_filter.current(&s));
        assert_eq!(text(&s), original);
        assert!(
            history(&s)
                .expect("controls")
                .iter()
                .all(|c| c.activation.is_none())
        );
    }

    #[test]
    fn file_buttons_follow_independent_host_permissions() {
        let mut s = sample(TablePreset::default());
        let controls = history(&s).expect("controls");
        let live = grid(&mut s).expect("sample");
        for save in [true, false] {
            let files = FileAvailability {
                save,
                save_as: !save,
            };
            let bar = items(&live, 0, &controls, files).expect("toolbar");
            assert_eq!(bar[8].enabled, save);
            assert_eq!(bar[9].target, Target::Command(Tool::SaveAs));
            assert_eq!(bar[9].enabled, !save);
        }
    }

    #[test]
    fn toolbar_follows_shared_history_and_keeps_file_commands_inert() {
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let original = text(&s);
        let open = s.active_id().expect("sample");
        let shared = |s: &mut WindowSessions| {
            assert_eq!(s.count(), 1);
            assert_eq!(s.active_id(), Some(open));
            assert!(!crate::guard_close(
                Some(crate::GalleryScene::Table),
                false,
                s
            ));
            assert!(crate::guard_close(None, false, s));
            let history = history(s).expect("sample");
            let items =
                items(&grid(s).expect("visible"), 0, &history, SAMPLE_FILES).expect("toolbar");
            assert_eq!(items.len(), 10);
            assert_eq!(
                items[..6]
                    .iter()
                    .map(|item| item.target)
                    .collect::<Vec<_>>(),
                [
                    Target::Tool(Header),
                    Target::Tool(Pins),
                    Target::Tool(Total),
                    Target::Tool(Compact),
                    Target::Tool(Filter),
                    Target::Structure
                ]
            );
            items[6..]
                .iter()
                .map(|item| (item.target, item.enabled))
                .collect::<Vec<_>>()
        };
        let expected = |undo, redo| {
            [
                (Target::Command(Tool::Undo), undo),
                (Target::Command(Tool::Redo), redo),
                (Target::Command(Tool::Save), false),
                (Target::Command(Tool::SaveAs), false),
            ]
        };
        assert_eq!(shared(&mut s), expected(false, false));
        let work = frame(&mut s).start(&mut s, true).expect("move down");
        let reply = work.run(|| false).expect("plan");
        assert_eq!(s.deliver_table_move(reply), Ok(true));
        let moved = text(&s);
        let mut rebuild = Rebuild::default();
        prepare(&mut rebuild, &mut s);
        assert_eq!(shared(&mut s), expected(true, false));
        let painted = frame(&mut s);
        for command in [Tool::Save, Tool::SaveAs] {
            assert!(!painted.activate(&mut s, command));
        }
        assert_eq!(text(&s), moved);
        assert!(painted.activate(&mut s, Tool::Undo));
        assert_eq!(text(&s), original);

        prepare(&mut rebuild, &mut s);
        assert_eq!(shared(&mut s), expected(false, true));
    }

    #[test]
    fn stale_selection_settings_and_cancel_block_delivery() {
        let _slot = WORK.lock().expect("table work");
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

    fn press(
        moves: &mut MoveGuard,
        s: &mut WindowSessions,
        renderer: &Renderer,
        y: f32,
    ) -> Option<usize> {
        let live = grid(s)?;
        let key = live.surface_key();
        let layout = renderer.hit_layout(&live, key)?;
        moves.press(s, key, &layout, 53., y)
    }

    #[test]
    fn dragging_preserves_selected_records_without_selecting_the_grip() {
        use pell_views::surface::table::RangeMode;
        let _slot = WORK.lock().expect("table work");
        for (from, to) in [(1, 4), (4, 1), (2, 3), (3, 2)] {
            let mut s = sample(TablePreset::default());
            let mut g = grid(&mut s).expect("grid");
            g.begin_range((1, 1), RangeMode::Replace);
            g.drag_range((2, 2));
            g.end_range(true);
            let key = g.surface_key();
            let target = s.capture_table_drag(key, from).expect("grip");
            let work = s.start_table_move(target, to).expect("move");
            let reply = work.run(|| false).expect("plan");
            assert_eq!(s.deliver_table_move(reply), Ok(true));
            prepare(&mut Rebuild::default(), &mut s);
            let g = grid(&mut s).expect("rebuilt");
            let mut order = vec![0, 1, 2, 3, 4];
            let record = order.remove(from);
            order.insert(to, record);
            assert_eq!(g.selection_count(), 4);
            for (row, record) in order.into_iter().enumerate() {
                if record == 1 {
                    assert_eq!(g.selection_anchor(), Some((row, 1)));
                }
                if record == 2 {
                    assert_eq!(g.selection_head(), Some((row, 2)));
                }
                for col in 0..3 {
                    assert_eq!(
                        g.selection().contains(row, col),
                        (1..=2).contains(&record) && col > 0
                    );
                }
            }
        }
    }

    #[test]
    fn drag_both_ways_consumes_one_release_and_one_undo() {
        let _slot = WORK.lock().expect("table work");
        for (start, end) in [(89., 121.), (121., 89.)] {
            let mut s = sample(TablePreset::default());
            let original = text(&s);
            let mut moves = MoveGuard::default();
            let renderer =
                crate::content::table::scrolling_renderer(&grid(&mut s).expect("sample"));
            grid(&mut s).expect("sample").set_selected(None);
            assert!(press(&mut moves, &mut s, &renderer, start).is_some());
            assert_eq!(grid(&mut s).expect("held").selection_count(), 0);
            assert!(moves.start(frame(&mut s), &mut s, true).is_none());
            let held = moves.held.as_mut().expect("held");
            held.y = (start + end) / 2.;
            let mut motion = Motion::default();
            held.update(&renderer, &mut s, &mut motion, std::time::Duration::ZERO)
                .expect("drag");
            assert!(motion.preview.is_some());
            let work = moves
                .release(&mut s, &renderer, &mut motion, end, true)
                .expect("drop");
            assert!(
                moves
                    .release(&mut s, &renderer, &mut motion, end, true)
                    .is_none()
            );
            assert_eq!(
                motion.preview.expect("release").movement.to,
                if end > start { 2 } else { 1 }
            );
            let reply = work.run(|| false).expect("plan");
            assert!(moves.start(frame(&mut s), &mut s, true).is_none());
            assert!(moves.finish(&mut s, Some(reply)));
            assert_eq!(
                text(&s),
                original.replace("Basil,Clay,8\nMint,Stone,3", "Mint,Stone,3\nBasil,Clay,8")
            );
            let mut rebuild = Rebuild::default();
            prepare(&mut rebuild, &mut s);
            assert_eq!(grid(&mut s).expect("dropped").selection_count(), 0);
            assert!(frame(&mut s).activate(&mut s, Tool::Undo));
            assert_eq!(text(&s), original);

            prepare(&mut rebuild, &mut s);
            assert!(frame(&mut s).undo.is_none());
        }
    }

    #[test]
    fn stale_locked_cancelled_and_overlapping_presses_cannot_edit() {
        let _slot = WORK.lock().expect("table work");
        let mut s = sample(TablePreset::default());
        let original = text(&s);
        let mut moves = MoveGuard::default();
        let renderer = crate::content::table::scrolling_renderer(&grid(&mut s).expect("sample"));
        let work = moves.start(frame(&mut s), &mut s, true).expect("keyboard");
        let reply = work.run(|| false).expect("ready");
        assert!(press(&mut moves, &mut s, &renderer, 89.).is_none());
        moves.cancel(&mut s);
        assert!(!moves.finish(&mut s, Some(reply)));
        let mut motion = Motion::default();
        for (end, inside) in [(89., true), (121., false)] {
            assert_eq!(press(&mut moves, &mut s, &renderer, 89.), Some(1));
            let held = moves.held.as_mut().expect("held");
            held.y = 121.;
            held.update(&renderer, &mut s, &mut motion, std::time::Duration::ZERO)
                .expect("drag");
            assert!(
                moves
                    .release(&mut s, &renderer, &mut motion, end, inside)
                    .is_none()
            );
        }
        assert!(press(&mut moves, &mut s, &renderer, 89.).is_some());
        moves.cancel(&mut s);
        assert!(
            moves
                .release(&mut s, &renderer, &mut motion, 121., true)
                .is_none()
        );
        let mut live = grid(&mut s).expect("sample");
        let key = live.surface_key();
        assert!(renderer.scroll(&mut live, key, 0., 32.));
        assert!(press(&mut moves, &mut s, &renderer, 89.).is_none());
        let mut live = grid(&mut s).expect("sample");
        let mut choices = Choices::new(&live);
        choices.contains = "a".into();
        let work = choices.submit(&mut live).expect("filter");
        let pending = crate::content::table::scrolling_renderer(&live);
        assert!(press(&mut moves, &mut s, &pending, 89.).is_none());
        let mut live = grid(&mut s).expect("sample");
        live.accept_order(work.run(|| false).expect("plan"))
            .expect("filter");
        let locked = crate::content::table::scrolling_renderer(&live);
        assert!(press(&mut moves, &mut s, &locked, 89.).is_none());
        assert_eq!(text(&s), original);
        assert!(frame(&mut s).undo.is_none());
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
        for (name, shift, tool) in [
            ("z", false, Tool::Undo),
            ("z", true, Tool::Redo),
            ("y", false, Tool::Redo),
        ] {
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
