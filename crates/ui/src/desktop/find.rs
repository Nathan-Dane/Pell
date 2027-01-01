//! One window episode, independent of the native state parked with each tab.
use super::{Host, Screen, WindowSessions};
use crate::field::{Event, TextField};
use gpui::{Context, Entity, KeyDownEvent, Window, prelude::*};
use pell_views::{
    commands::find as labels,
    presentation::{
        Direction, Rejection,
        find::{Capture, Find, FindReply, Hit, Mode, Step},
    },
    surface::{Display, SurfaceKey, table::IndexKey},
    window::find::{Delivery, Work},
};
use std::{
    rc::Rc,
    sync::{Arc, Weak},
};

mod row;
#[cfg(any(test, feature = "native-checks"))]
mod tests;
#[cfg(feature = "native-checks")]
pub(crate) use tests::{find_grid_input, find_source_input};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    surface: SurfaceKey,
    index: Option<IndexKey>,
}

impl Target {
    fn active(sessions: &WindowSessions) -> Option<Self> {
        if sessions.is_terminal() {
            return None;
        }
        let open = sessions.active_id()?;
        let screen = sessions.active()?;
        let surface = labels::target(screen, open)?;
        let index = match surface.display {
            Display::Table => Some(screen.table(open)?.index_key()),
            Display::Text => {
                let Screen::Example(p) = screen else {
                    return None;
                };
                if p.source_capture()?.is_marked() {
                    return None;
                }
                None
            }
            Display::Bytes => return None,
        };
        Some(Self { surface, index })
    }

    fn capture(self, sessions: &WindowSessions) -> Option<Capture> {
        if Self::active(sessions)? != self {
            return None;
        }
        let screen = sessions.active()?;
        match (self.surface.display, screen) {
            (Display::Text, Screen::Example(p)) => p.source_capture()?.find_capture().ok(),
            (Display::Table, _) => Some(screen.table(self.surface.open)?.find_capture()),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    episode: Option<Box<Episode>>,
    // Even dismissal cannot free the slot until the worker actually returns.
    running: Option<Weak<()>>,
    terminal: bool,
    row: Option<Box<row::Row>>,
}

struct Episode {
    find: Find,
    scan: Option<Scan>,
    observed: Option<Target>,
}

struct Scan {
    target: Target,
    // Each submission, including every remount, replaces this generation.
    // Only the foreground owns it. Dropping the window also cancels the job.
    generation: Arc<()>,
    pending: Option<Work<()>>,
    reply: Option<Rc<FindReply>>,
}

struct Job {
    generation: Weak<()>,
    work: Work<()>,
}

impl Job {
    fn run(self) -> Option<Delivery<()>> {
        self.work
            .run(|| self.generation.strong_count() == 0)
            .ok()
            .flatten()
    }
}

impl State {
    pub(super) fn dismiss(&mut self) {
        self.row = None;
        self.episode = None;
    }

    pub(super) fn close_window(&mut self) {
        self.terminal = true;
        self.dismiss();
    }

    /// Invoke on every mount, even on return, and after a content or projection
    /// change. A rebuilding grid or marked source waits for the next ready event.
    pub(super) fn rescan(&mut self, sessions: &WindowSessions) {
        if self.terminal || sessions.is_terminal() || sessions.active_id().is_none() {
            self.dismiss();
            return;
        }
        self.interrupt();
        if let Some(episode) = self.episode.as_mut() {
            let _ = episode.request(sessions, Mode::Passive);
        }
    }

    /// Capture the origin and input here, even if an older job is still running.
    pub(super) fn submit(
        &mut self,
        sessions: &WindowSessions,
        query: &str,
    ) -> Result<(), Rejection> {
        if self.terminal || sessions.is_terminal() || sessions.active_id().is_none() {
            self.dismiss();
            return Err(Rejection::Stale);
        }
        let episode = match &mut self.episode {
            Some(episode) => {
                episode.find.set_query(query)?;
                episode
            }
            slot @ None => slot.insert(Box::new(Episode {
                find: Find::open(query)?,
                scan: None,
                observed: None,
            })),
        };
        episode.request(sessions, Mode::Query)
    }

    pub(super) fn interrupt(&mut self) {
        if let Some(episode) = self.episode.as_mut() {
            episode.find.interrupt();
        }
    }

    fn begin(&mut self, sessions: &WindowSessions) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        let scan = self.episode.as_mut()?.scan.as_mut()?;
        let work = scan.pending.take()?;
        scan.target.capture(sessions)?;
        let generation = Arc::downgrade(&scan.generation);
        self.running = Some(generation.clone());
        Some(Job { generation, work })
    }

    fn finish(
        &mut self,
        sessions: &WindowSessions,
        delivery: Option<Delivery<()>>,
    ) -> Option<&mut Episode> {
        // The worker may have finished just before cancellation. Only its
        // original scan can still own this generation, even after A → B → A.
        self.running.take()?.upgrade()?;
        let delivery = delivery?;
        let episode = self.episode.as_deref_mut()?;
        let scan = episode.scan.as_mut()?;
        if Target::active(sessions)? != scan.target {
            return None;
        }
        // Views checks the ticket, binding, index and unmarked live capture.
        let reply = sessions.deliver_find_scan(delivery, &episode.find).ok()?;
        scan.reply = Some(Rc::new(reply));
        Some(episode)
    }

    pub(super) fn current(&self, sessions: &WindowSessions) -> Option<(&Find, &Rc<FindReply>)> {
        let episode = self.episode.as_ref()?;
        let (reply, _) = episode.validated(sessions)?;
        Some((&episode.find, reply))
    }

    pub(super) fn manual(
        &mut self,
        sessions: &WindowSessions,
        direction: Direction,
    ) -> Option<Step> {
        // A step while scanning must also spend the pending automatic jump.
        let episode = self.episode.as_mut()?;
        let Some((reply, live)) = episode.validated(sessions) else {
            self.interrupt();
            return None;
        };
        let reply = Rc::clone(reply);
        reply.manual(&mut episode.find, &live, direction).ok()?
    }
}

impl Episode {
    /// A delayed field transfer or a replacement outside the tab mount path
    /// invalidates the displayed result immediately, even under a sheet.
    fn reconcile(&mut self, sessions: &WindowSessions, value: &str) -> bool {
        let target = Target::active(sessions);
        if self.find.query() == value && self.observed == target {
            return false;
        }
        if self.find.query() != value {
            self.find.set_query(value).expect("validated query field");
        }
        self.observed = target;
        self.find.interrupt();
        self.scan = None;
        true
    }

    fn request(&mut self, sessions: &WindowSessions, mode: Mode) -> Result<(), Rejection> {
        self.scan = None;
        self.observed = Target::active(sessions);
        if self.find.query().is_empty() {
            return Ok(());
        }
        let target = self.observed.ok_or(Rejection::Unavailable)?;
        let surface = target.surface;
        let work = sessions.find_scan(surface.open, surface.content, &mut self.find, mode)?;
        self.scan = Some(Scan {
            target,
            generation: Arc::new(()),
            pending: Some(work),
            reply: None,
        });
        Ok(())
    }

    fn validated(&self, sessions: &WindowSessions) -> Option<(&Rc<FindReply>, Capture)> {
        let scan = self.scan.as_ref()?;
        let reply = scan.reply.as_ref()?;
        let live = scan.target.capture(sessions)?;
        reply.matches(&self.find, &live).then_some((reply, live))
    }

    /// Only the synchronous delivery handler may attempt this, after checking
    /// native blockers and unfinished input. Never queue a jump for later.
    fn automatic(&mut self, sessions: &WindowSessions) -> Option<Step> {
        let (reply, live) = self.validated(sessions)?;
        let reply = Rc::clone(reply);
        reply.automatic(&mut self.find, &live).ok()?
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Open,
    Step(Direction),
    Close,
}

#[derive(Debug, Eq, PartialEq)]
enum Route {
    Platform,
    StopPropagation,
    Find(Action),
}

fn primary(key: &gpui::Keystroke, mac: bool) -> bool {
    let m = key.modifiers;
    if mac {
        m.platform && !m.control && !m.function
    } else {
        m.control && !m.platform
    }
}

fn route(key: &gpui::Keystroke, query: bool, composing: bool, mac: bool) -> Route {
    if query && composing {
        // Keep the query focused. Never prevent the input method's default.
        return match key.key.as_str() {
            "tab" | "escape" => Route::StopPropagation,
            // Show in Files listens on the window even when Files is hidden.
            "j" if primary(key, mac) && key.modifiers.shift && !key.modifiers.alt => {
                Route::StopPropagation
            }
            _ => Route::Platform,
        };
    }
    shortcut(key, query, mac).map_or(Route::Platform, Route::Find)
}

fn shortcut(key: &gpui::Keystroke, query: bool, mac: bool) -> Option<Action> {
    let m = key.modifiers;
    if m.alt || m.function {
        return None;
    }
    let primary = primary(key, mac);
    let plain = !m.control && !m.platform;
    let direction = if m.shift {
        Direction::Previous
    } else {
        Direction::Next
    };
    match key.key.as_str() {
        "f" if primary && !m.shift => Some(Action::Open),
        "g" if mac && primary => Some(Action::Step(direction)),
        "f3" if !mac && plain => Some(Action::Step(direction)),
        "enter" if query && plain => Some(Action::Step(direction)),
        "escape" if query && plain && !m.shift => Some(Action::Close),
        _ => None,
    }
}

impl super::Tabs {
    pub(crate) fn table_find(
        &self,
        sessions: &WindowSessions,
        cx: &gpui::App,
    ) -> Option<(&Find, &FindReply)> {
        if self.find.row.as_ref()?.field.read(cx).composing() {
            return None;
        }
        let (find, reply) = self.find.current(sessions)?;
        Some((find, reply))
    }

    pub(crate) fn table_find_cover(&self) -> Option<pell_design::placement::browser::Area> {
        self.find.row.as_ref()?.table_cover
    }
}

impl Host {
    pub(crate) fn interrupt_find(&mut self) {
        self.tabs.find.interrupt();
    }

    pub(crate) fn find_blocked(&self) -> bool {
        self.table_blocked() || self.find_unavailable()
    }

    // The More menu itself is dismissed only after checking its command.
    pub(super) fn find_unavailable(&self) -> bool {
        self.files.is_none()
            || self.sessions.active_id().is_none()
            || self.sessions.is_terminal()
            || self.tabs.find.terminal
            || self.sessions.checking_close()
            || self.sessions.close_origin().is_some()
            || self.tabs.starting_close.is_some()
            || self.tabs.checking.is_some()
            || self.sheet_open()
            || self.dialog.is_some()
            || self.sidebar_menu_open()
            || self.file_lifecycle.review().is_some()
            || self.file_locked()
            || self.file_lifecycle.decision().is_some()
            || self.style_open()
            || self.sidebar_picking()
            || self.table.as_ref().is_some_and(|s| s.find_menu_open())
    }

    fn source_marked(&self) -> bool {
        matches!(self.sessions.active(), Some(Screen::Example(p))
            if p.source_capture().is_some_and(|input| input.is_marked()))
    }

    fn find_composing(&self, cx: &Context<Self>) -> bool {
        self.cell_composing(cx)
            || self.source_marked()
            || self
                .tabs
                .find
                .row
                .as_ref()
                .is_some_and(|row| row.field.read(cx).composing())
    }

    fn ready_query(&self, cx: &gpui::App) -> bool {
        let state = &self.tabs.find;
        state
            .row
            .as_ref()
            .zip(state.episode.as_ref())
            .is_some_and(|(row, episode)| {
                row.field.read(cx).submittable() == Some(episode.find.query())
            })
    }

    pub(crate) fn find_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.tabs
            .find
            .row
            .as_ref()
            .is_some_and(|row| row.field.read(cx).focus().is_focused(window))
    }

    pub(crate) fn desktop_find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.find_focused(window, cx);
        let composing = focused
            && self
                .tabs
                .find
                .row
                .as_ref()
                .is_some_and(|row| row.field.read(cx).composing());
        let action = match route(
            &event.keystroke,
            focused,
            composing,
            cfg!(target_os = "macos"),
        ) {
            Route::Platform => return,
            Route::StopPropagation => {
                cx.stop_propagation();
                return;
            }
            Route::Find(action) => action,
        };
        if self.find_blocked()
            || !window.is_window_active()
            // The docked tree can yield to Find. Leave keystrokes in its
            // search client alone, including any uncommitted composition.
            || (self.sidebar_focused(window, cx)
                && (action != Action::Open || self.sidebar_fallback(window, cx)
                    .is_none_or(|search| search.is_focused(window))))
            || self.find_composing(cx)
            || (action != Action::Open && self.tabs.find.row.is_none())
        {
            return;
        }
        if !event.is_held {
            match action {
                Action::Open => self.open_find(window, cx),
                Action::Step(direction) => self.step_find(direction, window, cx),
                Action::Close => self.close_find(window, cx),
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_blocked() || !window.is_window_active() || self.find_composing(cx) {
            return;
        }
        if self
            .sessions
            .active()
            .zip(self.sessions.active_id())
            .and_then(|(screen, open)| labels::target(screen, open))
            .is_none()
        {
            self.file_failure = Some(labels::UNAVAILABLE);
            cx.notify();
            return;
        }
        if self.find_placement(None, window).is_none() {
            self.file_failure = Some(labels::TOO_SMALL);
            cx.notify();
            return;
        }
        self.sessions.browser_mut().cancel_show();
        self.cancel_listed_focus();
        if self.commit_for_find(window, cx) {
            return;
        }
        self.focus_find(window, cx);
    }

    fn claim_find_focus(&mut self) {
        self.sessions.browser_mut().cancel_show();
        self.cancel_listed_focus();
        self.sessions.yield_focus();
    }

    pub(crate) fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_blocked() || !window.is_window_active() || self.find_composing(cx) {
            return;
        }
        self.claim_find_focus();
        self.end_input(window, cx);
        self.press = None;
        self.modal_press = None;
        if self.tabs.find.row.is_none() {
            if self.tabs.find.submit(&self.sessions, "").is_err() {
                return;
            }
            self.tabs.find.row = Some(Box::new(row::Row::new(window, cx)));
        }
        let row = self.tabs.find.row.as_ref().expect("mounted query");
        let focus = row.field.read(cx).focus().clone();
        self.focus_control(&focus, window, cx);
        row.field
            .update(cx, |field, cx| field.select_all(window, cx));
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_find(!self.find_cell_active(), window, cx);
    }

    fn dismiss_find(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.tabs.find.row.take() {
            row.field.update(cx, |field, cx| field.retire(window, cx));
            self.tabs.find.dismiss();
            self.modal_press = None;
            if restore {
                self.focus_screen(window, cx);
            }
            cx.notify();
        }
    }

    fn find_event(
        &mut self,
        field: &Entity<TextField>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .tabs
            .find
            .row
            .as_ref()
            .is_none_or(|row| row.field != *field)
        {
            return;
        }
        match event {
            Event::Change(query) => {
                if field.read(cx).value() != query {
                    return;
                }
                if !self.find_blocked()
                    && self.find_focused(window, cx)
                    && window.is_window_active()
                    && !self.find_grid_busy()
                {
                    self.sessions.yield_focus();
                    let _ = self.tabs.find.submit(&self.sessions, query);
                    self.drive_find(window, cx);
                }
                // A background commit takes the passive reconciliation route.
                cx.notify();
            }
            Event::Submit(_) | Event::Escape => {
                // Capture handles the keyboard, including Shift+Enter.
            }
        }
    }

    fn step_find(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_blocked() || self.find_composing(cx) || !window.is_window_active() {
            return;
        }
        if !self.ready_query(cx) {
            return;
        }
        self.interrupt_find();
        if self.settle_find_step(window, cx) {
            return;
        }
        if self.table_surface().is_some() && self.tabs.find.current(&self.sessions).is_some() {
            // A held sweep can roll the selection back. Step from that live position.
            self.retire_grid_gestures();
        }
        if let Some(step) = self.tabs.find.manual(&self.sessions, direction) {
            self.reveal_find(step, window, cx);
        }
    }

    fn reveal_find(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        // Gesture cancellation may have restored a selection or changed the
        // layout. Revalidate the ticket and projection before naming a hit.
        let Some((_, reply)) = self.tabs.find.current(&self.sessions) else {
            return;
        };
        let Some(open) = self.sessions.active_id() else {
            return;
        };
        let Ok(hit) = self.sessions.find_reveal(open, reply.content(), step.hit) else {
            return;
        };
        if matches!(hit, Hit::Text(_)) {
            self.reveal_find_source(window);
        }
        self.sessions.yield_focus();
        self.press = None;
        cx.notify();
    }

    pub(crate) fn find_paint(&self) -> Option<(&Find, &Rc<FindReply>)> {
        if self.find_blocked() {
            return None;
        }
        self.tabs.find.current(&self.sessions)
    }

    pub(super) fn drive_find(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(job) = self.tabs.find.begin(&self.sessions) else {
            return;
        };
        let pending = cx.background_spawn(async move { job.run() });
        cx.spawn_in(window, async move |host, cx| {
            let delivery = pending.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let jump = window.is_window_active()
                    && host.find_focused(window, cx)
                    && host.ready_query(cx)
                    && !host.find_blocked()
                    && !host.find_composing(cx)
                    && !host.find_grid_busy();
                if let Some(episode) = host.tabs.find.finish(&host.sessions, delivery) {
                    if jump {
                        if let Some(step) = episode.automatic(&host.sessions) {
                            if matches!(step.hit, Hit::Cell(..)) {
                                host.retire_grid_gestures();
                            }
                            host.reveal_find(step, window, cx);
                        }
                    } else {
                        episode.find.interrupt();
                    }
                    cx.notify();
                }
                host.drive_find(window, cx);
            });
        })
        .detach();
    }

    /// Check only cheap identities during render. Capture a replacement in a
    /// separate update, after the document and its rebuilt grid have settled.
    pub(crate) fn sync_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.tabs.find;
        let (Some(row), Some(episode)) = (&state.row, &mut state.episode) else {
            return;
        };
        if self.sessions.is_terminal() || self.sessions.active_id().is_none() {
            self.tabs.find.dismiss();
            return;
        }
        if episode.reconcile(&self.sessions, row.field.read(cx).value()) {
            cx.defer_in(window, |host, window, cx| {
                if host
                    .tabs
                    .find
                    .episode
                    .as_ref()
                    .is_some_and(|e| e.scan.is_none())
                {
                    host.tabs.find.rescan(&host.sessions);
                    host.drive_find(window, cx);
                    cx.notify();
                }
            });
        }
        if self.find_blocked() || self.find_grid_busy() {
            self.interrupt_find();
        }
    }
}
